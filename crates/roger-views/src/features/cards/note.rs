use crate::features::composer::{
    attach_button, field, menus, note_attach_button, send, surface_id, unpadded_tray, Composer,
};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, Edges, RichText, Role, Selectable, Shadow, SubmitKey,
    TextSpan, ThemeMode, UiAction, UiCommand,
};
use roger_layout::{AbsoluteInset, Align, Element, ElementKind, LayoutStyle};
use roger_state::features::cards::{decision_draft_key, decision_question_draft_key};
use roger_state::fields::{note_field, step_note_field};

pub(crate) fn box_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = unpadded_tray(ctx, props.draft);
    let row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::End).gap(7.0))
        .child(attach_button(ctx, props))
        .child(compact_field(ctx, props, None))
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
    let chips = unpadded_tray(ctx, props.draft);
    let row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::End).gap(7.0))
        .child(attach_button(ctx, props))
        .child(compact_field(ctx, props, None))
        .child(send(ctx, props));
    let top_rule = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
        .with_background(if focused {
            tokens.accent_border
        } else {
            tokens.border_subtle
        });
    let flat = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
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

fn compact_field(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    submit_key: Option<SubmitKey>,
) -> Element {
    let mut wrapped = field(ctx, props);
    wrapped.style.padding = Edges::xy(0.0, 6.0);
    wrapped.style.min_height = roger_layout::Dim::Auto;
    for child in &mut wrapped.children {
        if let ElementKind::Editor(spec) = &mut child.kind {
            spec.style.size = 12.0;
            spec.style.line_height = 1.42;
            if let Some(key) = submit_key {
                spec.submit_key = key;
            }
        }
    }
    wrapped
}

pub(crate) fn note_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>, show_send: bool) -> Element {
    note_composer_with_submit(ctx, props, show_send, None)
}

pub(crate) fn note_composer_with_submit(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    show_send: bool,
    submit_key: Option<SubmitKey>,
) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = unpadded_tray(ctx, props.draft);
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::End).gap(7.0))
        .child(compact_field(ctx, props, submit_key))
        .child(note_attach_button(ctx, props));
    if show_send {
        row = row.child(send(ctx, props));
    }
    let bottom_rule = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
        .with_background(if focused {
            tokens.accent_border
        } else {
            tokens.border_subtle
        });
    let mut inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(0.0, 3.0))
                .shrink(0.0),
        );
    if let Some(chips) = chips {
        inner = inner.child(chips);
    }
    Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files()
        .child(inner.child(row))
        .child(bottom_rule)
        .children(menus(ctx, props))
}

pub(super) fn make_selectable(el: Element, key: String) -> Element {
    let selectable = Selectable {
        key,
        brk: BlockBreak::Paragraph,
        ..Selectable::default()
    };
    match el.kind {
        ElementKind::RichText { .. } => el.with_selectable(selectable),
        ElementKind::Text { text, style } => {
            let span = TextSpan::new(text, &style);
            let mut rich =
                Element::rich_text(RichText::new(&style, vec![span])).with_selectable(selectable);
            rich.style = el.style;
            rich.role = el.role;
            rich.label = el.label;
            rich.tracking = el.tracking;
            rich
        }
        _ => el,
    }
}

pub(crate) const FLOATING_NOTE_CLEARANCE: f32 = 72.0;

pub(crate) fn floating_note_layer(
    test_id: impl Into<String>,
    body: Element,
    composer: Element,
) -> Element {
    let overlay = Element::column(Role::Region)
        .with_test_id(test_id.into())
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::new(None, Some(16.0), Some(12.0), Some(16.0)))
                .shrink(0.0),
        )
        .child(composer);
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(body)
        .child(overlay)
}

fn floating_note_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>, show_send: bool) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = unpadded_tray(ctx, props.draft);
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::End).gap(7.0))
        .child(compact_field(ctx, props, None))
        .child(note_attach_button(ctx, props));
    if show_send {
        row = row.child(send(ctx, props));
    }
    let shadow = Shadow {
        offset_x: 0.0,
        offset_y: 4.0,
        blur: 16.0,
        spread: 0.0,
        color: Color::rgba(
            0.0,
            0.0,
            0.0,
            if tokens.theme == ThemeMode::Dark {
                0.42
            } else {
                0.16
            },
        ),
    };
    let mut box_el = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::new(4.0, 6.0, 4.0, 12.0))
                .shrink(0.0),
        )
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files()
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(10.0)
        .with_shadow(shadow);
    if let Some(chips) = chips {
        box_el = box_el.child(chips);
    }
    box_el.child(row).children(menus(ctx, props))
}

pub(crate) fn floating_note_dock(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    placeholder: &str,
    send_label: &str,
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
        send_label,
        stop: None,
        catch_all: false,
    };
    floating_note_composer(ctx, &props, true)
}

pub(crate) fn floating_step_note(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    question_id: &str,
    placeholder: &str,
) -> Element {
    let field = step_note_field(decision_id, question_id);
    let draft = decision_question_draft_key(decision_id, question_id);
    let props = Composer {
        field: &field,
        draft: &draft,
        value: ctx.state.step_note_value(decision_id, question_id),
        placeholder,
        lines: 1..=5,
        submit: CardsAction::SubmitNote.into(),
        send_label: "Send note",
        stop: None,
        catch_all: false,
    };
    floating_note_composer(ctx, &props, false)
}

pub(super) fn docked(ctx: &RenderCtx<'_>, test_id: String, props: &Composer<'_>) -> Element {
    Element::column(Role::Region)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(8.0, 22.0, 12.0, 22.0))
                .shrink(0.0),
        )
        .child(note_composer(ctx, props, true))
}
