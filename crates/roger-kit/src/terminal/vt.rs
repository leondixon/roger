#![cfg_attr(
    not(target_arch = "wasm32"),
    allow(
        dead_code,
        reason = "only wasm builds export this backend; native tests exercise it"
    )
)]

use super::shared::{
    encode_key, encode_mouse, grid_for, link_from_cells, palette, paste_bytes, render,
    strict_viewport_cell, viewport_cell, CellSize, CursorShape, Frame, HoveredLink, LinkCell,
    TermKey, ViewCell, BACKGROUND_SLOT, CURSOR_SLOT, SCROLLBACK_LINES,
};
use roger_core::{Color, Modifiers, Point, Size, ThemeMode};
use roger_layout::Element;
use vt100::{Callbacks, MouseProtocolEncoding, MouseProtocolMode, Parser, Screen};
use web_time::Instant;

const FOREGROUND_SLOT: usize = 256;

#[derive(Default)]
struct Title(Option<String>);

impl Callbacks for Title {
    fn set_window_title(&mut self, _: &mut Screen, title: &[u8]) {
        let title = String::from_utf8_lossy(title).trim().to_string();
        self.0 = (!title.is_empty()).then_some(title);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    line: i64,
    col: usize,
    right: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionKind {
    Simple,
    Word,
    Lines,
}

#[derive(Debug, Clone, Copy)]
struct Selection {
    kind: SelectionKind,
    anchor: Pos,
    head: Pos,
}

impl Selection {
    fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    fn span(&self, line: i64, cols: usize) -> Option<(usize, usize)> {
        let (a, b) = self.ordered();
        if line < a.line || line > b.line {
            return None;
        }
        if self.kind == SelectionKind::Lines {
            return Some((0, cols - 1));
        }
        let single = a == b;
        if single && self.kind == SelectionKind::Simple {
            return None;
        }
        let first = if line == a.line {
            a.col + usize::from(a.right && !single)
        } else {
            0
        };
        let last = if line == b.line {
            if !b.right && !single {
                b.col.checked_sub(1)?
            } else {
                b.col
            }
        } else {
            cols - 1
        };
        (first <= last).then_some((first, last.min(cols - 1)))
    }
}

pub struct Terminal {
    parser: Parser<Title>,
    cell: CellSize,
    theme: ThemeMode,
    wheel: f32,
    pressed: Option<(usize, usize)>,
    selecting: bool,
    selection: Option<Selection>,
    hovered_link: Option<HoveredLink>,
    hover_cmd: bool,
}

impl Terminal {
    /// why: 80 by 24 matches the backend's initial size.
    pub fn new(cell: CellSize, theme: ThemeMode) -> Self {
        Self {
            parser: Parser::new_with_callbacks(24, 80, SCROLLBACK_LINES, Title::default()),
            cell,
            theme,
            wheel: 0.0,
            pressed: None,
            selecting: false,
            selection: None,
            hovered_link: None,
            hover_cmd: false,
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
    }

    pub fn title(&self) -> Option<&str> {
        self.parser.callbacks().0.as_deref()
    }

    fn screen(&self) -> &Screen {
        self.parser.screen()
    }

    fn cols(&self) -> usize {
        usize::from(self.screen().size().1)
    }

    fn rows(&self) -> usize {
        usize::from(self.screen().size().0)
    }

    pub fn grid_size(&self) -> (u16, u16) {
        (self.cols() as u16, self.rows() as u16)
    }

    pub fn fit(&mut self, view: Size) -> Option<(u16, u16)> {
        let (cols, rows) = grid_for(view, self.cell);
        if (cols, rows) == (self.cols(), self.rows()) {
            return None;
        }
        self.parser.screen_mut().set_size(rows as u16, cols as u16);
        Some(self.grid_size())
    }

    /// why: vt100 does not answer terminal queries, so there is never anything to send back.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.process(bytes);
        Vec::new()
    }

    pub fn sync_deadline(&self) -> Option<Instant> {
        None
    }

    pub fn finish_sync(&mut self) -> Vec<u8> {
        Vec::new()
    }

    fn mouse_mode(&self) -> MouseProtocolMode {
        self.screen().mouse_protocol_mode()
    }

    fn reports_mouse(&self) -> bool {
        self.mouse_mode() != MouseProtocolMode::None
    }

    fn begin_input(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
        self.selection = None;
    }

    /// why: keys with Cmd held are left to the app.
    pub fn key(&mut self, key: TermKey, mods: Modifiers) -> Vec<u8> {
        if mods.cmd {
            return Vec::new();
        }
        let bytes = encode_key(key, mods, self.screen().application_cursor());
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
        paste_bytes(text, self.screen().bracketed_paste())
    }

    pub fn focus_changed(&mut self, _focused: bool) -> Vec<u8> {
        Vec::new()
    }

    fn viewport(&self, at: Point) -> (usize, usize, bool) {
        viewport_cell(at, self.cell, self.cols(), self.rows())
    }

    fn pos(&self, at: Point) -> Pos {
        let (col, row, right) = self.viewport(at);
        Pos {
            line: row as i64 - self.screen().scrollback() as i64,
            col,
            right,
        }
    }

    fn mouse_report(&self, button: u8, at: Point, mods: Modifiers, release: bool) -> Vec<u8> {
        let (col, row, _) = self.viewport(at);
        let sgr = self.screen().mouse_protocol_encoding() == MouseProtocolEncoding::Sgr;
        encode_mouse(button, col, row, mods, release, sgr)
    }

    pub fn pointer_down(&mut self, at: Point, clicks: u32, mods: Modifiers) -> Vec<u8> {
        if self.reports_mouse() && !mods.shift {
            let (col, row, _) = self.viewport(at);
            self.pressed = Some((col, row));
            return self.mouse_report(0, at, mods, false);
        }
        let pos = self.pos(at);
        let selection = match clicks {
            0 | 1 => Selection {
                kind: SelectionKind::Simple,
                anchor: pos,
                head: pos,
            },
            2 => {
                let (start, end) = self.word_at(pos);
                Selection {
                    kind: SelectionKind::Word,
                    anchor: Pos {
                        col: start,
                        right: false,
                        ..pos
                    },
                    head: Pos {
                        col: end,
                        right: true,
                        ..pos
                    },
                }
            }
            _ => Selection {
                kind: SelectionKind::Lines,
                anchor: pos,
                head: pos,
            },
        };
        self.selection = Some(selection);
        self.selecting = true;
        Vec::new()
    }

    pub fn pointer_drag(&mut self, at: Point, mods: Modifiers) -> Vec<u8> {
        if let Some(last) = self.pressed {
            let (col, row, _) = self.viewport(at);
            let motion = matches!(
                self.mouse_mode(),
                MouseProtocolMode::ButtonMotion | MouseProtocolMode::AnyMotion
            );
            if last == (col, row) || !motion {
                return Vec::new();
            }
            self.pressed = Some((col, row));
            return self.mouse_report(32, at, mods, false);
        }
        if self.selecting {
            let bottom = super::shared::PADDING.top + self.cell.height * self.rows() as f32;
            let offset = self.screen().scrollback();
            if at.y < 0.0 {
                self.parser.screen_mut().set_scrollback(offset + 1);
            } else if at.y > bottom + super::shared::PADDING.bottom {
                self.parser
                    .screen_mut()
                    .set_scrollback(offset.saturating_sub(1));
            }
            let head = self.pos(at);
            if let Some(selection) = &mut self.selection {
                selection.head = head;
            }
        }
        Vec::new()
    }

    pub fn pointer_up(&mut self, at: Point, mods: Modifiers) -> Vec<u8> {
        self.selecting = false;
        if self.pressed.take().is_some() && self.reports_mouse() {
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
        if self.reports_mouse() && !mods.shift {
            let button = if lines > 0.0 { 64 } else { 65 };
            return self.mouse_report(button, at, mods, false).repeat(count);
        }
        if self.screen().alternate_screen() {
            let key = if lines > 0.0 {
                TermKey::Up
            } else {
                TermKey::Down
            };
            let app = self.screen().application_cursor();
            return encode_key(key, Modifiers::default(), app).repeat(count);
        }
        let offset = self.screen().scrollback();
        let next = if lines > 0.0 {
            offset + count
        } else {
            offset.saturating_sub(count)
        };
        self.parser.screen_mut().set_scrollback(next);
        Vec::new()
    }

    pub fn scroll_offset(&self) -> usize {
        self.screen().scrollback()
    }

    fn history_len(&self) -> i64 {
        let mut screen = self.screen().clone();
        screen.set_scrollback(usize::MAX);
        screen.scrollback() as i64
    }

    pub fn select_all(&mut self) {
        let anchor = Pos {
            line: -self.history_len(),
            col: 0,
            right: false,
        };
        let head = Pos {
            line: self.rows() as i64 - 1,
            col: self.cols() - 1,
            right: true,
        };
        self.selection = Some(Selection {
            kind: SelectionKind::Simple,
            anchor,
            head,
        });
    }

    fn word_at(&self, pos: Pos) -> (usize, usize) {
        let mut screen = self.screen().clone();
        let cells = line_cells(&mut screen, pos.line, self.cols());
        let word = |col: usize| {
            cells.get(col).is_some_and(|c| {
                !c.trim().is_empty()
                    && !c.contains([
                        '(', ')', '[', ']', '{', '}', '<', '>', '"', '\'', '`', ',', '|',
                    ])
            })
        };
        if !word(pos.col) {
            return (pos.col, pos.col);
        }
        let mut start = pos.col;
        while start > 0 && word(start - 1) {
            start -= 1;
        }
        let mut end = pos.col;
        while end + 1 < cells.len() && word(end + 1) {
            end += 1;
        }
        (start, end)
    }

    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection?;
        let (a, b) = selection.ordered();
        let cols = self.cols();
        let mut screen = self.screen().clone();
        let mut out = String::new();
        for line in a.line..=b.line {
            let Some((first, last)) = selection.span(line, cols) else {
                continue;
            };
            let cells = line_cells(&mut screen, line, cols);
            let row: String = cells
                .get(first..=last.min(cells.len().saturating_sub(1)))
                .unwrap_or_default()
                .concat();
            out.push_str(row.trim_end());
            if line < b.line && !line_wrapped(&mut screen, line) {
                out.push('\n');
            }
        }
        let out = out.trim_end_matches('\n').to_string();
        (!out.is_empty()).then_some(out)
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

    fn detect_link_at(&self, point: Point) -> Option<HoveredLink> {
        let target = strict_viewport_cell(point, self.cell, self.cols(), self.rows())?;
        let screen = self.screen();
        let mut start_row = target.0 as u16;
        while start_row > 0 && screen.row_wrapped(start_row - 1) {
            start_row -= 1;
        }
        let mut end_row = target.0 as u16;
        while usize::from(end_row) + 1 < self.rows() && screen.row_wrapped(end_row) {
            end_row += 1;
        }
        let mut text = String::new();
        let mut cells = Vec::new();
        for row in start_row..=end_row {
            for col in 0..self.cols() {
                let Some(cell) = screen.cell(row, col as u16) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let byte_start = text.len();
                match cell.contents() {
                    "" => text.push(' '),
                    "\t" => text.push(' '),
                    contents => text.push_str(contents),
                }
                cells.push(LinkCell {
                    byte_start,
                    row: i32::from(row),
                    col,
                    width: if cell.is_wide() { 2 } else { 1 },
                });
            }
        }
        link_from_cells(&text, &cells, target)
    }

    pub fn visible_lines(&self) -> Vec<String> {
        (0..self.rows() as u16)
            .map(|row| {
                let mut line = String::new();
                for col in 0..self.cols() as u16 {
                    let Some(cell) = self.screen().cell(row, col) else {
                        continue;
                    };
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    match cell.contents() {
                        "" | "\t" => line.push(' '),
                        contents => line.push_str(contents),
                    }
                }
                line.truncate(line.trim_end().len());
                line
            })
            .collect()
    }

    fn color(&self, color: vt100::Color, bold: bool, default: usize) -> Color {
        match color {
            vt100::Color::Default => palette(default, self.theme),
            vt100::Color::Idx(i) => {
                let index = usize::from(i);
                palette(
                    if bold && index < 8 { index + 8 } else { index },
                    self.theme,
                )
            }
            vt100::Color::Rgb(r, g, b) => Color::from_rgba8(r, g, b, 255),
        }
    }

    pub fn view(&self, focused: bool) -> Element {
        let screen = self.screen();
        let offset = screen.scrollback() as i64;
        let (cursor_row, cursor_col) = screen.cursor_position();
        let frame = Frame {
            cell: self.cell,
            theme: self.theme,
            focused,
            rows: self.rows(),
            background: palette(BACKGROUND_SLOT, self.theme),
            cursor_color: palette(CURSOR_SLOT, self.theme),
            cursor: (
                i32::from(cursor_row) + offset as i32,
                usize::from(cursor_col),
                if screen.hide_cursor() {
                    CursorShape::Hidden
                } else {
                    CursorShape::Block
                },
            ),
            hovered: self.hovered_link.as_ref(),
            hover_cmd: self.hover_cmd,
            title: self.title(),
        };
        let cols = self.cols();
        let selection = self.selection;
        let cells = (0..self.rows() as u16).flat_map(move |row| {
            let span = selection.and_then(|s| s.span(i64::from(row) - offset, cols));
            (0..cols as u16).filter_map(move |col| {
                let cell = screen.cell(row, col)?;
                let bold = cell.bold();
                let contents = cell.contents();
                let mut chars = contents.chars();
                Some(ViewCell {
                    row: i32::from(row),
                    col: usize::from(col),
                    c: chars.next().unwrap_or(' '),
                    marks: chars.collect(),
                    fg: self.color(cell.fgcolor(), bold, FOREGROUND_SLOT),
                    bg: self.color(cell.bgcolor(), false, BACKGROUND_SLOT),
                    bold,
                    italic: cell.italic(),
                    underline: cell.underline(),
                    strike: false,
                    inverse: cell.inverse(),
                    dim: cell.dim(),
                    hidden: false,
                    wide: cell.is_wide(),
                    spacer: cell.is_wide_continuation(),
                    selected: span
                        .is_some_and(|(first, last)| (first..=last).contains(&usize::from(col))),
                })
            })
        });
        render(frame, cells)
    }
}

fn line_cells(screen: &mut Screen, line: i64, cols: usize) -> Vec<String> {
    screen.set_scrollback((-line).max(0) as usize);
    let row = line + screen.scrollback() as i64;
    if row < 0 || row >= i64::from(screen.size().0) {
        return Vec::new();
    }
    (0..cols as u16)
        .map(
            |col| match screen.cell(row as u16, col).map(|cell| cell.contents()) {
                Some("") | None => " ".to_string(),
                Some(contents) => contents.to_string(),
            },
        )
        .collect()
}

fn line_wrapped(screen: &mut Screen, line: i64) -> bool {
    screen.set_scrollback((-line).max(0) as usize);
    let row = line + screen.scrollback() as i64;
    row >= 0 && screen.row_wrapped(row as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::CursorKind;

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
            super::super::shared::PADDING.left + (col as f32 + 0.5) * cell.width,
            super::super::shared::PADDING.top + (row as f32 + 0.5) * cell.height,
        )
    }

    #[test]
    fn detects_links_and_hover_state() {
        let mut term = test_terminal();
        term.feed(b"Open https://example.com/docs?tab=1 now");
        assert_eq!(term.link_at(cell_point(0, 0)), None);
        assert_eq!(
            term.link_at(cell_point(5, 0)).as_deref(),
            Some("https://example.com/docs?tab=1")
        );
        assert!(term.set_hover(Some(cell_point(15, 0)), true));
        assert_eq!(term.view(true).cursor, CursorKind::Pointer);
        assert!(term.set_hover(None, false));
    }

    #[test]
    fn grid_title_and_scrollback() {
        let mut term = test_terminal();
        term.feed(b"\x1b]2;build\x07first\r\n");
        for n in 0..40 {
            term.feed(format!("line {n}\r\n").as_bytes());
        }
        assert_eq!(term.title(), Some("build"));
        assert_eq!(term.grid_size(), (80, 24));
        assert!(term.visible_lines().iter().any(|l| l == "line 39"));
        term.wheel(100.0, cell_point(0, 0), Modifiers::default());
        assert!(term.scroll_offset() > 0);
        assert!(!term.visible_lines().iter().any(|l| l == "line 39"));
        assert_eq!(term.key(TermKey::Char('a'), Modifiers::default()), b"a");
        assert_eq!(term.scroll_offset(), 0);
    }

    #[test]
    fn selection_copies_text_and_paste_is_bracketed_on_request() {
        let mut term = test_terminal();
        term.feed(b"alpha beta\r\ngamma");
        let left_edge = Point::new(cell_point(0, 0).x - 3.0, cell_point(0, 0).y);
        term.pointer_down(left_edge, 1, Modifiers::default());
        term.pointer_drag(cell_point(9, 1), Modifiers::default());
        term.pointer_up(cell_point(9, 1), Modifiers::default());
        assert_eq!(term.selected_text().as_deref(), Some("alpha beta\ngamma"));
        term.pointer_down(cell_point(7, 0), 2, Modifiers::default());
        assert_eq!(term.selected_text().as_deref(), Some("beta"));
        term.select_all();
        assert_eq!(term.selected_text().as_deref(), Some("alpha beta\ngamma"));
        assert_eq!(term.paste("a\nb"), b"a\rb");
        term.feed(b"\x1b[?2004h");
        assert_eq!(term.paste("x"), b"\x1b[200~x\x1b[201~");
    }
}
