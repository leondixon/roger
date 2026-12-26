use roger_core::{
    Color, Modifiers, PaintCommand, Point, Role, Size, ThemeMode,
};
use roger_kit::terminal::{CellSize, TermKey, Terminal};
use roger_layout::{compute_frame, Element, LayoutStyle};
use roger_text::FontEngine;

const VIM: &[u8] = include_bytes!("fixtures/vim-session.bin");
const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
    cmd: false,
};
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

fn cell() -> CellSize {
    CellSize::measure(&FontEngine::new(), 12.5)
}

fn terminal() -> Terminal {
    Terminal::new(cell(), ThemeMode::Dark)
}

fn at(col: usize, row: usize) -> Point {
    let cell = cell();
    Point::new(
        10.0 + (col as f32 + 0.25) * cell.width,
        8.0 + (row as f32 + 0.5) * cell.height,
    )
}

fn paint(terminal: &Terminal) -> Vec<PaintCommand> {
    let root = Element::column(Role::Window)
        .with_style(LayoutStyle::column().w(700.0).h(500.0))
        .child(terminal.view(true));
    let frame = compute_frame(&root, Size::new(700.0, 500.0), &FontEngine::new());
    frame.paint_list.commands
}

/// Feeds the recording up to the first occurrence of `marker` after `from`.
fn feed_until(terminal: &mut Terminal, from: usize, marker: &[u8]) -> (usize, Vec<u8>) {
    let len = VIM[from..].windows(marker.len()).position(|w| w == marker).unwrap();
    (from + len, terminal.feed(&VIM[from..from + len]))
}

#[test]
fn replays_a_recorded_vim_session() {
    let mut terminal = terminal();
    terminal.feed(b"$ vim demo.rs\r\n");

    let (split, replies) = feed_until(&mut terminal, 0, b":split\r");
    assert!(replies.starts_with(b"\x1b[2;2R"), "vim asks for the cursor position");
    let screen = terminal.visible_lines();
    assert_eq!(screen[0], "  1 fn main() {");
    assert_eq!(screen[1], "  2     let total: u32 = (1..=10).sum();");
    assert_eq!(screen[2], "  3 // typed", "text typed in insert mode");
    assert_eq!(screen[6], "  7 // 日本語 comment");
    assert_eq!(screen[7], "~");
    assert!(screen[22].starts_with("demo.rs [+]"), "{}", screen[22]);

    let (quit, _) = feed_until(&mut terminal, split, b":qa!\r");
    let screen = terminal.visible_lines();
    assert_eq!(screen.iter().filter(|l| l.starts_with("demo.rs [+]")).count(), 2);
    assert_eq!(terminal.key(TermKey::Up, NONE), b"\x1bOA", "vim sets application cursor keys");
    assert_eq!(terminal.paste("a\nb\x1b[201~"), b"\x1b[200~a\rb[201~\x1b[201~");
    assert_eq!(terminal.focus_changed(true), b"\x1b[I");

    let commands = paint(&terminal);
    let keyword = commands.iter().find_map(|c| match c {
        PaintCommand::RichText { text, .. } => {
            text.spans.iter().find(|s| s.text.trim() == "let").map(|s| s.color)
        }
        _ => None,
    });
    assert_eq!(keyword, Some(Color::from_rgba8(175, 95, 0, 255)));

    terminal.feed(&VIM[quit..]);
    assert_eq!(terminal.visible_lines()[0], "$ vim demo.rs");
    assert!(terminal.visible_lines()[2..].iter().all(String::is_empty));
    assert_eq!(terminal.key(TermKey::Up, NONE), b"\x1b[A");
    assert_eq!(terminal.paste("a\r\nb"), b"a\rb");
}

#[test]
fn any_chunking_gives_the_same_screen() {
    let mut whole = terminal();
    whole.feed(VIM);
    let mut bytes = terminal();
    for b in VIM {
        bytes.feed(&[*b]);
    }
    assert_eq!(whole.visible_lines(), bytes.visible_lines());
    let end = VIM.len() - 200;
    let (mut a, mut b) = (terminal(), terminal());
    a.feed(&VIM[..end]);
    VIM[..end].chunks(7).for_each(|c| {
        b.feed(c);
    });
    assert_eq!(a.visible_lines(), b.visible_lines());
}

#[test]
fn encodes_keys_like_xterm() {
    let mut t = terminal();
    let alt = Modifiers { alt: true, ..NONE };
    let cmd = Modifiers { cmd: true, ..NONE };
    for (key, mods, bytes) in [
        (TermKey::Char('c'), CTRL, &b"\x03"[..]),
        (TermKey::Char(' '), CTRL, b"\0"),
        (TermKey::Char('é'), NONE, "é".as_bytes()),
        (TermKey::Char('b'), alt, b"\x1bb"),
        (TermKey::Char('v'), cmd, b""),
        (TermKey::Enter, NONE, b"\r"),
        (TermKey::Backspace, NONE, b"\x7f"),
        (TermKey::Tab, SHIFT, b"\x1b[Z"),
        (TermKey::Left, CTRL, b"\x1b[1;5D"),
        (TermKey::Home, NONE, b"\x1b[H"),
        (TermKey::Delete, NONE, b"\x1b[3~"),
        (TermKey::PageUp, SHIFT, b"\x1b[5;2~"),
        (TermKey::Function(1), NONE, b"\x1bOP"),
        (TermKey::Function(5), NONE, b"\x1b[15~"),
        (TermKey::Function(12), CTRL, b"\x1b[24;5~"),
    ] {
        assert_eq!(t.key(key, mods), bytes, "{key:?} {mods:?}");
    }
}

#[test]
fn keeps_scrollback_and_returns_to_the_bottom_on_input() {
    let mut t = terminal();
    for i in 0..6000 {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    assert_eq!(t.visible_lines()[0], "line 5977");
    t.wheel(cell().height * 10.0, at(0, 0), NONE);
    assert_eq!((t.scroll_offset(), t.visible_lines()[0].as_str()), (10, "line 5967"));
    t.wheel(1e9, at(0, 0), NONE);
    assert_eq!(t.scroll_offset(), 5000);
    t.key(TermKey::Char('x'), NONE);
    assert_eq!(t.scroll_offset(), 0);
}

#[test]
fn selects_characters_words_and_lines() {
    let mut t = terminal();
    t.feed("alpha beta-gamma 日本\r\nsecond line\r\n".as_bytes());
    t.pointer_down(at(6, 0), 1, NONE);
    t.pointer_drag(at(6, 1), NONE);
    t.pointer_up(at(6, 1), NONE);
    assert_eq!(t.selected_text().unwrap(), "beta-gamma 日本\nsecond");
    let highlighted = paint(&t)
        .iter()
        .filter(|c| matches!(c, PaintCommand::Rect { fill, .. } if (fill.a - 0.28).abs() < 0.001))
        .count();
    assert_eq!(highlighted, 2);
    t.pointer_down(at(8, 0), 2, NONE);
    assert_eq!(t.selected_text().unwrap(), "beta-gamma");
    t.pointer_down(at(1, 1), 3, NONE);
    assert_eq!(t.selected_text().unwrap(), "second line\n");
    t.key(TermKey::Enter, NONE);
    assert_eq!(t.selected_text(), None);
}

#[test]
fn reports_the_mouse_only_when_asked() {
    let mut t = terminal();
    assert!(t.pointer_down(at(2, 3), 1, NONE).is_empty());
    t.pointer_up(at(2, 3), NONE);
    t.feed(b"\x1b[?1002h\x1b[?1006h");
    assert_eq!(t.pointer_down(at(2, 3), 1, NONE), b"\x1b[<0;3;4M");
    assert_eq!(t.pointer_drag(at(2, 3), NONE), b"");
    assert_eq!(t.pointer_drag(at(5, 3), NONE), b"\x1b[<32;6;4M");
    assert_eq!(t.pointer_up(at(5, 3), NONE), b"\x1b[<0;6;4m");
    assert_eq!(t.wheel(cell().height, at(0, 0), NONE), b"\x1b[<64;1;1M");
    t.feed(b"hello");
    assert!(t.pointer_down(at(0, 0), 2, SHIFT).is_empty());
    assert_eq!(t.selected_text().unwrap(), "hello");
}

#[test]
fn resizing_rewraps_long_lines() {
    let mut t = terminal();
    t.feed("x".repeat(100).as_bytes());
    assert_eq!(t.visible_lines()[1].len(), 20);
    let c = cell();
    let size = Size::new(20.5 + c.width * 120.0, 16.5 + c.height * 10.0);
    assert_eq!(t.fit(size), Some((120, 10)));
    assert_eq!(t.fit(size), None);
    assert_eq!(t.visible_lines()[0].len(), 100);
}

#[test]
fn output_cannot_reach_the_clipboard_but_can_ask_for_colours() {
    let mut t = terminal();
    assert!(t.feed(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07").is_empty());
    assert_eq!(t.feed(b"\x1b]11;?\x07"), b"\x1b]11;rgb:0c0c/0c0c/0f0f\x07");
    t.feed(b"\x1b]0;build\x07");
    assert_eq!(t.title(), Some("build"));
}

#[test]
fn unfinished_synchronised_updates_can_be_flushed() {
    let mut t = terminal();
    t.feed(b"\x1b[?2026hpartial");
    assert_eq!(t.visible_lines()[0], "");
    assert!(t.sync_deadline().is_some());
    t.finish_sync();
    assert_eq!(t.visible_lines()[0], "partial");
}

#[test]
fn every_line_drawing_character_is_drawn_or_left_to_the_font() {
    let mut t = terminal();
    let all: String = (0x2500..0x25a0).filter_map(char::from_u32).collect();
    t.feed(all.as_bytes());
    let from_font: String = paint(&t)
        .iter()
        .filter_map(|c| match c {
            PaintCommand::RichText { text, .. } => Some(text.plain_text()),
            _ => None,
        })
        .collect();
    assert_eq!(from_font, "┄┅┆┇┈┉┊┋╌╍╎╏╱╲╳");
}
