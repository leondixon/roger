use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, IconKind, PixelSpriteKind, Role, Shadow,
    ShellAction, TextInputTarget, ThemeMode, UiAction,
};
use roger_kit::{composer_spans, focus_ringed, label, paragraph, scroll_area, text_field, FieldProps};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::NO_REPO_PROJECT_ID;

const AUTO: &str = "Auto project";
const NO_REPO: &str = "No repo (Research)";

pub fn build_quick_entry_view(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dark = tokens.theme == ThemeMode::Dark;
    let quick = &ctx.state.features.shell.quick;

    let surface_bg = if dark {
        Color::from_rgba8(0x1c, 0x1d, 0x22, 0xff)
    } else {
        Color::WHITE
    };

    let mut card = Element::column(Role::Region)
        .with_test_id("quick-entry-pill")
        .with_label("Roger quick entry")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .padding(Edges::new(14.0, 14.0, 10.0, 14.0))
                .gap(8.0)
                .clip(),
        )
        .with_background(surface_bg)
        .with_radius(18.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 14.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, if dark { 0.45 } else { 0.12 }),
        });
    card = if quick.picking {
        card.child(repository_list(ctx))
    } else {
        card.child(message(ctx))
    };
    if let Some(error) = &quick.error {
        card = card.child(
            Element::row(Role::Alert)
                .with_test_id("quick-entry-error")
                .with_label(error.clone())
                .with_style(LayoutStyle::row().w_full().px(2.0).shrink(0.0))
                .child(paragraph(error.clone(), 11.0, tokens.danger, 1.3)),
        );
    }
    card = card.child(footer(ctx));

    Element::column(Role::Window)
        .with_test_id("roger-window")
        .with_label("Roger Quick Entry")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .padding(Edges::all(20.0))
                .clip(),
        )
        .child(card)
}

fn message(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let text = &ctx.state.composer_text;
    let style = LayoutStyle::column()
        .w_full()
        .grow(1.0)
        .shrink(1.0)
        .min_h(0.0)
        .px(2.0)
        .clip();
    if ctx.state.features.shell.quick.sending {
        return Element::column(Role::TextBox)
            .with_test_id("launcher-input")
            .with_label("Message Roger")
            .with_disabled(true)
            .with_style(style)
            .child(paragraph(text.clone(), 15.0, tokens.text_secondary, 1.45));
    }
    let field = text_field(
        ctx.ui,
        "launcher-input",
        FieldProps {
            value: Some(text),
            placeholder: "Ask Roger anything…",
            size: 15.0,
            lines: 1..=3,
            on_submit: Some(UiAction::SubmitComposer),
            spans: composer_spans(text, tokens),
            catch_all: true,
            spellcheck: true,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label("Message Roger")
    .with_action(UiAction::FocusInput(TextInputTarget::Launcher))
    .with_style(LayoutStyle::default().w_full().grow(1.0).min_h(0.0));
    Element::column(Role::Region).with_style(style).child(field)
}

fn footer(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dark = tokens.theme == ThemeMode::Dark;
    let quick = &ctx.state.features.shell.quick;
    let can_send = !quick.sending && !ctx.state.composer_text.trim().is_empty();
    let hint = if quick.sending {
        "Sending…"
    } else {
        "↵ send · ⇧↵ newline · Esc close"
    };
    let hovered = ctx.is_hovered("launcher-send") && can_send;
    let (bg, fg) = if dark {
        (
            if hovered {
                Color::from_rgba8(0xc9, 0x8a, 0x42, 0xff)
            } else {
                Color::from_rgba8(0xd9, 0x9b, 0x52, 0xff)
            },
            Color::from_rgba8(0x14, 0x12, 0x10, 0xff),
        )
    } else {
        (
            if hovered {
                Color::from_rgba8(0x84, 0x51, 0x0f, 0xff)
            } else {
                Color::from_rgba8(0x9c, 0x61, 0x18, 0xff)
            },
            Color::WHITE,
        )
    };
    let mut send = Element::row(Role::Button)
        .with_test_id("launcher-send")
        .with_label(if quick.sending {
            "Sending…"
        } else {
            "Send message"
        })
        .with_action(UiAction::SubmitComposer)
        .with_focusable(can_send)
        .with_disabled(!can_send)
        .with_cursor(if can_send {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        })
        .with_background(bg)
        .with_radius(999.0)
        .with_style(
            LayoutStyle::row()
                .w(28.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::ArrowUp, fg, 14.0));
    if !can_send {
        send = send.with_effects(0.4, 0.0, 0.0);
    }
    let send = focus_ringed(send, ctx.is_focused("launcher-send"), tokens);
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0),
        )
        .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 18.0))
        .child(repository_chip(ctx))
        .child(
            label(hint, 11.0, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        )
        .child(send)
}

fn chosen_name(ctx: &RenderCtx<'_>) -> String {
    match ctx.state.selected_project.as_deref() {
        None => AUTO.to_string(),
        Some(NO_REPO_PROJECT_ID) => NO_REPO.to_string(),
        Some(chosen) => {
            let mut projects = ctx.state.projects.iter();
            projects
                .find(|p| p.id == chosen || p.name.eq_ignore_ascii_case(chosen))
                .map_or(AUTO.to_string(), |project| project.name.clone())
        }
    }
}

fn repository_chip(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let quick = &ctx.state.features.shell.quick;
    let name = chosen_name(ctx);
    let id = "quick-entry-repo";
    let fill = if ctx.is_hovered(id) || quick.picking {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let edge = if ctx.is_focused(id) {
        tokens.focus_ring
    } else {
        tokens.border_subtle
    };
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(format!("Repository: {name}"))
        .with_action(ShellAction::QuickPicker.into())
        .with_focusable(true)
        .with_disabled(quick.sending)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .max_w(170.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(fill)
        .with_border(Border::new(1.0, edge))
        .with_radius(999.0)
        .child(Element::icon(IconKind::Folder, tokens.text_secondary, 11.0))
        .child(label(name, 11.0, FontWeight::Medium, tokens.text_secondary))
}

// why: the window is too small for a menu over the message, so the list takes its place.
fn repository_list(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let chosen = chosen_name(ctx);
    let option = |id: String, name: &str, project: Option<String>| {
        let on = chosen == name;
        let fill = if ctx.is_hovered(&id) || ctx.is_focused(&id) {
            tokens.bg_surface_hover
        } else if on {
            tokens.bg_selected
        } else {
            Color::TRANSPARENT
        };
        Element::row(Role::MenuItem)
            .with_test_id(id)
            .with_label(name)
            .with_checked(Some(on))
            .with_action(ShellAction::QuickRepository(project).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(8.0)
                    .py(3.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(fill)
            .with_radius(tokens.radius_sm)
            .child(label(name, 12.0, FontWeight::Regular, tokens.text_primary))
    };
    let mut list = scroll_area(ctx.ui, "quick-entry-repos", tokens)
        .with_role(Role::Menu)
        .with_label("Target project hint")
        .arrow_navigation(false)
        .on_escape(ShellAction::QuickPicker.into())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(option("quick-entry-repo-auto".into(), AUTO, None))
        .child(option(
            "quick-entry-repo-none".into(),
            NO_REPO,
            Some(NO_REPO_PROJECT_ID.to_string()),
        ));
    for project in &ctx.state.projects {
        list = list.child(option(
            format!("quick-entry-repo-{}", project.id),
            &project.name,
            Some(project.id.clone()),
        ));
    }
    list
}
