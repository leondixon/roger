use crate::editor::EditCommand;
use crate::rich::MarkdownView;
use crate::{
    scroll_area, text_field, virtual_list, FieldProps, Host, Interaction,
    MemoryClipboard,
};
use roger_core::{
    BlockBreak, Color, FrameOutput, InputEvent, KeyCode, Modifiers, PaintCommand, Point,
    PointerButton, Rect, ResolvedTokens, RichText, Role, Selectable, Size, TextMeasurer, TextSpan,
    TextStyle, UiAction,
};
use roger_layout::{compute_frame, Element, LayoutStyle};
use roger_text::FontEngine;
use std::convert::Infallible;

const WINDOW: Size = Size::new(400.0, 400.0);

struct App {
    first: String,
    note: String,
    log: Vec<String>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            first: "alpha beta gamma".into(),
            note: String::new(),
            log: Vec::new(),
        }
    }
}

type View = fn(&App, &Interaction, &ResolvedTokens) -> Element;

struct Driver {
    app: App,
    ui: Interaction,
    view: View,
    tokens: ResolvedTokens,
    fonts: FontEngine,
    frame: FrameOutput,
    clipboard: MemoryClipboard,
    now: f64,
}

impl Driver {
    fn new(view: View) -> Self {
        let mut d = Self {
            app: App::default(),
            ui: Interaction::default(),
            view,
            tokens: crate::tests::sample_tokens(roger_core::ThemeMode::Dark),
            fonts: FontEngine::new(),
            frame: FrameOutput::default(),
            clipboard: MemoryClipboard::default(),
            now: 1.0,
        };
        d.wait(0.0);
        d
    }

    fn apply(&mut self, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::InputChanged { text, .. } => self.app.note = text,
                UiAction::Custom(name) => self.app.log.push(name),
                _ => {}
            }
        }
    }

    fn wait(&mut self, secs: f64) {
        self.now += secs;
        self.ui.advance(self.now);
        let (app, tokens, view, fonts) = (&self.app, &self.tokens, self.view, &self.fonts);
        self.frame = self
            .ui
            .settle_with_text(tokens, fonts, |ui| {
                Ok::<_, Infallible>(compute_frame(&view(app, ui, tokens), WINDOW, fonts))
            })
            .unwrap();
        let actions = self.ui.take_actions();
        self.apply(actions);
    }

    fn send(&mut self, event: InputEvent) -> bool {
        let r = self.ui.handle(
            &event,
            &mut Host {
                frame: &self.frame,
                measurer: &self.fonts,
                clipboard: &mut self.clipboard,
                now: self.now,
            },
        );
        self.apply(r.actions);
        if r.repaint {
            self.ui
                .repaint_selection(&mut self.frame, &self.tokens, &self.fonts);
        } else {
            self.wait(0.01);
        }
        r.handled
    }

    fn edit(&mut self, command: EditCommand) -> bool {
        let r = self.ui.edit(
            command,
            &mut Host {
                frame: &self.frame,
                measurer: &self.fonts,
                clipboard: &mut self.clipboard,
                now: self.now,
            },
        );
        self.apply(r.actions);
        self.wait(0.01);
        r.handled
    }

    fn chord(&mut self, key: KeyCode, modifiers: Modifiers) -> bool {
        self.send(InputEvent::KeyDown { key, modifiers })
    }

    fn cmd(&mut self, c: char) -> bool {
        self.chord(
            KeyCode::Char(c),
            Modifiers {
                cmd: true,
                ..Modifiers::default()
            },
        )
    }

    fn down_with(&mut self, point: Point, shift: bool) {
        self.send(InputEvent::PointerMove(point));
        self.send(InputEvent::PointerDown {
            point,
            button: PointerButton::Primary,
            modifiers: Modifiers {
                shift,
                ..Modifiers::default()
            },
        });
    }

    fn down(&mut self, point: Point) {
        self.down_with(point, false);
    }

    fn up(&mut self, point: Point) {
        self.send(InputEvent::PointerUp {
            point,
            button: PointerButton::Primary,
        });
    }

    fn click(&mut self, point: Point) {
        // why: far enough apart that two clicks are not a double click.
        self.wait(1.0);
        self.down(point);
        self.up(point);
    }

    fn drag(&mut self, from: Point, to: Point) {
        self.wait(1.0);
        self.down(from);
        self.send(InputEvent::PointerMove(to));
        self.up(to);
    }

    fn bounds(&self, id: &str) -> Rect {
        self.frame
            .ui_tree
            .find_by_test_id(id)
            .unwrap_or_else(|| panic!("no {id} in\n{}", self.frame.ui_tree.format_indented()))
            .bounds
    }

    fn start(&self, id: &str) -> Point {
        let b = self.bounds(id);
        Point::new(b.x + 0.5, b.y + 8.0)
    }

    fn end(&self, id: &str) -> Point {
        let b = self.bounds(id);
        Point::new(b.right() - 0.5, b.bottom() - 4.0)
    }

    fn after(&self, id: &str, before: &str) -> Point {
        let width = self.fonts.measure(before, &style(), None).width;
        let start = self.start(id);
        Point::new(start.x + width + 1.0, start.y)
    }

    fn selected(&self) -> String {
        self.ui.selected_text().unwrap_or_default()
    }

    fn highlights(&self) -> usize {
        let color = self.tokens.accent_color.with_alpha(0.32);
        self.frame
            .paint_list
            .commands
            .iter()
            .filter(|c| matches!(c, PaintCommand::Rect { fill, .. } if *fill == color))
            .count()
    }
}

fn style() -> TextStyle {
    TextStyle {
        size: 14.0,
        color: Color::WHITE,
        ..TextStyle::default()
    }
}

fn para(key: &str, text: &str) -> Element {
    let style = style();
    Element::rich_text(RichText::new(&style, vec![TextSpan::new(text, &style)]))
        .with_test_id(key)
        .with_style(LayoutStyle::default().shrink(0.0))
        .with_selectable(Selectable {
            key: key.into(),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        })
}

fn column(id: &str) -> Element {
    Element::column(Role::Region)
        .with_test_id(id)
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
}

fn root() -> Element {
    Element::column(Role::Window)
        .with_style(LayoutStyle::column().w_full().h_full().gap(8.0))
}

fn link_event(_: crate::rich::MdEvent) -> Option<UiAction> {
    Some(UiAction::Custom("link".into()))
}

fn page(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let button = Element::row(Role::Button)
        .with_test_id("button")
        .with_action(UiAction::Custom("pressed".into()))
        .with_style(LayoutStyle::row().w_full().shrink(0.0))
        .child(para("label", "Press me"));
    let mut markdown = MarkdownView::new("doc");
    markdown.events = Some(&link_event);
    root()
        .child(
            column("first")
                .selection_region("first")
                .child(para("a", &app.first))
                .child(para("b", "delta epsilon")),
        )
        .child(
            column("second")
                .selection_region("second")
                .child(para("c", "zeta")),
        )
        .child(button)
        .child(
            column("markdown").child(markdown.view("[there](https://x.test) and on\n\nlast", tokens)),
        )
        .child(
            text_field(
                ui,
                "note",
                FieldProps {
                    value: Some(&app.note),
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_test_id("note")
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
        .child(column("blank").with_style(LayoutStyle::column().w_full().h(30.0).shrink(0.0)))
}

fn lines(_: &App, _: &Interaction, _: &ResolvedTokens) -> Element {
    root().child(
        column("lines")
            .selection_region("lines")
            .child(para("l", "one two\nthree four")),
    )
}

const ROWS: usize = 200;

fn log(_: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let list = virtual_list(ui, "list", ROWS, 24.0, tokens, |i| {
        column(&format!("wrap{i}")).child(para(&format!("row/{i}"), &format!("row {i}")))
    });
    root().child(
        column("frame")
            .with_style(LayoutStyle::column().w_full().h(200.0).shrink(0.0))
            .selection_region("log")
            .child(list.with_style(LayoutStyle::column().w_full().h(200.0))),
    )
}

fn side_by_side(_: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let area = scroll_area(ui, "area", tokens)
        .with_style(LayoutStyle::column().w_full().h(100.0))
        .selection_region("area")
        .children((0..20).map(|i| para(&format!("p{i}"), &format!("paragraph {i}"))));
    root().child(area)
}

fn rows(from: usize, to: usize) -> String {
    let rows: Vec<String> = (from..=to).map(|i| format!("row {i}")).collect();
    rows.join("\n\n")
}

#[test]
fn dragging_selects_in_reading_order_both_ways_and_copies_it() {
    let mut d = Driver::new(page);
    let (from, to) = (d.start("a"), d.end("b"));
    d.drag(from, to);
    assert_eq!(d.selected(), "alpha beta gamma\n\ndelta epsilon");
    assert_eq!(d.highlights(), 2);
    let shown = d.ui.selection().expect("shown after release").clone();
    assert_eq!(shown.text, d.selected());
    assert_eq!(shown.region, "first");
    let (a, b) = (d.bounds("a"), d.bounds("b"));
    assert!((shown.bounds.y - a.y).abs() < 1.0 && shown.bounds.bottom() <= b.bottom() + 1.0);
    assert!(d.cmd('c'));
    assert_eq!(d.clipboard.text.as_deref(), Some(shown.text.as_str()));

    d.drag(to, from);
    assert_eq!(d.selected(), shown.text);
}

#[test]
fn a_selection_stays_in_the_region_it_started_in() {
    let mut d = Driver::new(page);
    let (from, past) = (d.after("a", "alpha "), d.end("c"));
    d.drag(from, past);
    assert_eq!(d.selected(), "beta gamma\n\ndelta epsilon");

    let (from, past) = (d.start("c"), d.start("a"));
    d.drag(from, past);
    assert_eq!(d.selected(), "");

    let inside = d.after("a", "al");
    d.click(inside);
    assert!(d.cmd('a'));
    assert_eq!(d.selected(), "alpha beta gamma\n\ndelta epsilon");
    assert_eq!(d.highlights(), 2);
}

#[test]
fn an_unmarked_markdown_document_is_its_own_region() {
    let mut d = Driver::new(page);
    let b = d.bounds("markdown");
    let tail = Point::new(b.x + 250.0, b.y + 8.0);
    d.click(tail);
    d.cmd('a');
    assert_eq!(d.selected(), "there and on\n\nlast");
    d.wait(0.01);
    assert_eq!(d.ui.selection().map(|s| s.region.as_str()), Some("doc"));
}

#[test]
fn double_click_takes_a_word_and_triple_click_a_line() {
    let mut d = Driver::new(lines);
    let start = d.start("l");
    let p = Point::new(d.after("l", "th").x, start.y + 20.0);
    d.wait(1.0);
    d.down(p);
    d.up(p);
    d.down(p);
    d.up(p);
    assert_eq!(d.selected(), "three");
    d.down(p);
    d.up(p);
    assert_eq!(d.selected(), "three four");
}

#[test]
fn dragging_after_a_double_click_extends_by_words() {
    let mut d = Driver::new(page);
    let p = d.after("a", "alpha b");
    d.wait(1.0);
    d.down(p);
    d.up(p);
    d.down(p);
    let back = d.after("a", "al");
    d.send(InputEvent::PointerMove(back));
    d.up(back);
    assert_eq!(d.selected(), "alpha beta");
}

#[test]
fn shift_click_extends_from_where_the_selection_began() {
    let mut d = Driver::new(page);
    let from = d.after("a", "alpha ");
    d.click(from);
    let to = d.end("b");
    d.wait(1.0);
    d.down_with(to, true);
    d.up(to);
    assert_eq!(d.selected(), "beta gamma\n\ndelta epsilon");
}

#[test]
fn escape_and_a_click_elsewhere_clear_it() {
    let mut d = Driver::new(page);
    let (from, to) = (d.start("a"), d.end("a"));
    d.drag(from, to);
    assert!(d.chord(KeyCode::Escape, Modifiers::default()));
    assert_eq!(d.selected(), "");
    assert_eq!(d.highlights(), 0);
    assert!(d.ui.selection().is_none());

    for target in ["blank", "button", "note", "c"] {
        d.drag(from, to);
        let p = d.bounds(target).center();
        d.click(p);
        assert_eq!(d.selected(), "", "{target}");
    }
}

#[test]
fn pressing_a_button_or_a_link_does_not_select_and_dragging_a_link_does_not_open_it() {
    let mut d = Driver::new(page);
    let button = d.bounds("button");
    d.drag(
        Point::new(button.x + 2.0, button.y + 8.0),
        Point::new(button.x + 60.0, button.y + 8.0),
    );
    assert_eq!(d.selected(), "");
    assert_eq!(d.app.log, ["pressed"]);

    let b = d.bounds("markdown");
    let link = Point::new(b.x + 10.0, b.y + 8.0);
    d.drag(link, Point::new(link.x + 14.0, link.y));
    assert_eq!(d.app.log, ["pressed"]);
    assert_eq!(d.selected(), "");
    d.click(link);
    assert_eq!(d.app.log, ["pressed", "link"]);
}

#[test]
fn a_focused_field_keeps_its_own_copy_and_select_all() {
    let mut d = Driver::new(page);
    let (from, to) = (d.start("a"), d.end("a"));
    d.drag(from, to);
    let field = d.bounds("note").center();
    d.click(field);
    d.send(InputEvent::TextInput("typed".into()));
    d.cmd('a');
    d.cmd('c');
    assert_eq!(d.clipboard.text.as_deref(), Some("typed"));
    assert_eq!(d.selected(), "");

    d.drag(from, to);
    assert!(d.ui.edit_state(&d.frame).is_some_and(|s| s.has_selection));
    d.cmd('c');
    assert_eq!(d.clipboard.text.as_deref(), Some("alpha beta gamma"));
}

#[test]
fn the_edit_menu_copies_and_selects_all_page_text() {
    let mut d = Driver::new(page);
    assert!(!d.edit(EditCommand::Copy));
    let p = d.start("a");
    d.click(p);
    assert!(d.edit(EditCommand::SelectAll));
    assert!(d.edit(EditCommand::Copy));
    assert_eq!(
        d.clipboard.text.as_deref(),
        Some("alpha beta gamma\n\ndelta epsilon")
    );
}

#[test]
fn moving_the_pointer_repaints_the_highlight_without_a_new_layout() {
    let mut d = Driver::new(page);
    let (from, to) = (d.start("a"), d.end("b"));
    d.wait(1.0);
    d.down(from);
    let commands = d.frame.paint_list.commands.len();
    for _ in 0..3 {
        d.send(InputEvent::PointerMove(to));
        assert_eq!(d.highlights(), 2);
        assert_eq!(d.frame.paint_list.commands.len(), commands + 2);
        d.send(InputEvent::PointerMove(d.end("a")));
        assert_eq!(d.highlights(), 1);
        assert_eq!(d.frame.paint_list.commands.len(), commands + 1);
    }
    assert!(d.ui.selection().is_none(), "nothing to act on mid drag");
}

#[test]
fn it_survives_text_being_appended_but_not_changed() {
    let mut d = Driver::new(page);
    let (from, to) = (d.start("a"), d.after("a", "alpha beta "));
    d.drag(from, to);
    let selected = d.selected();
    d.app.first.push_str(" and more");
    d.wait(0.01);
    assert_eq!(d.selected(), selected);
    d.app.first = "something else".into();
    d.wait(0.01);
    assert_eq!(d.selected(), "");
}

#[test]
fn dragging_past_the_edge_scrolls_and_keeps_extending() {
    let mut d = Driver::new(side_by_side);
    let (from, below) = (d.start("p0"), Point::new(390.0, 160.0));
    d.wait(1.0);
    d.down(from);
    d.send(InputEvent::PointerMove(below));
    assert!(d.ui.is_animating());
    for _ in 0..60 {
        d.wait(0.02);
    }
    d.up(below);
    d.wait(1.0);
    d.wait(1.0);
    assert!(!d.ui.is_animating(), "released");
    assert!(d.selected().ends_with("paragraph 19"), "{}", d.selected());
    assert!(d.selected().starts_with("paragraph 0\n\nparagraph 1\n\n"));
}

#[test]
fn a_windowed_list_keeps_the_rows_that_scrolled_out() {
    let mut d = Driver::new(log);
    let (from, below) = (d.start("row/0"), Point::new(380.0, 260.0));
    d.wait(1.0);
    d.down(from);
    d.send(InputEvent::PointerMove(below));
    for _ in 0..40 {
        d.wait(0.02);
    }
    d.up(below);
    let selected = d.selected();
    let last: usize = selected.rsplit(' ').next().unwrap().parse().unwrap();
    assert!(last > 20, "{last}");
    assert_eq!(selected, rows(0, last));

    d.send(InputEvent::PointerMove(d.bounds("frame").center()));
    d.send(InputEvent::Scroll {
        delta_x: 0.0,
        delta_y: 4000.0,
        precise: true,
        modifiers: Modifiers::default(),
    });
    for _ in 0..5 {
        d.wait(0.02);
    }
    assert!(d.frame.ui_tree.find_by_test_id("row/0").is_none());
    assert_eq!(d.selected(), selected);
    assert!(d.ui.selection().is_none(), "none of it is on screen");
    assert!(d.cmd('c'));
    assert_eq!(d.clipboard.text, Some(selected.clone()));

    d.send(InputEvent::Scroll {
        delta_x: 0.0,
        delta_y: -8000.0,
        precise: true,
        modifiers: Modifiers::default(),
    });
    for _ in 0..5 {
        d.wait(0.02);
    }
    assert_eq!(d.selected(), selected);
    assert!(d.highlights() > 0);
}
