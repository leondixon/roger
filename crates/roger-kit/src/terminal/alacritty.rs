//! why: output is untrusted, so OSC 52 is off and it cannot read or write the clipboard.

use super::shared::{
    encode_key, encode_mouse, grid_for, link_from_cells, palette, paste_bytes, render,
    strict_viewport_cell, viewport_cell, CellSize, CursorShape as ViewCursor, Frame, HoveredLink,
    LinkCell, TermKey, ViewCell, PADDING, SCROLLBACK_LINES,
};
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as Cell, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as Ansi, CursorShape, NamedColor, Processor, Rgb};
use roger_core::{Color, Modifiers, Point, Size, ThemeMode};
use roger_layout::Element;
use std::sync::{Arc, Mutex, PoisonError};
use web_time::Instant;

const SPACERS: Flags = Flags::WIDE_CHAR_SPACER.union(Flags::LEADING_WIDE_CHAR_SPACER);

#[derive(Clone, Default)]
struct Outbox(Arc<Mutex<Vec<Event>>>);

impl Outbox {
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl EventListener for Outbox {
    fn send_event(&self, event: Event) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

#[derive(Clone, Copy)]
struct GridSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Terminal {
    term: Term<Outbox>,
    parser: Processor,
    outbox: Outbox,
    cell: CellSize,
    theme: ThemeMode,
    title: Option<String>,
    wheel: f32,
    pressed: Option<(usize, usize)>,
    selecting: bool,
    hovered_link: Option<HoveredLink>,
    hover_cmd: bool,
}

impl Terminal {
    /// why: 80 by 24 matches the backend's initial size.
    pub fn new(cell: CellSize, theme: ThemeMode) -> Self {
        let outbox = Outbox::default();
        let config = Config {
            scrolling_history: SCROLLBACK_LINES,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let size = GridSize { cols: 80, rows: 24 };
        Self {
            term: Term::new(config, &size, outbox.clone()),
            parser: Processor::new(),
            outbox,
            cell,
            theme,
            title: None,
            wheel: 0.0,
            pressed: None,
            selecting: false,
            hovered_link: None,
            hover_cmd: false,
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn grid_size(&self) -> (u16, u16) {
        (self.term.columns() as u16, self.term.screen_lines() as u16)
    }

    pub fn fit(&mut self, view: Size) -> Option<(u16, u16)> {
        let (cols, rows) = grid_for(view, self.cell);
        let size = GridSize { cols, rows };
        if (size.cols, size.rows) == (self.term.columns(), self.term.screen_lines()) {
            return None;
        }
        self.term.resize(size);
        Some(self.grid_size())
    }

    /// why: the returned bytes answer queries in the output, so they have to be sent back.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.advance(&mut self.term, bytes);
        self.replies()
    }

    /// why: a synchronised update must show even if it never ends; call [`Self::finish_sync`] then.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    pub fn finish_sync(&mut self) -> Vec<u8> {
        self.parser.stop_sync(&mut self.term);
        self.replies()
    }

    fn replies(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        for event in self.outbox.take() {
            match event {
                Event::PtyWrite(text) => out.extend_from_slice(text.as_bytes()),
                Event::ColorRequest(index, format) => {
                    let color = self.term.colors()[index].unwrap_or_else(|| {
                        let color = palette(index, self.theme);
                        let byte = |v: f32| (v * 255.0).round() as u8;
                        Rgb {
                            r: byte(color.r),
                            g: byte(color.g),
                            b: byte(color.b),
                        }
                    });
                    out.extend_from_slice(format(color).as_bytes());
                }
                Event::Title(title) => self.title = Some(title),
                Event::ResetTitle => self.title = None,
                _ => {}
            }
        }
        out
    }

    fn mode(&self, mode: TermMode) -> bool {
        self.term.mode().intersects(mode)
    }

    fn begin_input(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
    }

    /// why: keys with Cmd held are left to the app.
    pub fn key(&mut self, key: TermKey, mods: Modifiers) -> Vec<u8> {
        if mods.cmd {
            return Vec::new();
        }
        let bytes = encode_key(key, mods, self.mode(TermMode::APP_CURSOR));
        if !bytes.is_empty() {
            self.begin_input();
        }
        bytes
    }

    pub fn text(&mut self, text: &str) -> Vec<u8> {
        self.begin_input();
        text.as_bytes().to_vec()
    }

    pub fn paste(&mut self, text: &str) -> Vec<u8> {
        self.begin_input();
        paste_bytes(text, self.mode(TermMode::BRACKETED_PASTE))
    }

    pub fn focus_changed(&mut self, focused: bool) -> Vec<u8> {
        match (self.mode(TermMode::FOCUS_IN_OUT), focused) {
            (false, _) => Vec::new(),
            (true, true) => b"\x1b[I".to_vec(),
            (true, false) => b"\x1b[O".to_vec(),
        }
    }

    fn viewport_cell(&self, at: Point) -> (usize, usize, Side) {
        let (col, row, right) =
            viewport_cell(at, self.cell, self.term.columns(), self.term.screen_lines());
        (col, row, if right { Side::Right } else { Side::Left })
    }

    fn grid_cell(&self, at: Point) -> (Cell, Side) {
        let (col, row, side) = self.viewport_cell(at);
        let line = row as i32 - self.term.grid().display_offset() as i32;
        (Cell::new(Line(line), Column(col)), side)
    }

    fn mouse_report(&self, button: u8, at: Point, mods: Modifiers, release: bool) -> Vec<u8> {
        let (col, row, _) = self.viewport_cell(at);
        encode_mouse(
            button,
            col,
            row,
            mods,
            release,
            self.mode(TermMode::SGR_MOUSE),
        )
    }

    pub fn pointer_down(&mut self, at: Point, clicks: u32, mods: Modifiers) -> Vec<u8> {
        if self.mode(TermMode::MOUSE_MODE) && !mods.shift {
            let (col, row, _) = self.viewport_cell(at);
            self.pressed = Some((col, row));
            return self.mouse_report(0, at, mods, false);
        }
        let kind = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        let (cell, side) = self.grid_cell(at);
        self.term.selection = Some(Selection::new(kind, cell, side));
        self.selecting = true;
        Vec::new()
    }

    pub fn pointer_drag(&mut self, at: Point, mods: Modifiers) -> Vec<u8> {
        if let Some(last) = self.pressed {
            let (col, row, _) = self.viewport_cell(at);
            if last == (col, row) || !self.mode(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                return Vec::new();
            }
            self.pressed = Some((col, row));
            return self.mouse_report(32, at, mods, false);
        }
        if self.selecting {
            let bottom = PADDING.top + self.cell.height * self.term.screen_lines() as f32;
            if at.y < 0.0 {
                self.term.scroll_display(Scroll::Delta(1));
            } else if at.y > bottom + PADDING.bottom {
                self.term.scroll_display(Scroll::Delta(-1));
            }
            let (cell, side) = self.grid_cell(at);
            if let Some(selection) = &mut self.term.selection {
                selection.update(cell, side);
            }
        }
        Vec::new()
    }

    pub fn pointer_up(&mut self, at: Point, mods: Modifiers) -> Vec<u8> {
        self.selecting = false;
        if self.pressed.take().is_some() && self.mode(TermMode::MOUSE_MODE) {
            return self.mouse_report(0, at, mods, true);
        }
        Vec::new()
    }

    /// why: a positive `dy` scrolls towards older output.
    pub fn wheel(&mut self, dy: f32, at: Point, mods: Modifiers) -> Vec<u8> {
        self.wheel += dy / self.cell.height;
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        let count = lines.abs() as usize;
        if count == 0 {
            return Vec::new();
        }
        if self.mode(TermMode::MOUSE_MODE) && !mods.shift {
            let button = if lines > 0.0 { 64 } else { 65 };
            return self.mouse_report(button, at, mods, false).repeat(count);
        }
        if self.mode(TermMode::ALT_SCREEN) {
            if !self.mode(TermMode::ALTERNATE_SCROLL) {
                return Vec::new();
            }
            let key = if lines > 0.0 {
                TermKey::Up
            } else {
                TermKey::Down
            };
            let app = self.mode(TermMode::APP_CURSOR);
            return encode_key(key, Modifiers::default(), app).repeat(count);
        }
        self.term.scroll_display(Scroll::Delta(lines as i32));
        Vec::new()
    }

    pub fn scroll_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn select_all(&mut self) {
        let start = Cell::new(self.term.topmost_line(), Column(0));
        let end = Cell::new(self.term.bottommost_line(), self.term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    pub fn link_at(&self, point: Point) -> Option<String> {
        self.detect_link_at(point).map(|link| link.url)
    }

    pub fn set_hover(&mut self, point: Option<Point>, cmd_held: bool) -> bool {
        let next = point.and_then(|at| self.detect_link_at(at));
        let changed = self.hovered_link != next || (next.is_some() && self.hover_cmd != cmd_held);
        self.hovered_link = next;
        self.hover_cmd = cmd_held;
        changed
    }

    fn row_wraps(&self, row: usize) -> bool {
        let cols = self.term.columns();
        if cols == 0 {
            return false;
        }
        let offset = self.term.grid().display_offset() as i32;
        let line = Line(row as i32 - offset);
        self.term.grid()[line][Column(cols - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    }

    fn detect_link_at(&self, point: Point) -> Option<HoveredLink> {
        let target = strict_viewport_cell(
            point,
            self.cell,
            self.term.columns(),
            self.term.screen_lines(),
        )?;
        let target_row = target.0;
        let screen_lines = self.term.screen_lines();
        let cols = self.term.columns();
        let mut start_row = target_row as usize;
        while start_row > 0 && self.row_wraps(start_row - 1) {
            start_row -= 1;
        }
        let mut end_row = target_row as usize;
        while end_row + 1 < screen_lines && self.row_wraps(end_row) {
            end_row += 1;
        }
        let grid = self.term.grid();
        let offset = grid.display_offset() as i32;
        let mut text = String::new();
        let mut cells = Vec::new();
        for row in start_row..=end_row {
            let grid_row = &grid[Line(row as i32 - offset)];
            for col in 0..cols {
                let cell = &grid_row[Column(col)];
                if cell.flags.intersects(SPACERS) {
                    continue;
                }
                let byte_start = text.len();
                text.push(if cell.c == '\t' { ' ' } else { cell.c });
                if let Some(zw) = cell.zerowidth() {
                    text.extend(zw);
                }
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                cells.push(LinkCell {
                    byte_start,
                    row: row as i32,
                    col,
                    width,
                });
            }
        }
        link_from_cells(&text, &cells, target)
    }

    pub fn visible_lines(&self) -> Vec<String> {
        let mut lines = vec![String::new(); self.term.screen_lines()];
        let offset = self.scroll_offset() as i32;
        for cell in self.term.grid().display_iter() {
            if !cell.flags.intersects(SPACERS) {
                let line = &mut lines[(cell.point.line.0 + offset) as usize];
                line.push(if cell.c == '\t' { ' ' } else { cell.c });
                line.extend(cell.zerowidth().into_iter().flatten());
            }
        }
        for line in &mut lines {
            line.truncate(line.trim_end().len());
        }
        lines
    }

    fn color(&self, color: Ansi, bold: bool) -> Color {
        let index = match color {
            Ansi::Spec(Rgb { r, g, b }) => return Color::from_rgba8(r, g, b, 255),
            Ansi::Indexed(i) => usize::from(i),
            Ansi::Named(name) => name as usize,
        };
        let index = if bold && index < 8 { index + 8 } else { index };
        match self.term.colors()[index] {
            Some(Rgb { r, g, b }) => Color::from_rgba8(r, g, b, 255),
            None => palette(index, self.theme),
        }
    }

    pub fn view(&self, focused: bool) -> Element {
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        let cursor = content.cursor;
        let cursor_shape = match cursor.shape {
            CursorShape::Block => ViewCursor::Block,
            CursorShape::Underline => ViewCursor::Underline,
            CursorShape::Beam => ViewCursor::Beam,
            CursorShape::HollowBlock => ViewCursor::HollowBlock,
            CursorShape::Hidden => ViewCursor::Hidden,
        };
        let frame = Frame {
            cell: self.cell,
            theme: self.theme,
            focused,
            rows: self.term.screen_lines(),
            background: self.color(Ansi::Named(NamedColor::Background), false),
            cursor_color: self.color(Ansi::Named(NamedColor::Cursor), false),
            cursor: (
                cursor.point.line.0 + offset,
                cursor.point.column.0,
                cursor_shape,
            ),
            hovered: self.hovered_link.as_ref(),
            hover_cmd: self.hover_cmd,
            title: self.title(),
        };
        let selection = content.selection;
        let cells = content.display_iter.map(|cell| {
            let bold = cell.flags.contains(Flags::BOLD);
            ViewCell {
                row: cell.point.line.0 + offset,
                col: cell.point.column.0,
                c: cell.c,
                marks: cell.zerowidth().map(<[char]>::to_vec).unwrap_or_default(),
                fg: self.color(cell.fg, bold),
                bg: self.color(cell.bg, false),
                bold,
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strike: cell.flags.contains(Flags::STRIKEOUT),
                inverse: cell.flags.contains(Flags::INVERSE),
                dim: cell.flags.contains(Flags::DIM),
                hidden: cell.flags.contains(Flags::HIDDEN),
                wide: cell.flags.contains(Flags::WIDE_CHAR),
                spacer: cell.flags.intersects(SPACERS),
                selected: selection.is_some_and(|s| s.contains(cell.point)),
            }
        });
        render(frame, cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::shared::{
        BACKGROUND_SLOT, CURSOR_SLOT, DIM_BLACK_SLOT, DIM_FOREGROUND_SLOT, DIM_WHITE_SLOT,
    };
    use roger_core::CursorKind;

    #[test]
    fn palette_slots_match_alacritty_named_colors() {
        assert_eq!(BACKGROUND_SLOT, NamedColor::Background as usize);
        assert_eq!(CURSOR_SLOT, NamedColor::Cursor as usize);
        assert_eq!(DIM_BLACK_SLOT, NamedColor::DimBlack as usize);
        assert_eq!(DIM_WHITE_SLOT, NamedColor::DimWhite as usize);
        assert_eq!(DIM_FOREGROUND_SLOT, NamedColor::DimForeground as usize);
    }

    fn test_cell() -> CellSize {
        CellSize {
            font_size: 12.5,
            width: 8.0,
            height: 20.0,
        }
    }

    fn test_terminal() -> Terminal {
        Terminal::new(test_cell(), ThemeMode::Dark)
    }

    fn cell_point(col: usize, row: usize) -> Point {
        let cell = test_cell();
        Point::new(
            PADDING.left + (col as f32 + 0.5) * cell.width,
            PADDING.top + (row as f32 + 0.5) * cell.height,
        )
    }

    #[test]
    fn detects_single_line_https_link_and_hover_state() {
        let mut term = test_terminal();
        term.feed(b"Open https://example.com/docs?tab=1 now");

        assert_eq!(term.link_at(cell_point(0, 0)), None);
        assert_eq!(
            term.link_at(cell_point(5, 0)).as_deref(),
            Some("https://example.com/docs?tab=1")
        );
        assert_eq!(
            term.link_at(cell_point(34, 0)).as_deref(),
            Some("https://example.com/docs?tab=1")
        );
        assert_eq!(term.link_at(cell_point(35, 0)), None);

        assert!(term.set_hover(Some(cell_point(10, 0)), false));
        assert!(!term.set_hover(Some(cell_point(15, 0)), false));
        assert_eq!(term.view(true).cursor, CursorKind::Text);

        assert!(term.set_hover(Some(cell_point(15, 0)), true));
        assert_eq!(term.view(true).cursor, CursorKind::Pointer);

        assert!(term.set_hover(None, false));
        assert!(!term.set_hover(None, false));
        assert_eq!(term.view(true).cursor, CursorKind::Text);
    }

    #[test]
    fn detects_multiline_wrapped_oauth_link_across_rows() {
        let mut term = test_terminal();
        let url = "https://accounts.google.com/o/oauth2/auth?client_id=1234567890abcdef&redirect_uri=http://localhost:8080/callback&scope=openid%20email&response_type=code&state=xyz9876543210";
        term.feed(format!("Visit {url} to sign in").as_bytes());

        assert!(term.row_wraps(0));
        assert!(term.row_wraps(1));
        assert_eq!(term.link_at(cell_point(10, 0)).as_deref(), Some(url));
        assert_eq!(term.link_at(cell_point(79, 0)).as_deref(), Some(url));
        assert_eq!(term.link_at(cell_point(0, 1)).as_deref(), Some(url));
        assert_eq!(term.link_at(cell_point(40, 1)).as_deref(), Some(url));
        assert_eq!(term.link_at(cell_point(5, 2)).as_deref(), Some(url));
        assert_eq!(term.link_at(cell_point(30, 2)), None);

        assert!(term.set_hover(Some(cell_point(10, 1)), true));
        assert_eq!(
            term.hovered_link.as_ref().map(|link| link.spans.len()),
            Some(3)
        );
    }

    #[test]
    fn trims_trailing_sentence_punctuation_and_unmatched_brackets() {
        let mut term = test_terminal();
        term.feed(
            b"See (https://example.com/foo). Also [http://example.com/bar], and https://en.wikipedia.org/wiki/Rust_(programming_language)!\r\n",
        );

        assert_eq!(
            term.link_at(cell_point(8, 0)).as_deref(),
            Some("https://example.com/foo")
        );
        assert_eq!(term.link_at(cell_point(28, 0)), None);
        assert_eq!(term.link_at(cell_point(29, 0)), None);

        let bar_col = "See (https://example.com/foo). Also [".len();
        assert_eq!(
            term.link_at(cell_point(bar_col + 2, 0)).as_deref(),
            Some("http://example.com/bar")
        );

        let wiki_col = "See (https://example.com/foo). Also [http://example.com/bar], and ".len();
        assert_eq!(
            term.link_at(cell_point(wiki_col + 5, 0)).as_deref(),
            Some("https://en.wikipedia.org/wiki/Rust_(programming_language)")
        );
    }

    #[test]
    fn ignores_non_http_schemes() {
        let mut term = test_terminal();
        term.feed(b"file:///etc/passwd javascript:alert(1) ssh://git@github.com/org/repo\r\n");

        for col in 0..70 {
            assert_eq!(term.link_at(cell_point(col, 0)), None);
        }
    }
}
