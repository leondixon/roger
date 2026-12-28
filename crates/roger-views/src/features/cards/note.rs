use crate::features::composer::{
    attach_button, field, menus, note_attach_button, prefix, send, subtle_note_attach_button,
    subtle_note_send, surface_id, unpadded_tray, Composer,
};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, CursorKind, Edges, RichText, Role, Selectable, Shadow,
    SubmitKey, TextSpan, ThemeMode, UiAction, UiCommand,
};
use roger_layout::{AbsoluteInset, Align, Direction, Element, ElementKind, LayoutStyle};
use roger_state::features::cards::{decision_draft_key, decision_question_draft_key};
use roger_state::fields::{note_field, step_note_field};
use std::collections::HashSet;
use std::sync::Arc;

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

pub(super) fn make_card_text_selectable(root: &mut Element, prefix: &str) {
    let mut path = vec![prefix.to_string()];
    let mut used = HashSet::new();
    select_card_text(root, false, BlockBreak::Paragraph, &mut path, &mut used);
}

fn is_non_selectable_control(el: &Element) -> bool {
    el.action.is_some()
        || el.focusable
        || matches!(
            el.role,
            Role::Button
                | Role::Tab
                | Role::Switch
                | Role::MenuItem
                | Role::TextBox
                | Role::CheckBox
                | Role::TabList
                | Role::Menu
                | Role::Tooltip
        )
        || matches!(el.test_id.as_deref(), Some("card-head" | "request-head"))
}

fn is_decorative_glyph(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.is_empty() || matches!(trimmed, "·" | "•")
}

fn unique_key(candidate: String, used: &mut HashSet<String>) -> String {
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let mut n = 1;
    loop {
        let next = format!("{candidate}#{n}");
        if used.insert(next.clone()) {
            return next;
        }
        n += 1;
    }
}

fn select_card_text(
    el: &mut Element,
    in_region: bool,
    brk: BlockBreak,
    path: &mut Vec<String>,
    used: &mut HashSet<String>,
) -> bool {
    if el.interact.as_ref().is_some_and(|i| i.layer.is_some()) {
        return false;
    }
    let in_region = in_region || el.interact.as_ref().is_some_and(|i| i.text_region.is_some());
    if !in_region {
        let mut any = false;
        for (i, child) in el.children.iter_mut().enumerate() {
            let segment = child
                .test_id
                .clone()
                .unwrap_or_else(|| i.to_string());
            path.push(segment);
            any |= select_card_text(child, false, brk, path, used);
            path.pop();
        }
        return any;
    }
    if is_non_selectable_control(el) {
        return false;
    }
    match &mut el.kind {
        ElementKind::RichText {
            select: Some(select),
            ..
        } => {
            used.insert(select.key.clone());
            return true;
        }
        ElementKind::RichText { text, select } => {
            if is_decorative_glyph(&text.plain_text()) {
                return false;
            }
            let key = unique_key(path.join("/"), used);
            *select = Some(Arc::new(Selectable {
                key,
                brk,
                ..Selectable::default()
            }));
            el.cursor = CursorKind::Text;
            return true;
        }
        ElementKind::Text { text, style } => {
            if is_decorative_glyph(text) {
                return false;
            }
            let key = unique_key(path.join("/"), used);
            let rich = RichText::new(style, vec![TextSpan::new(text.as_str(), style)]);
            el.kind = ElementKind::RichText {
                text: Arc::new(rich),
                select: Some(Arc::new(Selectable {
                    key,
                    brk,
                    ..Selectable::default()
                })),
            };
            el.cursor = CursorKind::Text;
            return true;
        }
        _ => {}
    }

    let is_row = el.style.direction == Direction::Row;
    let is_list = el.role == Role::List;
    let mut seen_text = false;
    for (i, child) in el.children.iter_mut().enumerate() {
        let child_brk = if !seen_text {
            brk
        } else if is_row || is_list {
            BlockBreak::Line
        } else {
            BlockBreak::Paragraph
        };
        let segment = child
            .test_id
            .clone()
            .unwrap_or_else(|| i.to_string());
        path.push(segment);
        seen_text |= select_card_text(child, true, child_brk, path, used);
        path.pop();
    }
    seen_text
}

pub(crate) const FLOATING_NOTE_CLEARANCE: f32 = 72.0;
pub(crate) const FLOATING_PILLS_CLEARANCE: f32 = 38.0;
pub(crate) const FLOATING_PAGER_CLEARANCE: f32 = 42.0;

pub(crate) fn floating_note_layer_with_pills(
    test_id: impl Into<String>,
    body: Element,
    above: impl IntoIterator<Item = Element>,
    composer: Element,
) -> Element {
    let mut overlay = Element::column(Role::Region)
        .with_test_id(test_id.into())
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::new(None, Some(16.0), Some(12.0), Some(16.0)))
                .gap(8.0)
                .shrink(0.0),
        );
    for element in above {
        overlay = overlay.child(element);
    }
    overlay = overlay.child(composer);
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

fn floating_note_composer(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = unpadded_tray(ctx, props.draft);
    let row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::End).gap(7.0))
        .child(compact_field(ctx, props, None))
        .child(note_attach_button(ctx, props))
        .child(send(ctx, props));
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

pub(crate) fn flat_note_dock_layer(
    test_id: impl Into<String>,
    body: Element,
    pills: Option<Element>,
    composer: Element,
) -> Element {
    let mut dock = Element::column(Role::Region)
        .with_test_id(test_id.into())
        .with_style(LayoutStyle::column().w_full().shrink(0.0));
    if let Some(pills) = pills {
        dock = dock.child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(6.0, 16.0, 6.0, 16.0))
                        .shrink(0.0),
                )
                .child(pills),
        );
    }
    dock = dock.child(composer);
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
        .child(dock)
}

fn flat_decision_note_composer(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    show_send: bool,
) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let pref = prefix(props);
    let attach_id = format!("{pref}-attach");
    let send_id = format!("{pref}-send");
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let hovered = ctx.is_hovered(&surface)
        || ctx.is_hovered(props.field)
        || ctx.is_hovered(&attach_id)
        || ctx.is_hovered(&send_id);
    let active = focused || hovered || props.has_content(ctx);
    let chips = unpadded_tray(ctx, props.draft);
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::End).gap(6.0))
        .child(compact_field(ctx, props, None))
        .child(subtle_note_attach_button(ctx, props, active));
    if show_send {
        row = row.child(subtle_note_send(ctx, props, active));
    }
    let top_rule = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
        .with_background(if focused {
            tokens.accent_border
        } else if hovered {
            tokens.border_medium
        } else {
            tokens.border_subtle
        });
    let mut inner = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w_full()
            .gap(6.0)
            .padding(Edges::new(8.0, 18.0, 8.0, 22.0))
            .shrink(0.0),
    );
    if let Some(chips) = chips {
        inner = inner.child(chips);
    }
    let mut container = Element::column(Role::Region)
        .with_test_id(surface)
        .with_normal_tracking()
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files()
        .child(top_rule)
        .child(inner.child(row))
        .children(menus(ctx, props));
    let bg = if focused {
        tokens.accent_color.with_alpha(0.06)
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    if bg.a > 0.0 {
        container = container.with_background(bg);
    }
    container
}

pub(crate) fn flat_decision_note_dock(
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
    flat_decision_note_composer(ctx, &props, true)
}

pub(crate) fn flat_step_note(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    question_id: &str,
    placeholder: &str,
    show_send: bool,
    submit: UiAction,
) -> Element {
    let field = step_note_field(decision_id, question_id);
    let draft = decision_question_draft_key(decision_id, question_id);
    let props = Composer {
        field: &field,
        draft: &draft,
        value: ctx.state.step_note_value(decision_id, question_id),
        placeholder,
        lines: 1..=5,
        submit,
        send_label: "Send note",
        stop: None,
        catch_all: false,
    };
    flat_decision_note_composer(ctx, &props, show_send)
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
    floating_note_composer(ctx, &props)
}
