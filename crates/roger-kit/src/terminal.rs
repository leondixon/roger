//! why: output is untrusted, so OSC 52 is off and it cannot read or write the clipboard.

use crate::code::hex;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as Cell, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as Ansi, CursorShape, NamedColor, Processor, Rgb};
use roger_core::{
    Border, Color, CornerRadii, CursorKind, Edges, FontKind, FontWeight, KeyCode, Modifiers,
    PaintCommand, Point, Rect, RichText, Size, Stroke, TextAlign, TextMeasurer,
    TextSpan, TextStyle, ThemeMode, VectorPath,
};
use roger_layout::{Element, LayoutStyle};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

const SCROLLBACK_LINES: usize = 5000;
const LINE_HEIGHT: f32 = 1.35;
const PADDING: Edges = Edges::xy(10.0, 8.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellSize {
    pub font_size: f32,
    pub width: f32,
    pub height: f32,
}

impl CellSize {
    pub fn measure(measurer: &dyn TextMeasurer, font_size: f32) -> Self {
        const SAMPLE: usize = 100;
        let style = text_style(font_size, Color::WHITE);
        let sample = RichText::new(&style, vec![TextSpan::new("0".repeat(SAMPLE), &style)]);
        let layout = measurer.layout_rich(&sample, None);
        let width = layout.lines.first().map_or(layout.width, |l| l.width);
        Self {
            font_size,
            width: (width / SAMPLE as f32).max(1.0),
            height: sample.line_height_px().ceil(),
        }
    }
}

fn text_style(size: f32, color: Color) -> TextStyle {
    TextStyle {
        font: FontKind::Mono,
        size,
        weight: FontWeight::Regular,
        line_height: LINE_HEIGHT,
        color,
        align: TextAlign::Left,
        wrap: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermKey {
    Char(char),
    Enter,
    Escape,
    Backspace,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Function(u8),
}

impl From<KeyCode> for TermKey {
    fn from(key: KeyCode) -> Self {
        match key {
            KeyCode::Enter => Self::Enter,
            KeyCode::Escape => Self::Escape,
            KeyCode::Backspace => Self::Backspace,
            KeyCode::Delete => Self::Delete,
            KeyCode::Tab => Self::Tab,
            KeyCode::Left => Self::Left,
            KeyCode::Right => Self::Right,
            KeyCode::Up => Self::Up,
            KeyCode::Down => Self::Down,
            KeyCode::Home => Self::Home,
            KeyCode::End => Self::End,
            KeyCode::PageUp => Self::PageUp,
            KeyCode::PageDown => Self::PageDown,
            KeyCode::Char(c) => Self::Char(c),
        }
    }
}

#[derive(Clone, Default)]
struct Outbox(Arc<Mutex<Vec<Event>>>);

impl Outbox {
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl EventListener for Outbox {
    fn send_event(&self, event: Event) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(event);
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct HoveredLink {
    url: String,
    spans: Vec<(i32, usize, usize)>,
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
        let inner = Rect::new(0.0, 0.0, view.width, view.height).inset(PADDING);
        let size = GridSize {
            cols: ((inner.width / self.cell.width) as usize).clamp(2, 1000),
            rows: ((inner.height / self.cell.height) as usize).clamp(1, 1000),
        };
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
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.mode(TermMode::BRACKETED_PASTE) {
            // why: an escape in the pasted text could end the bracket early and run commands.
            format!("\x1b[200~{}\x1b[201~", text.replace(['\x1b', '\u{9b}'], "")).into_bytes()
        } else {
            text.into_bytes()
        }
    }

    pub fn focus_changed(&mut self, focused: bool) -> Vec<u8> {
        match (self.mode(TermMode::FOCUS_IN_OUT), focused) {
            (false, _) => Vec::new(),
            (true, true) => b"\x1b[I".to_vec(),
            (true, false) => b"\x1b[O".to_vec(),
        }
    }

    fn viewport_cell(&self, at: Point) -> (usize, usize, Side) {
        let x = ((at.x - PADDING.left) / self.cell.width).max(0.0);
        let y = ((at.y - PADDING.top) / self.cell.height).max(0.0);
        let col = x as usize;
        if col >= self.term.columns() {
            let row = (y as usize).min(self.term.screen_lines() - 1);
            return (self.term.columns() - 1, row, Side::Right);
        }
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        (col, (y as usize).min(self.term.screen_lines() - 1), side)
    }

    fn grid_cell(&self, at: Point) -> (Cell, Side) {
        let (col, row, side) = self.viewport_cell(at);
        let line = row as i32 - self.term.grid().display_offset() as i32;
        (Cell::new(Line(line), Column(col)), side)
    }

    fn mouse_report(&self, button: u8, at: Point, mods: Modifiers, release: bool) -> Vec<u8> {
        let (col, row, _) = self.viewport_cell(at);
        let code = button
            + if mods.shift { 4 } else { 0 }
            + if mods.alt { 8 } else { 0 }
            + if mods.ctrl { 16 } else { 0 };
        if self.mode(TermMode::SGR_MOUSE) {
            let end = if release { 'm' } else { 'M' };
            return format!("\x1b[<{code};{};{}{end}", col + 1, row + 1).into_bytes();
        }
        // why: the old encoding has one byte per coordinate, so far cells cannot be reported.
        let coordinate = |v: usize| u8::try_from(v + 33).ok();
        let code = if release { code | 3 } else { code };
        match (coordinate(col), coordinate(row)) {
            (Some(x), Some(y)) => vec![0x1b, b'[', b'M', code + 32, x, y],
            _ => Vec::new(),
        }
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
            let key = if lines > 0.0 { TermKey::Up } else { TermKey::Down };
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
        self.term.selection_to_string().filter(|text| !text.is_empty())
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

    fn strict_viewport_cell(&self, at: Point) -> Option<(i32, usize)> {
        let x = at.x - PADDING.left;
        let y = at.y - PADDING.top;
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let col = (x / self.cell.width) as usize;
        let row = (y / self.cell.height) as usize;
        if col >= self.term.columns() || row >= self.term.screen_lines() {
            return None;
        }
        Some((row as i32, col))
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
        let (target_row, target_col) = self.strict_viewport_cell(point)?;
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
                cells.push((byte_start, row as i32, col, width));
            }
        }
        for (start, end) in find_http_urls(&text) {
            let mut spans: Vec<(i32, usize, usize)> = Vec::new();
            let mut hit = false;
            for &(byte_start, row, col, width) in &cells {
                if byte_start < start || byte_start >= end {
                    continue;
                }
                let col_end = col + width;
                if row == target_row && target_col >= col && target_col < col_end {
                    hit = true;
                }
                match spans.last_mut() {
                    Some((r, _, span_end)) if *r == row && *span_end == col => {
                        *span_end = col_end;
                    }
                    _ => spans.push((row, col, col_end)),
                }
            }
            if hit {
                return Some(HoveredLink {
                    url: text[start..end].to_string(),
                    spans,
                });
            }
        }
        None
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
        let mut painter = Painter {
            cell: self.cell,
            background: self.color(Ansi::Named(NamedColor::Background), false),
            fills: Vec::new(),
            text: Vec::new(),
        };
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        let selection_fill = match self.theme {
            ThemeMode::Dark => hex(0x60a5fa).with_alpha(0.28),
            ThemeMode::Light => hex(0x3b82f6).with_alpha(0.24),
        };
        let cursor = content.cursor;
        let cursor_color = self.color(Ansi::Named(NamedColor::Cursor), false);
        let block_cursor = focused && cursor.shape == CursorShape::Block;
        let mut selected: Vec<(i32, usize, usize)> = Vec::new();
        for cell in content.display_iter {
            let row = cell.point.line.0 + offset;
            let col = cell.point.column.0;
            if content.selection.is_some_and(|s| s.contains(cell.point)) {
                match selected.last_mut() {
                    Some((r, _, end)) if *r == row && *end == col => *end += 1,
                    _ => selected.push((row, col, col + 1)),
                }
            }
            if cell.flags.intersects(SPACERS) {
                continue;
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let mut fg = self.color(cell.fg, bold);
            let mut bg = self.color(cell.bg, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if block_cursor && cell.point == cursor.point {
                (fg, bg) = (painter.background, cursor_color);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = fg.with_alpha(fg.a * 0.6);
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            painter.fill_cell(row, col, if wide { 2 } else { 1 }, bg);
            if cell.flags.contains(Flags::HIDDEN) {
                continue;
            }
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
            let strike = cell.flags.contains(Flags::STRIKEOUT);
            if matches!(cell.c, ' ' | '\t') && !underline && !strike {
                continue;
            }
            let style = text_style(self.cell.font_size, fg);
            let span = TextSpan {
                weight: if bold { FontWeight::Bold } else { FontWeight::Regular },
                italic: cell.flags.contains(Flags::ITALIC),
                underline,
                strike,
                ..TextSpan::new(if cell.c == '\t' { ' ' } else { cell.c }, &style)
            };
            painter.glyph(row, col, span, cell.zerowidth());
        }
        for (row, from, to) in selected {
            let bounds = painter.bounds(row, from, to - from);
            painter.fills.push(rect(bounds, selection_fill, None));
        }
        let row = cursor.point.line.0 + offset;
        let drawn = cursor.shape != CursorShape::Hidden && !block_cursor;
        if drawn && row < self.term.screen_lines() as i32 {
            let cell = painter.bounds(row, cursor.point.column.0, 1);
            let thin = Rect { width: 1.5, ..cell };
            let low = Rect::new(cell.x, cell.bottom() - 2.0, cell.width, 2.0);
            let mark = match cursor.shape {
                CursorShape::Beam if focused => rect(thin, cursor_color, None),
                CursorShape::Underline if focused => rect(low, cursor_color, None),
                _ => rect(cell, Color::TRANSPARENT, Some(Border::new(1.0, cursor_color))),
            };
            painter.text.push(mark);
        }
        if let Some(hovered) = &self.hovered_link {
            let link_underline = match self.theme {
                ThemeMode::Dark => hex(0x60a5fa).with_alpha(0.75),
                ThemeMode::Light => hex(0x2563eb).with_alpha(0.75),
            };
            for &(row, from, to) in &hovered.spans {
                if row >= 0 && row < self.term.screen_lines() as i32 && to > from {
                    let bounds = painter.bounds(row, from, to - from);
                    let line = Rect::new(bounds.x, bounds.bottom() - 2.0, bounds.width, 1.0);
                    painter.text.push(rect(line, link_underline, None));
                }
            }
        }
        let mut commands = painter.fills;
        commands.append(&mut painter.text);
        let label = self.title().unwrap_or("Terminal");
        let style = LayoutStyle::default().w_full().h_full().padding(PADDING).clip();
        let cursor_kind = if self.hover_cmd && self.hovered_link.is_some() {
            CursorKind::Pointer
        } else {
            CursorKind::Text
        };
        Element::drawing(commands)
            .with_label(label)
            .with_cursor(cursor_kind)
            .with_background(painter.background)
            .with_style(style)
    }
}

const SPACERS: Flags = Flags::WIDE_CHAR_SPACER.union(Flags::LEADING_WIDE_CHAR_SPACER);

fn trim_url_trailing(mut url: &str) -> &str {
    while let Some(last) = url.chars().last() {
        let strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '>' => true,
            ')' => {
                let opens = url.chars().filter(|&c| c == '(').count();
                let closes = url.chars().filter(|&c| c == ')').count();
                closes > opens
            }
            ']' => {
                let opens = url.chars().filter(|&c| c == '[').count();
                let closes = url.chars().filter(|&c| c == ']').count();
                closes > opens
            }
            _ => false,
        };
        if strip {
            url = &url[..url.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    url
}

fn find_http_urls(line: &str) -> Vec<(usize, usize)> {
    let mut urls = Vec::new();
    let mut cursor = 0;
    while cursor < line.len() {
        let rest = &line[cursor..];
        let http = rest.find("http://");
        let https = rest.find("https://");
        let rel = match (http, https) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => break,
        };
        let start = cursor + rel;
        let scheme_len = if line[start..].starts_with("https://") {
            8
        } else {
            7
        };
        let prev = line[..start].chars().next_back();
        if prev.is_some_and(|c| c.is_ascii_alphanumeric()) {
            cursor = start + scheme_len;
            continue;
        }
        let mut raw_end = start + scheme_len;
        for (offset, ch) in line[start + scheme_len..].char_indices() {
            if ch.is_whitespace()
                || ch.is_control()
                || matches!(ch, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
            {
                break;
            }
            raw_end = start + scheme_len + offset + ch.len_utf8();
        }
        let trimmed = trim_url_trailing(&line[start..raw_end]);
        let end = start + trimmed.len();
        let after_scheme = &trimmed[scheme_len..];
        if !after_scheme.is_empty()
            && !after_scheme.starts_with('/')
            && !after_scheme.starts_with('?')
            && !after_scheme.starts_with('#')
        {
            urls.push((start, end));
            cursor = end.max(start + scheme_len);
        } else {
            cursor = start + scheme_len;
        }
    }
    urls
}

fn encode_key(key: TermKey, mods: Modifiers, app_cursor: bool) -> Vec<u8> {
    let modifier = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
    let letter = |c: char, ss3: bool| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{c}").into_bytes()
        } else if ss3 {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| {
        if modifier > 1 {
            format!("\x1b[{n};{modifier}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    let with_alt = |bytes: &[u8]| {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        if mods.alt {
            out.push(0x1b);
        }
        out.extend_from_slice(bytes);
        out
    };
    match key {
        TermKey::Char(c) => {
            let control = mods.ctrl.then(|| control_byte(c)).flatten();
            match control {
                Some(byte) => with_alt(&[byte]),
                None => with_alt(c.encode_utf8(&mut [0; 4]).as_bytes()),
            }
        }
        TermKey::Enter => with_alt(b"\r"),
        TermKey::Escape => with_alt(b"\x1b"),
        TermKey::Backspace => with_alt(if mods.ctrl { b"\x08" } else { b"\x7f" }),
        TermKey::Tab if mods.shift => b"\x1b[Z".to_vec(),
        TermKey::Tab => with_alt(b"\t"),
        TermKey::Up => letter('A', app_cursor),
        TermKey::Down => letter('B', app_cursor),
        TermKey::Right => letter('C', app_cursor),
        TermKey::Left => letter('D', app_cursor),
        TermKey::Home => letter('H', app_cursor),
        TermKey::End => letter('F', app_cursor),
        TermKey::Insert => tilde(2),
        TermKey::Delete => tilde(3),
        TermKey::PageUp => tilde(5),
        TermKey::PageDown => tilde(6),
        TermKey::Function(n @ 1..=4) => letter((b'P' + n - 1) as char, true),
        TermKey::Function(n @ 5..=12) => {
            tilde([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n) - 5])
        }
        TermKey::Function(_) => Vec::new(),
    }
}

fn control_byte(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        ' ' | '@' | '2' => Some(0),
        '[' | '3' => Some(27),
        '\\' | '4' => Some(28),
        ']' | '5' => Some(29),
        '^' | '6' => Some(30),
        '_' | '-' | '/' | '7' => Some(31),
        '?' | '8' => Some(127),
        _ => None,
    }
}

fn palette(index: usize, theme: ThemeMode) -> Color {
    const DARK: [u32; 16] = [
        0x18181b, 0xf87171, 0x4ade80, 0xfacc15, 0x60a5fa, 0xc084fc, 0x22d3ee, 0xe4e4e7, 0x71717a,
        0xfca5a5, 0x86efac, 0xfde047, 0x93c5fd, 0xd8b4fe, 0x67e8f9, 0xffffff,
    ];
    const LIGHT: [u32; 16] = [
        0x18181b, 0xdc2626, 0x16a34a, 0xca8a04, 0x2563eb, 0x9333ea, 0x0891b2, 0xe4e4e7, 0x71717a,
        0xef4444, 0x22c55e, 0xeab308, 0x3b82f6, 0xa855f7, 0x06b6d4, 0xfafafa,
    ];
    let dark = theme == ThemeMode::Dark;
    let base = if dark { &DARK } else { &LIGHT };
    let foreground = if dark { 0xececf0 } else { 0x18181b };
    let cube = |v: usize| if v == 0 { 0 } else { (v * 40 + 55) as u8 };
    match index {
        0..=15 => hex(base[index]),
        16..=231 => {
            let i = index - 16;
            Color::from_rgba8(cube(i / 36), cube(i / 6 % 6), cube(i % 6), 255)
        }
        232..=255 => {
            let v = ((index - 232) * 10 + 8) as u8;
            Color::from_rgba8(v, v, v, 255)
        }
        i if i == NamedColor::Background as usize => hex(if dark { 0x0c0c0f } else { 0xf7f7f8 }),
        i if i == NamedColor::Cursor as usize => hex(if dark { 0x60a5fa } else { 0x18181b }),
        i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
            hex(base[i - NamedColor::DimBlack as usize]).with_alpha(0.6)
        }
        i if i == NamedColor::DimForeground as usize => hex(foreground).with_alpha(0.6),
        _ => hex(foreground),
    }
}

fn rect(bounds: Rect, fill: Color, border: Option<Border>) -> PaintCommand {
    PaintCommand::Rect {
        bounds,
        radii: CornerRadii::zero(),
        fill,
        border,
        shadow: None,
    }
}

struct Painter {
    cell: CellSize,
    background: Color,
    fills: Vec<PaintCommand>,
    text: Vec<PaintCommand>,
}

struct Run {
    row: i32,
    end: usize,
}

impl Painter {
    fn bounds(&self, row: i32, col: usize, cols: usize) -> Rect {
        let CellSize { width, height, .. } = self.cell;
        Rect::new(
            col as f32 * width,
            row as f32 * height,
            cols as f32 * width,
            height,
        )
    }

    fn fill_cell(&mut self, row: i32, col: usize, cols: usize, color: Color) {
        if color == self.background {
            return;
        }
        let bounds = self.bounds(row, col, cols);
        if let Some(PaintCommand::Rect { bounds: last, fill, .. }) = self.fills.last_mut() {
            if *fill == color && last.y == bounds.y && (last.right() - bounds.x).abs() < 0.01 {
                last.width += bounds.width;
                return;
            }
        }
        self.fills.push(rect(bounds, color, None));
    }

    fn run(&self) -> Option<Run> {
        let PaintCommand::RichText { bounds, text, .. } = self.text.last()? else {
            return None;
        };
        let cells = |s: &TextSpan| if s.text.is_ascii() { s.text.len() } else { usize::MAX / 2 };
        let start = (bounds.x / self.cell.width).round() as usize;
        Some(Run {
            row: (bounds.y / self.cell.height).round() as i32,
            end: text.spans.iter().map(cells).sum::<usize>().saturating_add(start),
        })
    }

    fn glyph(&mut self, row: i32, col: usize, span: TextSpan, marks: Option<&[char]>) {
        let c = span.text.chars().next().unwrap_or(' ');
        let bounds = self.bounds(row, col, 1);
        if marks.is_none() && box_glyph(c, bounds, span.color, &mut self.text) {
            return;
        }
        // why: glyphs from fallback fonts are not one cell wide, so only ASCII may share a run.
        let run = self.run().filter(|r| c.is_ascii() && r.row == row && r.end <= col);
        if let (Some(run), Some(PaintCommand::RichText { bounds, text, .. })) =
            (run, self.text.last_mut())
        {
            let text = Arc::make_mut(text);
            let gap = col - run.end;
            bounds.width += self.cell.width * (gap + 1) as f32;
            if gap > 0 {
                let style = text_style(self.cell.font_size, span.color);
                text.spans.push(TextSpan::new(" ".repeat(gap), &style));
            }
            match text.spans.last_mut() {
                Some(last) if same_style(last, &span) => last.text.push(c),
                _ => text.spans.push(span),
            }
            return;
        }
        let style = text_style(self.cell.font_size, span.color);
        let mut span = span;
        span.text.extend(marks.into_iter().flatten());
        self.text.push(PaintCommand::RichText {
            bounds,
            text: Arc::new(RichText::new(&style, vec![span])),
            select: None,
        });
    }
}

fn same_style(a: &TextSpan, b: &TextSpan) -> bool {
    (a.color, a.weight, a.italic, a.underline, a.strike)
        == (b.color, b.weight, b.italic, b.underline, b.strike)
}

/// why: left, right, up, down arm weight (1-3) from U+2500; `----` is the font's, `r...` rounded.
const BOX_ARMS: &str = "\
1100 2200 0011 0022 ---- ---- ---- ---- ---- ---- ---- ---- 0101 0201 0102 0202 \
1001 2001 1002 2002 0110 0210 0120 0220 1010 2010 1020 2020 0111 0211 0121 0112 \
0122 0221 0212 0222 1011 2011 1021 1012 1022 2021 2012 2022 1101 2101 1201 2201 \
1102 2102 1202 2202 1110 2110 1210 2210 1120 2120 1220 2220 1111 2111 1211 2211 \
1121 1112 1122 2121 1221 2112 1212 2221 2212 2122 1222 2222 ---- ---- ---- ---- \
3300 0033 0301 0103 0303 3001 1003 3003 0310 0130 0330 3010 1030 3030 0311 0133 \
0333 3011 1033 3033 3301 1103 3303 3310 1130 3330 3311 1133 3333 r101 r001 r010 \
r110 ---- ---- ---- 1000 0010 0100 0001 2000 0020 0200 0002 1200 0012 2100 0021 ";

/// why: font glyphs would leave gaps between cells.
fn box_glyph(c: char, cell: Rect, color: Color, out: &mut Vec<PaintCommand>) -> bool {
    match c {
        '\u{2500}'..='\u{257f}' => {
            let at = (c as usize - 0x2500) * 5;
            box_lines(&BOX_ARMS.as_bytes()[at..at + 4], cell, color, out)
        }
        '\u{2580}'..='\u{259f}' => {
            block_element(c as u32 - 0x2580, cell, color, out);
            true
        }
        _ => false,
    }
}

fn box_lines(arms: &[u8], cell: Rect, color: Color, out: &mut Vec<PaintCommand>) -> bool {
    const LIGHT: f32 = 1.0;
    const HEAVY: f32 = 2.0;
    const DOUBLE_GAP: f32 = 1.5;
    if arms[0] == b'-' {
        return false;
    }
    let snap = |v: f32| (v * 2.0).round() / 2.0;
    let center = Point::new(snap(cell.center().x), snap(cell.center().y));
    if arms[0] == b'r' {
        // why: the three digits after `r` are right, up and down; no right arm means left.
        let side = if arms[1] == b'1' { cell.right() } else { cell.x };
        let end = if arms[2] == b'1' { cell.y } else { cell.bottom() };
        let r = (cell.width * 0.5).min(cell.height * 0.5);
        let toward = if end > center.y { r } else { -r };
        out.push(PaintCommand::Path {
            path: Arc::new(
                VectorPath::default()
                    .move_to(Point::new(center.x, end))
                    .line_to(Point::new(center.x, center.y + toward))
                    .quad_to(center, Point::new(side, center.y)),
            ),
            fill: None,
            stroke: Some(Stroke::new(LIGHT, color)),
        });
        return true;
    }
    let arm = |i: usize| arms[i] - b'0';
    for i in 0..4 {
        let weight = arm(i);
        if weight == 0 {
            continue;
        }
        let across = if i < 2 { [arm(2), arm(3)] } else { [arm(0), arm(1)] };
        let opposite = arm(i ^ 1);
        let inset = |side: i8| -> f32 {
            let doubled = across.contains(&3);
            match (weight == 3, doubled) {
                (true, true) => {
                    let facing = across[usize::from(side > 0)];
                    if facing == 3 { DOUBLE_GAP } else { -DOUBLE_GAP }
                }
                (false, true) if opposite == 0 && !across.contains(&0) => DOUBLE_GAP,
                (false, true) if opposite == 0 => -DOUBLE_GAP,
                _ => 0.0,
            }
        };
        let (thickness, lines): (f32, &[i8]) = match weight {
            1 => (LIGHT, &[0]),
            2 => (HEAVY, &[0]),
            _ => (LIGHT, &[-1, 1]),
        };
        for &side in lines {
            let shift = f32::from(side) * DOUBLE_GAP - thickness * 0.5;
            let start = inset(side) - thickness * 0.5;
            let bounds = match i {
                0 => Rect::new(cell.x, center.y + shift, center.x - start - cell.x, thickness),
                1 => Rect::new(
                    center.x + start,
                    center.y + shift,
                    cell.right() - center.x - start,
                    thickness,
                ),
                2 => Rect::new(center.x + shift, cell.y, thickness, center.y - start - cell.y),
                _ => Rect::new(
                    center.x + shift,
                    center.y + start,
                    thickness,
                    cell.bottom() - center.y - start,
                ),
            };
            join_or_push(bounds, color, out);
        }
    }
    true
}

/// why: touching rectangles are merged so that lines have no seams.
fn join_or_push(bounds: Rect, color: Color, out: &mut Vec<PaintCommand>) {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    if let Some(PaintCommand::Rect { bounds: last, fill, .. }) = out.last_mut() {
        let level = near(last.y, bounds.y) && near(last.height, bounds.height);
        if *fill == color && level && last.x <= bounds.x && last.right() + 0.01 >= bounds.x {
            last.width = last.width.max(bounds.right() - last.x);
            return;
        }
    }
    out.push(rect(bounds, color, None));
}

fn block_element(code: u32, cell: Rect, color: Color, out: &mut Vec<PaintCommand>) {
    let part = |x: f32, y: f32, w: f32, h: f32| {
        Rect::new(
            cell.x + cell.width * x,
            cell.y + cell.height * y,
            cell.width * w,
            cell.height * h,
        )
    };
    let eighth = |n: u32| n as f32 / 8.0;
    // why: quadrant bits are upper left, upper right, lower left, lower right.
    const QUADRANTS: [u8; 10] = [
        0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111,
    ];
    match code {
        0x00 => join_or_push(part(0.0, 0.0, 1.0, 0.5), color, out),
        0x01..=0x08 => {
            let h = eighth(code);
            join_or_push(part(0.0, 1.0 - h, 1.0, h), color, out);
        }
        0x09..=0x0f => join_or_push(part(0.0, 0.0, eighth(0x10 - code), 1.0), color, out),
        0x10 => join_or_push(part(0.5, 0.0, 0.5, 1.0), color, out),
        0x11..=0x13 => {
            let shade = color.with_alpha(color.a * (code - 0x10) as f32 * 0.25);
            join_or_push(part(0.0, 0.0, 1.0, 1.0), shade, out);
        }
        0x14 => join_or_push(part(0.0, 0.0, 1.0, 0.125), color, out),
        0x15 => join_or_push(part(0.875, 0.0, 0.125, 1.0), color, out),
        _ => {
            let bits = QUADRANTS[(code - 0x16) as usize];
            for (bit, x, y) in [(8, 0.0, 0.0), (4, 0.5, 0.0), (2, 0.0, 0.5), (1, 0.5, 0.5)] {
                if bits & bit != 0 {
                    join_or_push(part(x, y, 0.5, 0.5), color, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
