use super::*;
use crate::{
    completions, discard_bar, drag_preview, guard_close, menu, modal, popover, scroll_area,
    stick_to_end, text_field, tooltip_layer, virtual_list, FieldProps, MenuItem,
};
use roger_core::{ApproxTextMeasurer, Color, Rect, Secrecy, Size, UiCommand, WebContent};
use roger_layout::{compute_frame, Element, LayoutStyle, Placement};
use std::convert::Infallible;

const WINDOW: Size = Size::new(400.0, 300.0);

#[derive(Default)]
struct App {
    text: String,
    note: String,
    modal: bool,
    pane: bool,
    rows: usize,
    newest: String,
    log: Vec<UiAction>,
}

type View = fn(&App, &Interaction, &ResolvedTokens) -> Element;

struct Driver {
    app: App,
    ui: Interaction,
    view: View,
    tokens: ResolvedTokens,
    frame: FrameOutput,
    clipboard: MemoryClipboard,
    now: f64,
}

fn custom(name: &str) -> UiAction {
    UiAction::Custom(name.into())
}

fn sample_tokens(theme: roger_core::ThemeMode) -> roger_core::ResolvedTokens {
    use roger_core::{AccentName, Color, ResolvedTokens, ThemeMode};
    let dark = theme == ThemeMode::Dark;
    ResolvedTokens {
        theme,
        accent: AccentName::Indigo,
        generation: 1,
        bg_sidebar: Color::parse_css(if dark { "#08090a" } else { "#f4f5f7" }).unwrap(),
        bg_chat: Color::parse_css(if dark { "#101012" } else { "#ffffff" }).unwrap(),
        bg_surface: Color::parse_css(if dark { "#16171b" } else { "#eceef2" }).unwrap(),
        bg_surface_hover: Color::parse_css(if dark { "#1e2026" } else { "#e3e6ec" }).unwrap(),
        bg_surface_active: Color::parse_css(if dark { "#252730" } else { "#d9dde5" }).unwrap(),
        bg_track: Color::parse_css(if dark { "#16171b" } else { "#eceef2" }).unwrap(),
        bg_track_active: Color::parse_css(if dark { "#252730" } else { "#ffffff" }).unwrap(),
        bg_composer: Color::parse_css(if dark { "#1c1d22" } else { "#f2f3f6" }).unwrap(),
        code_bg: Color::TRANSPARENT,
        code_header_bg: Color::TRANSPARENT,
        code_divider: Color::TRANSPARENT,
        code_button_bg: Color::TRANSPARENT,
        inline_code_bg: Color::TRANSPARENT,
        bg_elevated: Color::parse_css(if dark { "#22242c" } else { "#ffffff" }).unwrap(),
        bg_selected: Color::parse_css(if dark {
            "rgba(255, 255, 255, 0.065)"
        } else {
            "rgba(0, 0, 0, 0.055)"
        })
        .unwrap(),
        sidebar_row_hover: Color::parse_css(if dark {
            "rgba(255, 255, 255, 0.045)"
        } else {
            "rgba(0, 0, 0, 0.045)"
        })
        .unwrap(),
        glass_pill_bg: Color::parse_css(if dark { "#16171b" } else { "#ffffff" }).unwrap(),
        border_subtle: Color::parse_css(if dark {
            "rgba(255, 255, 255, 0.068)"
        } else {
            "rgba(0, 0, 0, 0.075)"
        })
        .unwrap(),
        border_medium: Color::parse_css(if dark {
            "rgba(255, 255, 255, 0.12)"
        } else {
            "rgba(0, 0, 0, 0.13)"
        })
        .unwrap(),
        border_strong: Color::parse_css(if dark {
            "rgba(255, 255, 255, 0.20)"
        } else {
            "rgba(0, 0, 0, 0.22)"
        })
        .unwrap(),
        text_primary: Color::parse_css(if dark { "#eef0f2" } else { "#17181c" }).unwrap(),
        text_strong: Color::parse_css(if dark { "#f7f8f8" } else { "#08090a" }).unwrap(),
        text_secondary: Color::parse_css(if dark { "#9aa0a9" } else { "#4f535a" }).unwrap(),
        text_muted: Color::parse_css(if dark { "#8b9099" } else { "#5f646c" }).unwrap(),
        spark: Color::parse_css(if dark { "#d99b52" } else { "#9e651d" }).unwrap(),
        success: Color::parse_css(if dark { "#3fb950" } else { "#1a7330" }).unwrap(),
        warning: Color::parse_css(if dark { "#d4a72c" } else { "#8a5a00" }).unwrap(),
        danger: Color::parse_css(if dark { "#e5484d" } else { "#c4262b" }).unwrap(),
        danger_fill: Color::parse_css("#c4262b").unwrap(),
        danger_fill_hover: Color::parse_css("#a91f24").unwrap(),
        merged: Color::parse_css(if dark { "#a371f7" } else { "#8250df" }).unwrap(),
        ticket_triage: Color::parse_css(if dark { "#e3b341" } else { "#8a5a00" }).unwrap(),
        ticket_backlog: Color::parse_css(if dark { "#8b9099" } else { "#5f646c" }).unwrap(),
        ticket_todo: Color::parse_css(if dark { "#9aa0a9" } else { "#525760" }).unwrap(),
        ticket_in_progress: Color::parse_css(if dark { "#58a6ff" } else { "#0b5cad" }).unwrap(),
        ticket_in_review: Color::parse_css(if dark { "#b392f0" } else { "#6b3fc0" }).unwrap(),
        ticket_done: Color::parse_css(if dark { "#3fb950" } else { "#1a7330" }).unwrap(),
        ticket_cancelled: Color::parse_css(if dark { "#8b9099" } else { "#5f646c" }).unwrap(),
        accent_color: Color::parse_css("#5e6ad2").unwrap(),
        accent_hover: Color::parse_css(if dark { "#4f5bc4" } else { "#4e5bc4" }).unwrap(),
        accent_soft: Color::parse_css(if dark {
            "rgba(94, 106, 210, 0.16)"
        } else {
            "rgba(94, 106, 210, 0.12)"
        })
        .unwrap(),
        accent_border: Color::parse_css(if dark {
            "rgba(94, 106, 210, 0.36)"
        } else {
            "rgba(94, 106, 210, 0.32)"
        })
        .unwrap(),
        accent_text: Color::parse_css(if dark { "#8c95ee" } else { "#4652bd" }).unwrap(),
        text_on_accent: Color::WHITE,
        focus_ring: Color::parse_css(if dark { "#7b84e8" } else { "#5e6ad2" }).unwrap(),
        unread_dot: Color::parse_css("#5e6ad2").unwrap(),
        shadow_pop: Color::parse_css(if dark {
            "rgba(0, 0, 0, 0.38)"
        } else {
            "rgba(0, 0, 0, 0.14)"
        })
        .unwrap(),
        shadow_modal: Color::parse_css(if dark {
            "rgba(0, 0, 0, 0.40)"
        } else {
            "rgba(0, 0, 0, 0.18)"
        })
        .unwrap(),
        shadow_toast: Color::parse_css(if dark {
            "rgba(0, 0, 0, 0.35)"
        } else {
            "rgba(0, 0, 0, 0.14)"
        })
        .unwrap(),
        shadow_pill: Color::parse_css("rgba(0, 0, 0, 0.42)").unwrap(),
        size_2xs: 10.0,
        size_xs: 11.0,
        size_sm: 12.0,
        size_base: 13.0,
        size_ui: 13.5,
        size_md: 14.0,
        size_lg: 16.0,
        line_height: 1.45,
        radius_sm: 6.0,
        radius_md: 8.0,
        radius_lg: 12.0,
        radius_xl: 18.0,
        radius_pill: 24.0,
        row_h: 32.0,
        space_1: 4.0,
        space_2: 8.0,
        space_3: 12.0,
        space_4: 16.0,
        space_5: 20.0,
        space_6: 24.0,
    }
}

impl Driver {
    fn new(app: App, view: View) -> Self {
        let mut d = Self {
            app,
            ui: Interaction::default(),
            view,
            tokens: sample_tokens(roger_core::ThemeMode::Dark),
            frame: FrameOutput::default(),
            clipboard: MemoryClipboard::default(),
            now: 1.0,
        };
        d.wait(0.0);
        d
    }

    fn apply(&mut self, actions: Vec<UiAction>) {
        for action in actions {
            match &action {
                UiAction::InputChanged { id, text } if id == "text" => self.app.text = text.clone(),
                UiAction::InputChanged { id, text } if id == "note" => self.app.note = text.clone(),
                UiAction::Custom(name) if name == "open-modal" => self.app.modal = true,
                UiAction::Custom(name) if name == "close-modal" => self.app.modal = false,
                UiAction::Custom(name) if name == "close-pane" => self.app.pane = false,
                _ => {}
            }
            self.app.log.push(action);
        }
    }

    fn wait(&mut self, secs: f64) {
        self.now += secs;
        self.ui.advance(self.now);
        let (app, tokens, view) = (&self.app, &self.tokens, self.view);
        self.frame = self
            .ui
            .settle(tokens, |ui| {
                Ok::<_, Infallible>(compute_frame(
                    &view(app, ui, tokens),
                    WINDOW,
                    &ApproxTextMeasurer,
                ))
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
                measurer: &ApproxTextMeasurer,
                clipboard: &mut self.clipboard,
                now: self.now,
            },
        );
        self.apply(r.actions);
        self.wait(0.01);
        r.handled
    }

    fn edit(&mut self, command: EditCommand) -> bool {
        let r = self.ui.edit(
            command,
            &mut Host {
                frame: &self.frame,
                measurer: &ApproxTextMeasurer,
                clipboard: &mut self.clipboard,
                now: self.now,
            },
        );
        self.apply(r.actions);
        self.wait(0.01);
        r.handled
    }

    fn key(&mut self, key: KeyCode) -> bool {
        self.chord(key, Modifiers::default())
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

    fn shift(&mut self, key: KeyCode) -> bool {
        self.chord(
            key,
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        )
    }

    fn text(&mut self, text: &str) -> bool {
        self.send(InputEvent::TextInput(text.into()))
    }

    fn bounds(&self, id: &str) -> Rect {
        self.frame
            .ui_tree
            .find_by_test_id(id)
            .unwrap_or_else(|| panic!("no {id} in\n{}", self.frame.ui_tree.format_indented()))
            .bounds
    }

    fn shows(&self, id: &str) -> bool {
        self.frame.ui_tree.find_by_test_id(id).is_some()
    }

    fn down(&mut self, p: Point, button: PointerButton) -> bool {
        self.send(InputEvent::PointerDown {
            point: p,
            button,
            modifiers: Modifiers::default(),
        })
    }

    fn up(&mut self, p: Point) -> bool {
        self.send(InputEvent::PointerUp {
            point: p,
            button: PointerButton::Primary,
        })
    }

    fn click(&mut self, id: &str) {
        let p = self.bounds(id).center();
        self.send(InputEvent::PointerMove(p));
        self.down(p, PointerButton::Primary);
        self.up(p);
    }

    fn wheel(&mut self, dy: f32) {
        self.send(InputEvent::Scroll {
            delta_x: 0.0,
            delta_y: dy,
            precise: true,
            modifiers: Modifiers::default(),
        });
    }

    fn focused(&self) -> Option<&str> {
        self.ui.focus.focused_test_id.as_deref()
    }

    fn fired(&self, name: &str) -> usize {
        self.app.log.iter().filter(|a| **a == custom(name)).count()
    }
}

fn btn(id: &str) -> Element {
    Element::row(Role::Button)
        .with_test_id(id)
        .with_action(custom(id))
        .with_focusable(true)
        .with_style(LayoutStyle::row().h(24.0).shrink(0.0))
}

fn root() -> Element {
    Element::column(Role::Window)
        .with_test_id("root")
        .with_style(LayoutStyle::column().w_full().h_full())
}

fn field_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    root()
        .child(btn("before"))
        .child(
            text_field(
                ui,
                "text",
                FieldProps {
                    value: Some(&app.text),
                    lines: 1..=3,
                    on_submit: Some(custom("submit")),
                    catch_all: true,
                    ..FieldProps::default()
                },
                tokens,
            )
            .with_style(LayoutStyle::default()),
        )
        .child(
            text_field(ui, "note", FieldProps::default(), tokens)
                .with_style(LayoutStyle::default()),
        )
}

#[test]
fn typing_goes_to_the_catch_all_field_and_reports_every_change() {
    let mut d = Driver::new(App::default(), field_view);
    assert!(d.text("hi 👋"));
    assert_eq!(d.focused(), Some("text"));
    assert_eq!(d.app.text, "hi 👋");
    d.key(KeyCode::Backspace);
    assert_eq!(d.app.text, "hi ");
    d.shift(KeyCode::Enter);
    d.text("x");
    assert_eq!(d.app.text, "hi \nx");
    assert_eq!(d.fired("submit"), 0);
    d.key(KeyCode::Enter);
    assert_eq!(d.fired("submit"), 1);
}

#[test]
fn field_adopts_text_the_application_changed() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("draft");
    d.app.text.clear();
    d.wait(0.01);
    assert_eq!(d.ui.editors.text("text"), "");
    d.text("n");
    assert_eq!(d.app.text, "n");
}

#[test]
fn field_without_a_value_keeps_its_own_text() {
    let mut d = Driver::new(App::default(), field_view);
    d.click("note");
    d.text("own");
    d.text("ed\n");
    assert_eq!(d.ui.editors.text("note"), "owned ");
}

#[test]
fn selects_copies_cuts_pastes_and_undoes() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("one two");
    d.cmd('a');
    d.cmd('c');
    assert_eq!(d.clipboard.text.as_deref(), Some("one two"));
    d.key(KeyCode::Right);
    d.cmd('v');
    assert_eq!(d.app.text, "one twoone two");
    d.cmd('z');
    assert_eq!(d.app.text, "one two");
    d.cmd('a');
    d.cmd('x');
    assert_eq!(d.app.text, "");
    d.cmd('z');
    assert_eq!(d.app.text, "one two");
}

#[test]
fn the_edit_menu_acts_on_the_focused_field() {
    let mut d = Driver::new(App::default(), field_view);
    let state = |d: &Driver| {
        d.ui.edit_state(&d.frame)
            .map(|s| (s.can_undo, s.can_redo, s.has_selection, s.has_text))
    };
    assert_eq!(state(&d), None);
    assert!(!d.edit(EditCommand::SelectAll), "nothing to act on");
    d.text("one two");
    assert_eq!(state(&d), Some((true, false, false, true)));
    assert!(d.edit(EditCommand::DeleteSelection));
    assert_eq!(d.app.text, "one two");
    d.edit(EditCommand::SelectAll);
    assert_eq!(state(&d), Some((true, false, true, true)));
    d.edit(EditCommand::Copy);
    d.edit(EditCommand::DeleteSelection);
    assert_eq!(d.app.text, "");
    d.edit(EditCommand::Undo);
    assert_eq!(d.app.text, "one two");
    assert_eq!(state(&d).map(|s| s.1), Some(true));
    d.edit(EditCommand::Redo);
    d.edit(EditCommand::Paste);
    assert_eq!(d.app.text, "one two");

    d.send(InputEvent::Ime(ImeEvent::Preedit {
        text: "に".into(),
        cursor: None,
    }));
    assert_eq!(state(&d), None, "the input method owns the field");
    assert!(d.edit(EditCommand::Paste));
    assert_eq!(d.app.text, "one two");
}

#[test]
fn pasting_goes_where_typing_goes() {
    let mut d = Driver::new(App::default(), field_view);
    d.clipboard.text = Some("pasted".into());
    d.click("before");
    assert!(d.cmd('v'));
    assert_eq!((d.focused(), d.app.text.as_str()), (Some("text"), "pasted"));
    d.click("note");
    d.edit(EditCommand::PasteText);
    assert_eq!(d.ui.editors.text("note"), "pasted");
}

fn attachment_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    Element::column(Role::Region)
        .with_test_id("composer")
        .accepts_files()
        .child(field_view(app, ui, tokens))
}

#[test]
fn files_go_to_the_target_around_the_focused_field() {
    let paths = vec!["/tmp/a.png".to_string()];
    let attached = UiAction::DropFiles {
        target: "composer".into(),
        paths: paths.clone(),
    };
    let files = MemoryClipboard {
        text: Some("a.png".into()),
        files: paths.clone(),
    };

    let mut d = Driver::new(App::default(), attachment_view);
    d.clipboard = files.clone();
    d.click("note");
    d.cmd('v');
    assert_eq!(d.app.log.last(), Some(&attached));
    assert_eq!(d.ui.editors.text("note"), "");
    d.edit(EditCommand::PasteText);
    assert_eq!(d.ui.editors.text("note"), "a.png");

    d.app.log.clear();
    let drop = InputEvent::FilesDrop {
        point: Point::new(390.0, 290.0),
        paths,
    };
    d.send(drop.clone());
    assert_eq!(d.app.log, [attached]);

    let mut d = Driver::new(App::default(), field_view);
    d.clipboard = files;
    d.click("note");
    assert!(!d.send(drop), "nothing here takes files");
    d.cmd('v');
    assert_eq!(d.ui.editors.text("note"), "a.png");
}

#[test]
fn a_right_click_aims_the_context_menu_at_the_text() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("one two");
    d.edit(EditCommand::SelectAll);
    let b = d.bounds("text");
    let inside = Point::new(b.x + 4.0, b.center().y);
    assert!(!d.down(inside, PointerButton::Secondary), "the menu is the host's");
    assert_eq!(d.ui.editors.get("text").unwrap().selected_text(), "one two");
    d.key(KeyCode::Right);
    d.down(inside, PointerButton::Secondary);
    let caret = d.ui.editors.get("text").unwrap().caret();
    assert!(caret < 2, "{caret}");
    d.click("before");
    d.down(d.bounds("note").center(), PointerButton::Secondary);
    assert_eq!(d.focused(), Some("note"));
}

#[test]
fn japanese_input_composes_in_place_and_commits_once() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("a");
    for (text, at) in [("n", 1), ("に", 3), ("にほんご", 12), ("日本語", 9)] {
        d.send(InputEvent::Ime(ImeEvent::Preedit {
            text: text.into(),
            cursor: Some((at, at)),
        }));
    }
    assert_eq!(d.app.text, "a");
    assert_eq!(
        d.frame.interaction.editor("text").unwrap().display_text,
        "a日本語"
    );
    let area = d.ui.ime_area(&d.frame).unwrap();
    assert!(area.x > d.bounds("text").x);
    assert!(d.key(KeyCode::Enter), "keys belong to the input method");
    assert_eq!(d.fired("submit"), 0);
    d.send(InputEvent::Ime(ImeEvent::Preedit {
        text: String::new(),
        cursor: None,
    }));
    d.send(InputEvent::Ime(ImeEvent::Commit("日本語".into())));
    assert_eq!(d.app.text, "a日本語");
    d.key(KeyCode::Backspace);
    assert_eq!(d.app.text, "a日本");
}

#[test]
fn leaving_a_field_keeps_composed_text() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("a");
    d.send(InputEvent::Ime(ImeEvent::Preedit {
        text: "か".into(),
        cursor: None,
    }));
    d.click("before");
    assert_eq!(d.app.text, "aか");
}

#[test]
fn mouse_places_the_caret_and_drags_a_selection() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("hello world");
    let b = d.bounds("text");
    let char_w = 13.0 * 0.54;
    let at = |chars: f32| Point::new(b.x + chars * char_w, b.y + 6.0);
    d.down(at(5.0), PointerButton::Primary);
    d.send(InputEvent::PointerMove(at(9.0)));
    d.send(InputEvent::PointerMove(Point::new(
        b.right() + 500.0,
        290.0,
    )));
    assert_eq!(d.ui.editors.get("text").unwrap().selected_text(), " world");
    d.up(at(0.0));
    d.now += 1.0;
    let p = at(2.0);
    d.down(p, PointerButton::Primary);
    d.up(p);
    d.down(p, PointerButton::Primary);
    assert_eq!(d.ui.editors.get("text").unwrap().selected_text(), "hello");
}

#[test]
fn field_grows_then_scrolls_inside_and_follows_the_caret() {
    let mut d = Driver::new(App::default(), field_view);
    let one = d.bounds("text").height;
    d.text("a\nb");
    assert_eq!(d.bounds("text").height, one * 2.0);
    d.text("\nc\nd\ne");
    assert_eq!(d.bounds("text").height, one * 3.0);
    let region = d.frame.interaction.editor("text").unwrap();
    assert_eq!(region.scroll.y, one * 2.0);
    let p = d.bounds("text").center();
    d.send(InputEvent::PointerMove(p));
    d.wheel(-1000.0);
    assert_eq!(d.frame.interaction.editor("text").unwrap().scroll.y, 0.0);
}

#[test]
fn caret_blinks_without_a_layout() {
    let mut d = Driver::new(App::default(), field_view);
    d.text("a");
    let caret = |f: &FrameOutput| {
        let i = f.interaction.editor("text").unwrap().caret_command.unwrap();
        match &f.paint_list.commands[i] {
            PaintCommand::Rect { fill, .. } => fill.a,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(caret(&d.frame), 1.0);
    let wake = d.ui.next_blink(&d.frame).unwrap();
    d.ui.advance(wake + 0.001);
    assert!(d.ui.blink(&mut d.frame, &d.tokens));
    assert_eq!(caret(&d.frame), 0.0);
}

fn modal_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let dirty = !app.note.is_empty();
    let close = guard_close(ui, "dialog", dirty, custom("close-modal"));
    let mut page = root()
        .child(btn("first"))
        .child(btn("open-modal"))
        .child(btn("last"));
    if app.pane {
        page = page.child(
            Element::column(Role::Region)
                .with_test_id("pane")
                .on_escape(custom("close-pane"))
                .child(btn("in-pane")),
        );
    }
    page.children(modal(ui, "dialog", app.modal, Some(close), || {
        Element::column(Role::Dialog)
            .with_test_id("card")
            .with_style(LayoutStyle::column().w(200.0))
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
                .with_style(LayoutStyle::default()),
            )
            .child(
                btn("pick").with_action(UiAction::Ui(UiCommand::TogglePopover {
                    id: "picker".into(),
                    anchor: AnchorTo::Node("pick".into()),
                })),
            )
            .child(discard_bar(ui, "dialog", custom("close-modal"), tokens).unwrap_or(btn("ok")))
            .children(menu(
                ui,
                "picker",
                Placement::default(),
                vec![
                    MenuItem::new("apple", "Apple", custom("apple")),
                    MenuItem::new("pear", "Pear", custom("pear")).disabled(true),
                    MenuItem::new("plum", "Plum", custom("plum")),
                ],
                tokens,
            ))
    }))
}

#[test]
fn modal_traps_tab_and_returns_focus() {
    let mut d = Driver::new(App::default(), modal_view);
    d.key(KeyCode::Tab);
    d.key(KeyCode::Tab);
    assert_eq!(d.focused(), Some("open-modal"));
    d.key(KeyCode::Enter);
    assert_eq!(d.focused(), Some("note"));
    let mut seen = Vec::new();
    for _ in 0..4 {
        d.key(KeyCode::Tab);
        seen.push(d.focused().unwrap().to_string());
    }
    assert_eq!(seen, ["pick", "ok", "note", "pick"]);
    d.shift(KeyCode::Tab);
    d.shift(KeyCode::Tab);
    assert_eq!(d.focused(), Some("ok"));
    d.key(KeyCode::Escape);
    assert!(!d.app.modal);
    assert_eq!(d.focused(), Some("open-modal"));
    assert!(d.shows("card"), "still fading out");
    d.wait(0.05);
    d.wait(0.2);
    assert!(!d.shows("card"));
}

#[test]
fn escape_closes_one_layer_at_a_time() {
    let app = App {
        pane: true,
        modal: true,
        ..App::default()
    };
    let mut d = Driver::new(app, modal_view);
    d.click("pick");
    assert_eq!(d.focused(), Some("apple"));
    d.key(KeyCode::Escape);
    assert!(!d.shows("picker") && d.app.modal && d.app.pane);
    assert_eq!(d.focused(), Some("pick"));
    d.key(KeyCode::Escape);
    assert!(!d.app.modal && d.app.pane);
    d.key(KeyCode::Escape);
    assert!(!d.app.pane);
    assert!(!d.key(KeyCode::Escape), "left for the application");
}

#[test]
fn unsaved_changes_ask_before_closing() {
    let mut d = Driver::new(
        App {
            modal: true,
            ..App::default()
        },
        modal_view,
    );
    d.text("x");
    d.key(KeyCode::Tab);
    d.key(KeyCode::Escape);
    assert!(d.app.modal);
    assert_eq!(d.focused(), Some("dialog:discard-keep"));
    d.key(KeyCode::Escape);
    assert!(d.app.modal && !d.shows("dialog:discard"));
    d.key(KeyCode::Escape);
    d.click("dialog:discard-confirm");
    assert!(!d.app.modal);
}

#[test]
fn backdrop_closes_only_when_the_whole_click_is_on_it() {
    let mut d = Driver::new(
        App {
            modal: true,
            ..App::default()
        },
        modal_view,
    );
    let inside = d.bounds("card").center();
    let outside = Point::new(5.0, 5.0);
    d.down(inside, PointerButton::Primary);
    d.up(outside);
    assert!(d.app.modal);
    d.now += 1.0;
    d.down(outside, PointerButton::Primary);
    d.up(outside);
    assert!(!d.app.modal);
    assert_eq!(
        d.fired("first"),
        0,
        "nothing behind the backdrop was clicked"
    );
}

#[test]
fn menu_moves_by_arrow_and_letter_skips_disabled_and_closes_on_choice() {
    let mut d = Driver::new(
        App {
            modal: true,
            ..App::default()
        },
        modal_view,
    );
    d.click("pick");
    d.key(KeyCode::Down);
    assert_eq!(d.focused(), Some("plum"));
    d.key(KeyCode::Down);
    assert_eq!(d.focused(), Some("apple"));
    d.text("p");
    assert_eq!(d.focused(), Some("plum"));
    d.key(KeyCode::Enter);
    assert_eq!(d.fired("plum"), 1);
    assert!(!d.shows("picker"));
    assert_eq!(d.focused(), Some("pick"));
}

#[test]
fn a_focus_request_outlives_the_popover_closed_before_it() {
    let mut d = Driver::new(
        App {
            modal: true,
            ..App::default()
        },
        modal_view,
    );
    d.click("pick");
    assert!(d.shows("picker"));
    let close = UiCommand::ClosePopover {
        id: "picker".into(),
    };
    d.ui.command(close, &d.frame);
    d.ui.command(UiCommand::Focus { id: "note".into() }, &d.frame);
    d.wait(0.01);
    d.wait(0.2);
    assert_eq!(d.focused(), Some("note"));
}

#[test]
fn trigger_button_toggles_and_outside_press_closes() {
    let mut d = Driver::new(
        App {
            modal: true,
            ..App::default()
        },
        modal_view,
    );
    d.click("pick");
    assert!(d.shows("picker"));
    d.click("pick");
    assert!(!d.shows("picker"));
    d.click("pick");
    let p = d.bounds("note").center();
    d.down(p, PointerButton::Primary);
    d.up(p);
    assert!(!d.shows("picker") && d.app.modal);
    assert_eq!(d.focused(), Some("note"));
}

fn completion_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let items = ui
        .editors
        .get("text")
        .and_then(|e| e.trigger('/'))
        .map(|t| {
            ["plan", "play", "review"]
                .iter()
                .filter(|s| s.starts_with(t.query))
                .map(|s| {
                    MenuItem::new(
                        format!("skill-{s}"),
                        *s,
                        UiAction::Ui(UiCommand::InsertText {
                            id: "text".into(),
                            text: format!("/{s} "),
                            range: Some(t.range),
                        }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    field_view(app, ui, tokens).children(completions(
        ui,
        "skills",
        "text",
        Placement::default(),
        items,
        tokens,
    ))
}

#[test]
fn completions_are_driven_from_the_field() {
    let mut d = Driver::new(App::default(), completion_view);
    d.text("do /pl");
    assert_eq!(d.ui.popovers.highlighted.as_deref(), Some("skill-plan"));
    d.key(KeyCode::Down);
    assert_eq!(d.focused(), Some("text"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.text, "do /play ");
    assert_eq!(d.fired("submit"), 0);
    d.text("/r");
    d.key(KeyCode::Escape);
    assert!(!d.shows("skills"));
    d.key(KeyCode::Enter);
    assert_eq!(d.fired("submit"), 1);
}

fn pointer_view(_: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    root()
        .child(
            btn("row")
                .on_context(UiAction::Ui(UiCommand::OpenPopover {
                    id: "ctx".into(),
                    anchor: AnchorTo::Pointer,
                }))
                .on_double_click(custom("double"))
                .draggable("task:7")
                .with_tooltip("A row"),
        )
        .child(btn("pan").draggable(""))
        .child(btn("bin").accepts_drop("task:").accepts_files())
        .child(btn("other").accepts_drop("file:"))
        .children(popover(ui, "ctx", Placement::default(), tokens, || {
            Element::column(Role::Menu).child(btn("rename"))
        }))
        .children(drag_preview(ui, |payload| btn("ghost").with_label(payload)))
        .children(tooltip_layer(ui, tokens))
}

#[test]
fn clicks_need_release_on_the_same_element() {
    let mut d = Driver::new(App::default(), pointer_view);
    let (row, other) = (d.bounds("other").center(), d.bounds("bin").center());
    d.down(row, PointerButton::Primary);
    assert_eq!(d.fired("other"), 0);
    d.up(other);
    assert_eq!(d.fired("other") + d.fired("bin"), 0);
    d.click("other");
    assert_eq!(d.fired("other"), 1);
}

#[test]
fn pressed_test_id_sets_on_down_and_clears_on_up_leave_and_cancel() {
    let mut d = Driver::new(App::default(), pointer_view);
    let (btn, away) = (d.bounds("other").center(), d.bounds("bin").center());
    assert_eq!(d.ui.pressed_test_id.as_deref(), None);

    d.down(btn, PointerButton::Primary);
    assert!(d.ui.is_pressed("other"));
    d.up(btn);
    assert_eq!(d.ui.pressed_test_id.as_deref(), None);

    d.down(btn, PointerButton::Primary);
    assert!(d.ui.is_pressed("other"));
    d.send(InputEvent::PointerMove(away));
    assert_eq!(d.ui.pressed_test_id.as_deref(), None);
    d.up(away);

    d.down(btn, PointerButton::Primary);
    assert!(d.ui.is_pressed("other"));
    d.send(InputEvent::PointerLeave);
    assert_eq!(d.ui.pressed_test_id.as_deref(), None);

    d.down(btn, PointerButton::Primary);
    assert!(d.ui.is_pressed("other"));
    d.ui.cancel_pointer();
    assert_eq!(d.ui.pressed_test_id.as_deref(), None);
}

#[test]
fn double_and_right_click() {
    let mut d = Driver::new(App::default(), pointer_view);
    d.click("row");
    d.click("row");
    assert_eq!((d.fired("row"), d.fired("double")), (2, 1));
    let p = Point::new(50.0, 12.0);
    d.down(p, PointerButton::Secondary);
    d.wait(0.2);
    let menu = d.bounds("ctx");
    assert_eq!((menu.x, menu.y), (50.0, 18.0));
}

#[test]
fn drag_captures_the_pointer_and_reports_totals() {
    let mut d = Driver::new(App::default(), pointer_view);
    let p = d.bounds("pan").center();
    d.down(p, PointerButton::Primary);
    d.send(InputEvent::PointerMove(Point::new(p.x + 2.0, p.y)));
    d.send(InputEvent::PointerMove(Point::new(p.x + 30.0, p.y)));
    d.send(InputEvent::PointerMove(Point::new(p.x + 30.0, -50.0)));
    d.up(Point::new(p.x + 31.0, -50.0));
    let phases: Vec<_> = d
        .app
        .log
        .iter()
        .filter_map(|a| match a {
            UiAction::Drag(e) => Some((e.phase, e.dx)),
            _ => None,
        })
        .collect();
    assert_eq!(
        phases,
        [
            (DragPhase::Start, 30),
            (DragPhase::Move, 30),
            (DragPhase::End, 31)
        ]
    );
    assert_eq!(d.fired("pan"), 0, "a drag is not a click");
}

#[test]
fn drops_only_on_targets_that_accept_and_escape_cancels() {
    let mut d = Driver::new(App::default(), pointer_view);
    let (row, bin, other) = (
        d.bounds("row").center(),
        d.bounds("bin").center(),
        d.bounds("other").center(),
    );
    d.down(row, PointerButton::Primary);
    d.send(InputEvent::PointerMove(other));
    assert!(!d.ui.drag.is_over("other") && d.shows("ghost"));
    d.send(InputEvent::PointerMove(bin));
    assert!(d.ui.drag.is_over("bin"));
    d.up(bin);
    let dropped = UiAction::Drop {
        target: "bin".into(),
        payload: "task:7".into(),
    };
    assert!(d.app.log.contains(&dropped));

    d.app.log.clear();
    d.now += 1.0;
    d.down(row, PointerButton::Primary);
    d.send(InputEvent::PointerMove(bin));
    d.key(KeyCode::Escape);
    d.up(bin);
    assert!(!d.app.log.contains(&dropped));
    assert!(!d.shows("ghost"));
}

#[test]
fn files_from_the_os_land_on_a_target() {
    let mut d = Driver::new(App::default(), pointer_view);
    let bin = d.bounds("bin").center();
    d.send(InputEvent::FilesHover { point: bin });
    assert!(d.ui.drag.is_over("bin"));
    let paths = vec!["/tmp/a.png".to_string(), "/tmp/b.png".to_string()];
    d.send(InputEvent::FilesDrop {
        point: bin,
        paths: paths.clone(),
    });
    assert!(d.app.log.contains(&UiAction::DropFiles {
        target: "bin".into(),
        paths,
    }));
    assert!(!d.ui.drag.is_over("bin"));
}

#[test]
fn tooltip_waits_then_hides_on_move_and_never_takes_the_pointer() {
    let mut d = Driver::new(App::default(), pointer_view);
    let p = d.bounds("row").center();
    d.send(InputEvent::PointerMove(p));
    assert!(!d.shows("tooltip"));
    assert!(!d.ui.previews("row"));
    let wake = d.ui.next_tooltip(&d.frame).unwrap();
    d.wait(wake - d.now + 0.001);
    assert!(d.ui.previews("row") && !d.shows("tooltip"));
    let wake = d.ui.next_tooltip(&d.frame).unwrap();
    d.wait(wake - d.now + 0.001);
    assert!(d.shows("tooltip"));
    assert!(!d
        .frame
        .hit_regions
        .iter()
        .any(|h| h.test_id.as_deref() == Some("tooltip")));
    d.send(InputEvent::PointerMove(d.bounds("other").center()));
    assert!(!d.shows("tooltip"));
    d.click("row");
    d.wait(2.0);
    assert!(!d.shows("tooltip"), "no tooltip after a click");
}

fn nested_view(_: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let inner = scroll_area(ui, "inner", tokens)
        .with_style(LayoutStyle::column().h(100.0).clip())
        .children((0..10).map(|i| btn(&format!("in-{i}"))));
    let outer = scroll_area(ui, "outer", tokens)
        .with_style(LayoutStyle::column().h(200.0).clip())
        .child(inner)
        .children((0..20).map(|i| btn(&format!("out-{i}"))));
    root().child(outer)
}

#[test]
fn scrolling_clips_and_moves_content_without_shrinking_it() {
    let mut d = Driver::new(App::default(), nested_view);
    let outer = d.frame.interaction.scroll("outer").unwrap();
    assert_eq!(outer.content.height, 100.0 + 20.0 * 24.0);
    assert!(outer.thumb_v.is_some());
    d.send(InputEvent::PointerMove(Point::new(50.0, 150.0)));
    d.wheel(50.0);
    assert_eq!(d.bounds("out-0").y, 50.0);
    assert!(d
        .frame
        .hit_test(Point::new(50.0, 250.0))
        .is_some_and(|h| h.test_id.as_deref() == Some("root")));
}

#[test]
fn inner_container_keeps_the_gesture_and_a_new_one_moves_the_outer() {
    let mut d = Driver::new(App::default(), nested_view);
    d.send(InputEvent::PointerMove(Point::new(50.0, 50.0)));
    d.wheel(1000.0);
    d.wheel(40.0);
    assert_eq!(d.ui.scroll.get("inner").unwrap().offset().y, 140.0);
    assert_eq!(d.ui.scroll.get("outer").unwrap().offset().y, 0.0);
    d.wait(0.3);
    d.wheel(40.0);
    assert_eq!(d.ui.scroll.get("outer").unwrap().offset().y, 40.0);
}

#[test]
fn tab_scrolls_the_focused_element_into_view_through_both_containers() {
    let mut d = Driver::new(App::default(), nested_view);
    d.shift(KeyCode::Tab);
    assert_eq!(d.focused(), Some("out-19"));
    let b = d.bounds("out-19");
    assert!(b.y >= 0.0 && b.bottom() <= 200.0, "{b:?}");
    for _ in 0..11 {
        d.key(KeyCode::Tab);
    }
    assert_eq!(d.focused(), Some("out-0"));
    d.shift(KeyCode::Tab);
    let (b, inner) = (d.bounds("in-9"), d.bounds("inner"));
    assert!(b.y >= inner.y && b.bottom() <= inner.bottom() && b.y >= 0.0);
}

fn listed_view(_: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    root().child(
        scroll_area(ui, "list", tokens)
            .with_style(LayoutStyle::column().h(100.0).clip())
            .children((0..10).map(|i| btn(&format!("row-{i}")))),
    )
}

#[test]
fn a_control_beside_the_scrollbar_thumb_takes_its_own_click() {
    let mut d = Driver::new(App::default(), listed_view);
    let list = d.frame.interaction.scroll("list").unwrap();
    let thumb = list.thumb_v.unwrap();
    let beside = Point::new(thumb.x - 1.0, thumb.center().y);
    d.down(beside, PointerButton::Primary);
    d.up(beside);
    assert_eq!(d.fired("row-0"), 1);
}

#[test]
fn dragging_the_scrollbar_thumb_scrolls_proportionally() {
    let mut d = Driver::new(App::default(), nested_view);
    let t = d
        .frame
        .interaction
        .scroll("outer")
        .unwrap()
        .thumb_v
        .unwrap();
    d.down(t.center(), PointerButton::Primary);
    d.send(InputEvent::PointerMove(Point::new(0.0, 5000.0)));
    assert_eq!(d.ui.scroll.get("outer").unwrap().distance_from_end(), 0.0);
    d.up(Point::new(0.0, 5000.0));
}

fn height_of(row: usize) -> f32 {
    20.0 + (row % 7) as f32 * 9.0
}

fn rows_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    root().child(
        virtual_list(ui, "rows", app.rows, 30.0, tokens, |i| {
            btn(&format!("row-{i}")).with_style(LayoutStyle::row().h(height_of(i)))
        })
        .with_style(LayoutStyle::column().h(300.0).clip()),
    )
}

fn rows_shown(d: &Driver) -> usize {
    d.frame
        .interaction
        .scroll("rows")
        .unwrap()
        .rows
        .as_ref()
        .unwrap()
        .heights
        .len()
}

#[test]
fn ten_thousand_uneven_rows_lay_out_only_what_is_near() {
    let mut d = Driver::new(
        App {
            rows: 10_000,
            ..App::default()
        },
        rows_view,
    );
    assert!(rows_shown(&d) < 60, "{}", rows_shown(&d));
    d.send(InputEvent::PointerMove(Point::new(50.0, 150.0)));
    let mut expected_top = 0.0;
    for _ in 0..200 {
        d.wheel(173.0);
        expected_top += 173.0;
        let mut y = 0.0;
        let row = (0..10_000)
            .find(|&i| {
                y += height_of(i);
                y > expected_top
            })
            .unwrap();
        let b = d.bounds(&format!("row-{row}"));
        assert!(b.y <= 0.5 && b.bottom() > -0.5, "row {row} at {b:?}");
        assert!(rows_shown(&d) < 60);
    }
}

#[test]
fn scrolling_up_over_unmeasured_rows_does_not_jump() {
    let mut d = Driver::new(
        App {
            rows: 10_000,
            ..App::default()
        },
        rows_view,
    );
    d.ui.command(
        UiCommand::ScrollToRow {
            id: "rows".into(),
            row: 5_000,
        },
        &d.frame.clone(),
    );
    d.wait(0.01);
    assert!(d.shows("row-5000"));
    d.send(InputEvent::PointerMove(Point::new(50.0, 150.0)));
    for _ in 0..40 {
        let anchor = d
            .frame
            .hit_test(Point::new(50.0, 100.0))
            .unwrap()
            .test_id
            .clone()
            .unwrap();
        let before = d.bounds(&anchor).y;
        d.wheel(-60.0);
        assert!((d.bounds(&anchor).y - before - 60.0).abs() < 0.6);
    }
}

fn chat_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let list = virtual_list(ui, "chat", app.rows, 30.0, tokens, |i| {
        btn(&format!("row-{i}")).with_style(LayoutStyle::row().h(height_of(i)))
    })
    .with_style(LayoutStyle::column().h(300.0).clip());
    root().child(stick_to_end(list, ui, app.newest.clone()))
}

#[test]
fn chat_sticks_to_the_end_until_scrolled_up_and_returns_on_send() {
    let mut d = Driver::new(
        App {
            rows: 100,
            ..App::default()
        },
        chat_view,
    );
    let at_end = |d: &Driver| {
        d.shows(&format!("row-{}", d.app.rows - 1))
            && (d.bounds(&format!("row-{}", d.app.rows - 1)).bottom() - 300.0).abs() < 0.6
    };
    assert!(at_end(&d));
    d.app.rows += 5;
    d.wait(0.01);
    assert!(at_end(&d));
    d.send(InputEvent::PointerMove(Point::new(50.0, 150.0)));
    d.wheel(-300.0);
    let kept = d.ui.scroll.get("chat").unwrap().offset().y;
    d.app.rows += 5;
    d.wait(0.01);
    assert_eq!(d.ui.scroll.get("chat").unwrap().offset().y, kept);
    assert!(d.ui.scroll.get("chat").unwrap().show_jump_to_end());
    d.app.newest = "m2".into();
    d.wait(0.01);
    assert!(at_end(&d));
}

#[test]
fn reduced_motion_skips_animation_and_gliding() {
    let mut d = Driver::new(
        App {
            modal: true,
            ..App::default()
        },
        modal_view,
    );
    d.ui.motion.reduced = true;
    d.app.modal = false;
    d.wait(1.0);
    assert!(!d.shows("card"));
    d.app.modal = true;
    d.wait(0.001);
    assert_eq!(d.ui.motion.value("modal:dialog", 0.0), 1.0);
    assert!(!d.ui.is_animating());
}

#[test]
fn focus_ring_shows_for_the_keyboard_only() {
    let mut d = Driver::new(App::default(), modal_view);
    let ring = |d: &Driver| {
        d.frame.paint_list.commands.iter().any(|c| {
            matches!(c, PaintCommand::Rect { fill, border: Some(b), .. }
                if *fill == Color::TRANSPARENT && b.color == d.tokens.focus_ring && b.width == 2.0)
        })
    };
    d.click("first");
    assert!(!ring(&d));
    assert!(!d.ui.is_focused("first"));
    d.key(KeyCode::Tab);
    assert!(ring(&d));
    assert!(d.ui.is_focused("open-modal"));
    assert!(
        d.frame
            .ui_tree
            .find_by_test_id("open-modal")
            .unwrap()
            .focused
    );
    let mut f = Driver::new(App::default(), field_view);
    f.click("text");
    assert!(f.ui.is_focused("text"));
    assert!(f.ui.shows_text_focus());
    assert!(!ring(&f));
}

fn late_field_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let page = root().child(btn("open"));
    if !app.modal {
        return page;
    }
    page.child(
        text_field(ui, "text", FieldProps::default(), tokens).with_style(LayoutStyle::default()),
    )
}

#[test]
fn a_field_focused_before_it_is_drawn_counts_as_typed_into() {
    let mut d = Driver::new(App::default(), late_field_view);
    d.click("open");
    d.ui.command(UiCommand::Focus { id: "text".into() }, &d.frame);
    d.app.modal = true;
    d.wait(0.1);
    assert_eq!(d.focused(), Some("text"));
    d.edit(EditCommand::Submit);
    d.wait(0.1);
    assert!(!d.ui.shows_ring());
}

fn page_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let page = WebContent::Html {
        html: String::new(),
    };
    let list = scroll_area(ui, "list", tokens)
        .with_style(LayoutStyle::column().h(200.0).clip())
        .child(btn("above").with_tooltip("A tip that hangs over the page"))
        .child(
            Element::web("page", page).with_style(LayoutStyle::column().h(150.0).shrink(0.0)),
        )
        .child(
            btn("open").with_action(UiAction::Ui(UiCommand::OpenPopover {
                id: "menu".into(),
                anchor: AnchorTo::Node("above".into()),
            })),
        )
        .children((0..10).map(|i| btn(&format!("row-{i}"))));
    root()
        .child(list)
        .children(menu(
            ui,
            "menu",
            Placement::default(),
            vec![MenuItem::new("rename", "Rename", custom("rename"))],
            tokens,
        ))
        .children(modal(
            ui,
            "dialog",
            app.modal,
            Some(custom("close-modal")),
            || btn("inside"),
        ))
        .children(tooltip_layer(ui, tokens))
}

fn visible_area(d: &Driver) -> f32 {
    let regions = d.frame.web_surfaces[0].visible_regions(WINDOW);
    regions.iter().map(|r| r.width * r.height).sum()
}

const ENTER_PAGE: fn(&UiAction) -> bool =
    |a| matches!(a, UiAction::Native(NativeAction::EnterPage { surface_id }) if surface_id == "page");

#[test]
fn layers_cut_holes_into_a_web_page_and_a_modal_hides_it() {
    let mut d = Driver::new(App::default(), page_view);
    let whole = visible_area(&d);
    assert!(whole > 0.0);
    let covered_by = |d: &Driver, id: &str| {
        let over = d.bounds(id).intersect(d.bounds("page"));
        assert!(over.width > 0.0 && over.height > 0.0, "{id} misses the page");
        let regions = d.frame.web_surfaces[0].visible_regions(WINDOW);
        assert!(regions
            .iter()
            .all(|r| r.intersect(over).width <= 0.0 || r.intersect(over).height <= 0.0));
        assert!(visible_area(d) > 0.0);
    };

    d.send(InputEvent::PointerMove(d.bounds("above").center()));
    d.wait(1.0);
    d.wait(0.2);
    covered_by(&d, "tooltip");
    d.click("open");
    d.wait(0.2);
    covered_by(&d, "menu");
    d.key(KeyCode::Escape);
    assert_eq!(visible_area(&d), whole);

    d.app.modal = true;
    d.wait(0.05);
    d.wait(0.5);
    assert_eq!(visible_area(&d), 0.0);
    d.key(KeyCode::Escape);
    d.wait(0.05);
    d.wait(0.5);
    d.wait(0.05);
    assert_eq!(visible_area(&d), whole);
}

#[test]
fn a_web_page_scrolls_and_clips_with_its_list_and_survives_leaving_it() {
    let mut d = Driver::new(App::default(), page_view);
    d.send(InputEvent::PointerMove(Point::new(50.0, 190.0)));
    let page = |d: &Driver| d.frame.web_surfaces[0].clone();
    let (before, list) = (page(&d), d.bounds("list"));
    d.wheel(60.0);
    let moved = page(&d);
    assert_eq!(moved.bounds.y, before.bounds.y - 60.0);
    assert_eq!(moved.visible_rect(WINDOW).y, list.y);
    assert_eq!(moved.visible_rect(WINDOW).height, 150.0 - 36.0);
    let thumb = d.frame.interaction.scroll("list").unwrap().thumb_v.unwrap();
    assert!(moved.occluders.contains(&thumb.intersect(moved.visible_rect(WINDOW))));
    d.wheel(120.0);
    assert!(page(&d).visible_regions(WINDOW).is_empty());
}

#[test]
fn the_keyboard_enters_a_web_page_and_comes_back() {
    let mut d = Driver::new(App::default(), page_view);
    let left = |exit| InputEvent::PageLeft {
        surface_id: "page".into(),
        exit,
    };
    let entered = InputEvent::PageEntered {
        surface_id: "page".into(),
    };
    let asked = |d: &mut Driver| {
        let asked = d.app.log.iter().any(ENTER_PAGE);
        d.app.log.clear();
        asked
    };
    d.click("above");
    assert!(!asked(&mut d));
    d.key(KeyCode::Tab);
    assert!(asked(&mut d));
    assert_eq!(d.ui.focused_page(&d.frame), Some("page"));
    d.send(entered.clone());
    d.send(left(PageExit::Next));
    assert_eq!(d.focused(), Some("open"));
    d.shift(KeyCode::Tab);
    assert!(asked(&mut d));
    d.send(left(PageExit::Previous));
    assert_eq!(d.focused(), Some("above"));

    d.send(entered.clone());
    assert_eq!(d.focused(), Some("page"), "a click entered the page");
    assert!(!d.ui.shows_ring());
    d.app.log.clear();
    d.send(left(PageExit::Escape));
    assert_eq!(d.focused(), Some("page"));
    assert!(d.ui.shows_ring());
    assert!(!asked(&mut d), "the keyboard stays on the canvas");
    assert!(d.key(KeyCode::Enter));
    assert!(asked(&mut d), "Enter goes back in");

    d.click("above");
    assert!(!d.send(left(PageExit::Next)), "focus has already moved on");
    assert_eq!(d.focused(), Some("above"));
}

#[test]
fn entering_a_web_page_closes_menus_and_a_dialog_gives_the_keyboard_back() {
    let mut d = Driver::new(App::default(), page_view);
    let entered = InputEvent::PageEntered {
        surface_id: "page".into(),
    };
    d.click("open");
    assert!(d.shows("menu"));
    d.send(entered.clone());
    assert!(!d.shows("menu"));
    assert_eq!(d.focused(), Some("page"));

    d.app.modal = true;
    d.wait(0.05);
    assert_eq!(d.focused(), Some("inside"));
    assert_eq!(d.ui.focused_page(&d.frame), None);
    d.app.log.clear();
    d.key(KeyCode::Escape);
    d.wait(0.5);
    d.wait(0.05);
    assert_eq!(d.focused(), Some("page"));
    assert!(d.app.log.iter().any(ENTER_PAGE));
}

#[test]
fn escape_leaves_one_layer_at_a_time_before_the_window_gets_it() {
    let mut d = Driver::new(App::default(), completion_view);
    d.text("do /pl");
    assert!(d.key(KeyCode::Escape));
    assert!(!d.shows("skills"));
    assert!(!d.key(KeyCode::Escape), "the window may close now");
}

#[test]
fn windows_do_not_share_focus_text_or_layers() {
    let mut a = Driver::new(App::default(), page_view);
    let mut b = Driver::new(App::default(), page_view);
    a.click("open");
    a.key(KeyCode::Down);
    b.wait(0.1);
    assert!(a.shows("menu") && !b.shows("menu"));
    assert_eq!(b.focused(), None);
    assert!(!b.key(KeyCode::Escape));
    assert!(a.shows("menu"));
    a.send(InputEvent::WindowFocus(false));
    assert!(!a.ui.window_active() && b.ui.window_active());
}

fn secret_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let secret = |id, secrecy, value| {
        text_field(
            ui,
            id,
            FieldProps {
                value: Some(value),
                secrecy,
                ..FieldProps::default()
            },
            tokens,
        )
        .with_style(LayoutStyle::default())
    };
    root()
        .child(secret("note", Secrecy::Masked, &app.note))
        .child(secret("text", Secrecy::Private, &app.text))
}

fn secrets() -> App {
    App {
        note: "xoxp-secret".into(),
        text: "KEY=secret".into(),
        ..App::default()
    }
}

#[test]
fn secret_text_stays_out_of_the_accessibility_tree_and_the_clipboard() {
    let mut d = Driver::new(secrets(), secret_view);
    let exposed: Vec<_> = d.frame.interaction.editors.iter().map(|e| &e.display_text).collect();
    let exposed = format!("{:?}{exposed:?}", d.frame.ui_tree);
    assert!(!exposed.contains("secret"), "{exposed}");
    let painted = format!("{:?}", d.frame.paint_list);
    assert!(!painted.contains("xoxp"), "a masked field draws dots");
    assert!(painted.contains("KEY=secret"), "a private field is drawn");

    d.click("note");
    d.cmd('a');
    d.cmd('c');
    d.cmd('x');
    assert_eq!(d.clipboard.text, None);
    assert_eq!(d.ui.editors.text("note"), "xoxp-secret");
}

fn recorder_view(_: &App, _: &Interaction, _: &ResolvedTokens) -> Element {
    root().child(btn("record").capture_keys()).child(btn("next"))
}

#[test]
fn a_recorder_takes_every_key_but_tab() {
    let mut d = Driver::new(App::default(), recorder_view);
    d.key(KeyCode::Tab);
    assert_eq!(d.focused(), Some("record"));
    for key in [KeyCode::Escape, KeyCode::Enter, KeyCode::Char('k')] {
        assert!(d.key(key));
    }
    let captured: Vec<_> = d
        .app
        .log
        .iter()
        .filter_map(|action| match action {
            UiAction::KeyCaptured { id, key, .. } => Some((id.as_str(), *key)),
            _ => None,
        })
        .collect();
    assert_eq!(
        captured,
        [
            ("record", KeyCode::Escape),
            ("record", KeyCode::Enter),
            ("record", KeyCode::Char('k'))
        ]
    );
    assert_eq!(d.fired("record"), 0);
    d.key(KeyCode::Tab);
    assert_eq!(d.focused(), Some("next"));
}

#[test]
fn shift_click_runs_the_shift_action_and_a_plain_click_the_usual_one() {
    let view: View = |_, _, _| root().child(btn("row").on_shift_click(custom("attach")));
    let mut d = Driver::new(App::default(), view);
    d.click("row");
    assert_eq!((d.fired("row"), d.fired("attach")), (1, 0));
    let point = d.bounds("row").center();
    d.send(InputEvent::PointerDown {
        point,
        button: PointerButton::Primary,
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
    });
    d.up(point);
    assert_eq!((d.fired("row"), d.fired("attach")), (1, 1));
}

#[test]
fn cmd_click_runs_element_and_editor_actions() {
    let view: View = |_, ui, tokens| {
        let editor = text_field(
            ui,
            "note-field",
            FieldProps {
                value: Some("“quoted” note"),
                cmd_actions: vec![roger_core::EditorSpanAction {
                    start: 0,
                    end: "“quoted”".len(),
                    action: custom("editor-jump"),
                }],
                ..FieldProps::default()
            },
            tokens,
        )
        .with_style(LayoutStyle::default().h(28.0).w(240.0));
        root()
            .child(btn("quote-chip").on_cmd_click(custom("chip-jump")))
            .child(editor)
    };
    let mut d = Driver::new(App::default(), view);

    d.click("quote-chip");
    assert_eq!((d.fired("quote-chip"), d.fired("chip-jump")), (1, 0));
    let chip_pt = d.bounds("quote-chip").center();
    d.send(InputEvent::PointerDown {
        point: chip_pt,
        button: PointerButton::Primary,
        modifiers: Modifiers {
            cmd: true,
            ..Default::default()
        },
    });
    d.up(chip_pt);
    assert_eq!((d.fired("quote-chip"), d.fired("chip-jump")), (1, 1));

    let ed_bounds = d.bounds("note-field");
    let quote_pt = Point::new(ed_bounds.x + 16.0, ed_bounds.y + ed_bounds.height / 2.0);
    d.send(InputEvent::PointerDown {
        point: quote_pt,
        button: PointerButton::Primary,
        modifiers: Modifiers {
            cmd: true,
            ..Default::default()
        },
    });
    d.up(quote_pt);
    assert_eq!(d.fired("editor-jump"), 1);
}

fn guarded_view(app: &App, _: &Interaction, _: &ResolvedTokens) -> Element {
    let merge = btn("merge").with_action(custom(&format!("merge {}", app.newest)));
    let mut card = Element::column(Role::Region)
        .with_test_id("card")
        .guard_presses(app.newest.clone())
        .with_style(LayoutStyle::column().w_full());
    card = card.child(if app.modal {
        btn("confirm")
    } else {
        merge
    });
    root().child(card)
}

#[test]
fn a_press_right_after_the_card_changed_does_nothing() {
    let card = |name: &str| App {
        newest: name.into(),
        ..App::default()
    };
    let mut d = Driver::new(card("one"), guarded_view);
    d.click("merge");
    assert_eq!(d.fired("merge one"), 1);

    d.app.newest = "two".into();
    d.wait(1.0);
    d.app.newest = "three".into();
    d.wait(0.0);
    d.click("merge");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char(' '));
    assert_eq!(d.fired("merge three"), 0);
    assert!(d.ui.is_settling(d.now));
    assert!(!d.ui.is_settling(d.now + 1.0));

    d.wait(0.6);
    d.click("merge");
    assert_eq!(d.fired("merge three"), 1);
    d.wait(0.6);
    d.key(KeyCode::Enter);
    assert_eq!(d.fired("merge three"), 2);
}

#[test]
fn a_double_click_does_not_press_what_replaced_the_button() {
    let app = App {
        newest: "one".into(),
        ..App::default()
    };
    let mut d = Driver::new(app, guarded_view);
    d.click("merge");
    d.app.modal = true;
    d.wait(0.1);
    d.click("confirm");
    assert_eq!(d.fired("confirm"), 0);
    d.wait(0.6);
    d.click("confirm");
    assert_eq!(d.fired("confirm"), 1);
}

fn spelled_view(app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let field = |id: &str, secrecy| {
        let props = FieldProps {
            value: Some(&app.text),
            spellcheck: true,
            secrecy,
            ..FieldProps::default()
        };
        text_field(ui, id, props, tokens).with_style(LayoutStyle::default())
    };
    root()
        .child(field("text", Secrecy::Open))
        .child(field("token", Secrecy::Masked))
}

#[test]
fn misspelled_words_are_underlined_and_found_under_the_pointer_but_never_in_secrets() {
    let app = App {
        text: "helo there".into(),
        ..App::default()
    };
    let mut d = Driver::new(app, spelled_view);
    let asked: Vec<_> = d.ui.unchecked_spelling(&d.frame);
    assert_eq!(asked, [("text", "helo there")]);
    let underlines = |d: &Driver| {
        let danger = d.tokens.danger;
        let commands = d.frame.paint_list.commands.iter();
        commands
            .filter(|c| matches!(c, PaintCommand::Rect { fill, .. } if *fill == danger))
            .count()
    };
    assert_eq!(underlines(&d), 0);

    d.ui.set_misspelled("text", "helo there", vec![(0, 4)]);
    d.wait(0.0);
    assert!(underlines(&d) > 3);
    assert!(d.ui.unchecked_spelling(&d.frame).is_empty());
    let field = d.bounds("text");
    let found = |x: f32| {
        let at = Point::new(field.x + x, field.y + field.height * 0.5);
        d.ui.misspelling_at(&d.frame, &ApproxTextMeasurer, at)
    };
    assert_eq!(found(5.0), Some(("text".to_string(), 0..4)));
    assert_eq!(found(60.0), None);

    d.app.text = "fix aoe".into();
    d.wait(0.0);
    d.ui.set_misspelled("text", "fix aoe", vec![(4, 7)]);
    d.wait(0.0);
    let trailing = d.bounds("text");
    assert_eq!(
        d.ui.misspelling_at(
            &d.frame,
            &ApproxTextMeasurer,
            Point::new(trailing.x + 36.0, trailing.y + trailing.height * 0.5)
        ),
        Some(("text".to_string(), 4..7))
    );
    assert_eq!(
        d.ui.misspelling_at(
            &d.frame,
            &ApproxTextMeasurer,
            Point::new(trailing.x + 220.0, trailing.y + trailing.height * 0.5)
        ),
        None
    );

    d.ui.command(
        UiCommand::InsertText {
            id: "text".to_string(),
            text: "are".to_string(),
            range: Some((4, 7)),
        },
        &d.frame,
    );
    for action in d.ui.take_actions() {
        if let UiAction::InputChanged { text, .. } = action {
            d.app.text = text;
        }
    }
    assert_eq!(d.app.text, "fix are");
}

fn preview_view(_app: &App, ui: &Interaction, _tokens: &ResolvedTokens) -> Element {
    let mut tree = root()
        .child(btn("outside"))
        .child(btn("composer-chip"))
        .child(btn("task-row-alpha"))
        .child(btn("task-row-beta"));
    if ui.previews("composer-chip") {
        let card = Element::column(Role::Region)
            .with_test_id("composer-chip-preview")
            .with_style(LayoutStyle::column().w(160.0).h(48.0))
            .child(btn("preview-inspect"))
            .with_layer(roger_layout::LayerSpec {
                kind: roger_core::LayerKind::Tooltip,
                anchor: Some(roger_core::Anchor::Node("composer-chip".into())),
                placement: Placement {
                    side: roger_layout::Side::Bottom,
                    align: roger_layout::Align::Start,
                    offset: 4.0,
                },
                dismiss: None,
                takes_focus: false,
                autofocus: None,
                inert: false,
            });
        tree = tree.child(card);
    }
    tree
}

#[test]
fn hover_preview_opens_after_delay_stays_open_inside_card_and_closes_after_grace() {
    let mut d = Driver::new(App::default(), preview_view);
    let chip = d.bounds("composer-chip").center();
    let outside = d.bounds("outside").center();

    d.send(InputEvent::PointerMove(chip));
    assert!(!d.shows("composer-chip-preview"));

    d.wait(0.15);
    assert!(d.shows("composer-chip-preview"));
    assert_eq!(d.ui.active_preview_anchor(), Some("composer-chip"));

    let inspect = d.bounds("preview-inspect").center();
    d.send(InputEvent::PointerMove(inspect));
    d.wait(0.25);
    assert!(d.shows("composer-chip-preview"));
    d.click("preview-inspect");
    assert_eq!(d.fired("preview-inspect"), 1);

    d.send(InputEvent::PointerMove(outside));
    d.wait(0.05);
    assert!(d.shows("composer-chip-preview"));
    d.wait(0.15);
    assert!(!d.shows("composer-chip-preview"));
    assert_eq!(d.ui.active_preview_anchor(), None);

    d.send(InputEvent::PointerMove(chip));
    d.wait(0.15);
    assert!(d.shows("composer-chip-preview"));
    d.key(KeyCode::Escape);
    assert!(!d.shows("composer-chip-preview"));
}

#[test]
fn dock_row_hover_uses_short_leave_grace_and_switches_immediately() {
    let mut d = Driver::new(App::default(), preview_view);
    let alpha = d.bounds("task-row-alpha").center();
    let beta = d.bounds("task-row-beta").center();
    let outside = d.bounds("outside").center();

    d.send(InputEvent::PointerMove(alpha));
    assert_eq!(d.ui.hovered_dock_task(), Some("alpha"));

    d.send(InputEvent::PointerMove(outside));
    d.wait(0.04);
    assert_eq!(d.ui.hovered_dock_task(), Some("alpha"));

    d.wait(0.12);
    assert_eq!(d.ui.hovered_dock_task(), None);

    d.send(InputEvent::PointerMove(alpha));
    assert_eq!(d.ui.hovered_dock_task(), Some("alpha"));
    d.send(InputEvent::PointerMove(beta));
    assert_eq!(d.ui.hovered_dock_task(), Some("beta"));
}

#[test]
fn scroll_into_view_follows_active_tab_without_fighting_manual_scroll() {
    let view = |app: &App, ui: &Interaction, tokens: &ResolvedTokens| {
        let mut strip = crate::scroll_into_view(
            crate::scroll_axis(
                scroll_area(ui, "tabs", tokens),
                roger_core::ScrollAxis::Horizontal,
            ),
            format!("tab-{}", app.rows),
        )
        .with_style(LayoutStyle::row().w(120.0).h(28.0).gap(4.0).clip());
        for i in 0..8 {
            strip = strip.child(
                Element::row(Role::Tab)
                    .with_test_id(format!("tab-{i}"))
                    .with_style(LayoutStyle::row().w(50.0).h(24.0).shrink(0.0)),
            );
        }
        root().child(strip)
    };
    let mut d = Driver::new(App::default(), view);
    assert_eq!(d.ui.scroll.get("tabs").unwrap().offset().x, 0.0);

    d.app.rows = 6;
    d.wait(0.0);
    let offset = d.ui.scroll.get("tabs").unwrap().offset().x;
    let tab6 = d.bounds("tab-6");
    let strip = d.bounds("tabs");
    assert!(offset > 0.0);
    assert!(tab6.x >= strip.x && tab6.right() <= strip.right() + 0.5);

    d.ui.scroll.entry("tabs").scroll_to(Point::new(0.0, 0.0));
    d.wait(0.0);
    assert_eq!(d.ui.scroll.get("tabs").unwrap().offset().x, 0.0);

    d.app.rows = 7;
    d.wait(0.0);
    let tab7 = d.bounds("tab-7");
    assert!(tab7.right() <= strip.right() + 0.5);
}

#[test]
fn clicking_non_focusable_area_blurs_text_and_terminal_while_keeping_draft_and_actions() {
    let view = |app: &App, ui: &Interaction, tokens: &ResolvedTokens| {
        let pill = Element::row(Role::Region)
            .with_test_id("pill")
            .with_style(LayoutStyle::row().w(260.0).p(8.0).gap(6.0))
            .with_action(UiAction::Ui(UiCommand::Focus {
                id: "text".into(),
            }))
            .child(
                btn("attach")
                    .with_action(custom("attach"))
                    .with_style(LayoutStyle::row().w(40.0).h(24.0).shrink(0.0)),
            )
            .child(
                text_field(
                    ui,
                    "text",
                    FieldProps {
                        value: Some(&app.text),
                        ..FieldProps::default()
                    },
                    tokens,
                )
                .with_style(LayoutStyle::default().w(140.0).h(24.0))
                .on_context(UiAction::Ui(UiCommand::OpenPopover {
                    id: "ctx".into(),
                    anchor: AnchorTo::Pointer,
                })),
            )
            .child(
                btn("send")
                    .with_action(custom("send"))
                    .with_style(LayoutStyle::row().w(40.0).h(24.0).shrink(0.0)),
            );
        root()
            .child(
                Element::container(Role::Region)
                    .with_test_id("chrome")
                    .with_style(LayoutStyle::default().w(200.0).h(24.0)),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("canvas")
                    .with_style(LayoutStyle::default().w(200.0).h(24.0))
                    .with_action(custom("canvas-click")),
            )
            .child(
                Element::container(Role::TextBox)
                    .with_test_id("term")
                    .with_focusable(true)
                    .with_style(LayoutStyle::default().w(200.0).h(40.0)),
            )
            .child(pill)
            .children(menu(
                ui,
                "ctx",
                Placement::default(),
                vec![MenuItem::new("fmt", "Bold", custom("fmt"))],
                tokens,
            ))
    };

    let mut d = Driver::new(App::default(), view);

    d.click("text");
    d.text("draft");
    assert_eq!(d.focused(), Some("text"));
    assert_eq!(d.app.text, "draft");

    let pill_pad = Point::new(d.bounds("pill").x + 2.0, d.bounds("pill").center().y);
    d.down(pill_pad, PointerButton::Primary);
    assert_eq!(d.focused(), Some("text"));
    d.up(pill_pad);
    assert_eq!(d.focused(), Some("text"));

    d.click("chrome");
    assert_eq!(d.focused(), None);
    assert_eq!(d.app.text, "draft");

    d.click("text");
    assert_eq!(d.focused(), Some("text"));
    d.click("canvas");
    assert_eq!(d.focused(), None);
    assert_eq!(d.fired("canvas-click"), 1);
    assert_eq!(d.app.text, "draft");

    d.click("text");
    assert_eq!(d.focused(), Some("text"));
    let empty = Point::new(390.0, 290.0);
    d.down(empty, PointerButton::Primary);
    d.up(empty);
    assert_eq!(d.focused(), None);
    assert_eq!(d.app.text, "draft");

    d.click("text");
    let field_center = d.bounds("text").center();
    d.down(field_center, PointerButton::Secondary);
    assert!(d.shows("ctx"));
    d.click("fmt");
    assert_eq!(d.fired("fmt"), 1);
    assert_eq!(d.focused(), Some("text"));

    d.click("attach");
    assert_eq!(d.fired("attach"), 1);
    assert_eq!(d.app.text, "draft");
    d.click("send");
    assert_eq!(d.fired("send"), 1);
    assert_eq!(d.app.text, "draft");

    d.click("term");
    assert_eq!(d.focused(), Some("term"));
    d.click("chrome");
    assert_eq!(d.focused(), None);
}

#[test]
fn menu_row_truncates_long_labels_within_max_width() {
    fn view(_app: &App, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
        let items = vec![MenuItem::new(
            "long-item",
            "crates/roger-views/src/features/cards/very_deeply_nested_implementation_module_with_long_name.rs",
            UiAction::NoOp,
        )
        .badge("Modified")
        .plain_hint("+128 -44")];
        let mut r = root().child(
            Element::row(Role::Button)
                .with_test_id("trigger")
                .with_style(LayoutStyle::row().w(100.0).h(28.0))
                .with_action(UiAction::Ui(UiCommand::OpenPopover {
                    id: "m".into(),
                    anchor: AnchorTo::Node("trigger".into()),
                })),
        );
        if let Some(layer) = menu(ui, "m", Placement::default(), items, tokens) {
            r = r.child(layer);
        }
        r
    }
    let mut d = Driver::new(App::default(), view);
    d.click("trigger");
    let menu_node = d
        .frame
        .ui_tree
        .nodes
        .iter()
        .find(|n| n.role == Role::Menu)
        .expect("menu");
    assert!(
        menu_node.bounds.width <= 361.0,
        "menu {:?} exceeded 360px",
        menu_node.bounds
    );
    let row = d
        .frame
        .ui_tree
        .find_by_test_id("long-item")
        .expect("long-item");
    assert!(
        row.bounds.x >= menu_node.bounds.x - 1.0
            && row.bounds.x + row.bounds.width <= menu_node.bounds.x + menu_node.bounds.width + 1.0,
        "row {:?} overflows menu {:?}",
        row.bounds,
        menu_node.bounds
    );
    let badge = d
        .frame
        .ui_tree
        .find_by_test_id("long-item-badge")
        .expect("badge");
    assert!(
        badge.bounds.x + badge.bounds.width <= row.bounds.x + row.bounds.width + 1.0,
        "badge {:?} overflows row {:?}",
        badge.bounds,
        row.bounds
    );
}
