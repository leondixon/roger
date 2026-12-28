use crate::features::widgets::{banner, loading, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CornerRadii, CursorKind, Edges, FontKind, FontWeight, IconKind, KeyCode, Modifiers,
    PaintCommand, Rect, Role, TerminalAction, TextAlign, TextStyle,
};
use roger_kit::{ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, ElementKind, Justify, LayoutStyle};
use roger_protocol::RunCommand;
use roger_state::features::terminal::terminal_screen_id;
use roger_state::logic::threads::task_run_helpers::{RunStatus, RunTone};
use std::sync::Arc;

const TEXT_Y_OFFSET: f32 = 2.5;

fn refine_terminal_screen(screen: &mut Element, view_w: f32, view_h: f32) {
    let inner_bg = screen.background.take();
    if let ElementKind::Drawing { commands } = &mut screen.kind {
        let cmds = Arc::make_mut(commands);
        for cmd in cmds.iter_mut() {
            if let PaintCommand::RichText { bounds, text, .. } = cmd {
                bounds.y += TEXT_Y_OFFSET;
                if text.spans.iter().any(|span| span.text.contains('\u{279c}')) {
                    let rich = Arc::make_mut(text);
                    for span in &mut rich.spans {
                        if span.text.contains('\u{279c}') {
                            span.text = span.text.replace('\u{279c}', "\u{2192}");
                        }
                    }
                }
            }
        }
        if let Some(fill) = inner_bg {
            let pad = screen.style.padding;
            let w = (view_w - pad.left - pad.right).max(0.0);
            let h = (view_h - pad.top - pad.bottom).max(0.0);
            if w > 0.0 && h > 0.0 {
                cmds.insert(
                    0,
                    PaintCommand::Rect {
                        bounds: Rect::new(0.0, 0.0, w, h),
                        radii: CornerRadii::zero(),
                        fill,
                        border: None,
                        shadow: None,
                    },
                );
            }
        }
    }
}

pub fn view(ctx: &RenderCtx<'_>, terminal_id: &str) -> Element {
    let state = ctx.state;
    let mut column = Element::column(Role::Region)
        .with_test_id(format!("terminal:{terminal_id}"))
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .with_background(ctx.tokens.bg_sidebar);

    let Some(session) = state.features.terminal.sessions.get(terminal_id) else {
        return column.child(loading(ctx, "terminal-loading", "Loading terminal…"));
    };

    if !state.connection.is_live() && !state.connection.is_demo() {
        column = column.child(banner(
            ctx,
            "terminal-offline",
            Tone::Warning,
            "Not connected to Roger",
            "Typing and new output resume when the connection is back.",
            Vec::new(),
        ));
    }
    if !session.loaded {
        let command = RunCommand::TerminalBuffer {
            id: terminal_id.to_string(),
        };
        if let Some(error) = state.load_error(command) {
            column = column.child(banner(
                ctx,
                "terminal-error",
                Tone::Danger,
                "Couldn’t load the terminal",
                error,
                vec![small_button(
                    ctx,
                    "terminal-retry",
                    "Try again",
                    ButtonVariant::Secondary,
                    None,
                    TerminalAction::Reload(terminal_id.to_string()).into(),
                )],
            ));
        }
    }

    let screen_id = terminal_screen_id(terminal_id);
    let focused = ctx.is_focused(&screen_id);
    let mut screen = match &session.screen {
        Some(screen) => {
            let mut el = (**screen).clone();
            let view = session.view_size();
            refine_terminal_screen(&mut el, view.width, view.height);
            el
        }
        // why: the window sizes the terminal from this element before there is a screen to show.
        None => Element::container(Role::TextBox).with_label("Interactive terminal"),
    };
    screen.role = Role::TextBox;
    screen.style = screen.style.grow(1.0).min_h(0.0).w_full();
    screen.style.height = Dim::Auto;
    let column = column.child(
        screen
            .with_test_id(screen_id)
            .with_focusable(true)
            .with_focused(focused),
    );
    if ctx.is_compact() {
        column.child(key_bar(ctx, terminal_id))
    } else {
        column
    }
}

fn key_bar(ctx: &RenderCtx<'_>, terminal_id: &str) -> Element {
    let tokens = ctx.tokens;
    let keys: [(&str, &str, KeyCode, Modifiers); 7] = [
        ("esc", "Esc", KeyCode::Escape, Modifiers::default()),
        ("tab", "Tab", KeyCode::Tab, Modifiers::default()),
        (
            "ctrl-c",
            "⌃C",
            KeyCode::Char('c'),
            Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        ),
        ("left", "←", KeyCode::Left, Modifiers::default()),
        ("up", "↑", KeyCode::Up, Modifiers::default()),
        ("down", "↓", KeyCode::Down, Modifiers::default()),
        ("right", "→", KeyCode::Right, Modifiers::default()),
    ];
    let mut bar = Element::row(Role::Region)
        .with_test_id(format!("terminal-key-bar:{terminal_id}"))
        .with_label("Terminal keys")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(48.0)
                .px(6.0)
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle));
    for (slug, text, key, modifiers) in keys {
        bar = bar.child(
            Element::row(Role::Button)
                .with_test_id(format!("terminal-key-{slug}"))
                .with_label(text)
                .with_action(
                    TerminalAction::Key {
                        id: terminal_id.to_string(),
                        key,
                        modifiers,
                    }
                    .into(),
                )
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .w(0.0)
                        .h(44.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .with_radius(8.0)
                .with_background(tokens.bg_surface_hover)
                .child(roger_kit::label(
                    text,
                    14.0,
                    FontWeight::Medium,
                    tokens.text_primary,
                )),
        );
    }
    bar
}

pub fn folder_pill(ctx: &RenderCtx<'_>, test_id: &str, short: &str, full: &str) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Badge)
        .with_test_id(test_id)
        .with_label(short)
        .with_value(full)
        .with_tooltip(full)
        .with_style(
            LayoutStyle::row()
                .max_w(240.0)
                .shrink(0.0)
                .padding(Edges::xy(8.0, 2.0))
                .gap(5.0)
                .align(Align::Center)
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::Folder, tokens.text_muted, 11.0))
        .child(
            Element::text(
                short,
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_2xs,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        )
}

pub fn status_pill(ctx: &RenderCtx<'_>, test_id: &str, status: &RunStatus) -> Element {
    let tokens = ctx.tokens;
    let tone = match status.tone {
        RunTone::Running => Tone::Accent,
        RunTone::Success => Tone::Success,
        RunTone::Error => Tone::Danger,
        RunTone::Idle => Tone::Muted,
    };
    let (background, _, foreground) = tone.colors(tokens);
    let mut pill = Element::row(Role::Badge)
        .with_test_id(test_id)
        .with_label(status.label.to_string())
        .with_style(
            LayoutStyle::row()
                .shrink(0.0)
                .padding(Edges::xy(8.0, 2.0))
                .gap(5.0)
                .align(Align::Center),
        )
        .with_background(background)
        .with_radius(999.0);
    if status.tone == RunTone::Running {
        pill = pill.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.success)
                .with_radius(3.0),
        );
    } else if status.tone == RunTone::Success {
        pill = pill.child(Element::icon(IconKind::Check, foreground, 11.0));
    }
    pill.child(Element::text(
        status.label.to_string(),
        TextStyle {
            font: FontKind::Mono,
            size: tokens.size_xs,
            weight: FontWeight::Medium,
            line_height: 1.45,
            color: foreground,
            align: TextAlign::Left,
            wrap: false,
        },
    ))
}
