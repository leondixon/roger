use crate::features::composer::{attach_button, field, menus, send, surface_id, tray, Composer};
use crate::main_view::RenderCtx;
use roger_core::{Border, CardsAction, Edges, Role, UiAction, UiCommand};
use roger_kit::divider;
use roger_layout::{Align, Element, LayoutStyle};
use roger_state::features::cards::decision_draft_key;
use roger_state::fields::note_field;

pub(crate) fn box_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = tray(ctx, props.draft);
    let row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::End).gap(7.0))
        .child(attach_button(ctx, props))
        .child(field(ctx, props))
        .child(send(ctx, props));
    let mut box_el = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(9.0, 6.0))
                .shrink(0.0),
        )
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files()
        .with_background(tokens.bg_composer)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(8.0);
    if let Some(chips) = chips {
        box_el = box_el.child(chips);
    }
    box_el.child(row).children(menus(ctx, props))
}

pub(crate) fn flat_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = tray(ctx, props.draft);
    let row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::End).gap(7.0))
        .child(attach_button(ctx, props))
        .child(field(ctx, props))
        .child(send(ctx, props));
    let top_rule = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
        .with_background(if focused {
            tokens.accent_border
        } else {
            tokens.border_subtle
        });
    let mut flat = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files()
        .child(top_rule);
    let mut inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::new(10.0, 0.0, 2.0, 0.0))
                .shrink(0.0),
        );
    if let Some(chips) = chips {
        inner = inner.child(chips);
    }
    flat.child(inner.child(row)).children(menus(ctx, props))
}

pub(crate) fn note_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>, show_send: bool) -> Element {
    let surface = surface_id(props);
    let chips = tray(ctx, props.draft);
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::End).gap(7.0))
        .child(field(ctx, props))
        .child(attach_button(ctx, props));
    if show_send {
        row = row.child(send(ctx, props));
    }
    let mut note = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(0.0, 3.0))
                .shrink(0.0),
        )
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files();
    if let Some(chips) = chips {
        note = note.child(chips);
    }
    note.child(row).children(menus(ctx, props))
}

pub(super) fn docked(ctx: &RenderCtx<'_>, test_id: String, props: &Composer<'_>) -> Element {
    Element::column(Role::Region)
        .with_test_id(test_id)
        .with_style(LayoutStyle::column().w_full().px(22.0).py(6.0).shrink(0.0))
        .child(note_composer(ctx, props, true))
}

pub(crate) fn note_dock(
    ctx: &RenderCtx<'_>,
    name: &str,
    decision_id: &str,
    placeholder: &str,
) -> Element {
    let field = note_field(decision_id);
    let draft = decision_draft_key(decision_id);
    let props = Composer {
        field: &field,
        draft: &draft,
        value: ctx.state.decision_note(decision_id),
        placeholder,
        lines: 1..=5,
        submit: CardsAction::SubmitNote.into(),
        send_label: "Send note",
        stop: None,
        catch_all: false,
    };
    docked(ctx, format!("{name}-dock"), &props)
}

pub(crate) fn step_note(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    placeholder: &str,
) -> Element {
    let field = note_field(decision_id);
    let draft = decision_draft_key(decision_id);
    let props = Composer {
        field: &field,
        draft: &draft,
        value: ctx.state.decision_note(decision_id),
        placeholder,
        lines: 1..=5,
        submit: CardsAction::SubmitNote.into(),
        send_label: "Send note",
        stop: None,
        catch_all: false,
    };
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(note_composer(ctx, &props, false))
        .child(divider(ctx.tokens))
}
