use crate::features::widgets::{icon_button, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, DefineAction, Ease, FontWeight, IconKind, LayerKind, Point, Role, Shadow,
};
use roger_kit::{divider, label, paragraph, scroll_area, ButtonVariant, Selected};
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement, Side};
use roger_state::features::define::DefineStatus;

const MAX_DEFINE_TERM_CHARS: usize = 300;
const CONTEXT_WINDOW_CHARS: usize = 800;
const POPOVER_WIDTH: f32 = 340.0;
const BODY_MAX_HEIGHT: f32 = 240.0;

pub fn define_button(ctx: &RenderCtx<'_>, selected: &Selected) -> Option<Element> {
    let term = selected.text.trim();
    if term.is_empty() || term.chars().count() > MAX_DEFINE_TERM_CHARS {
        return None;
    }
    let context = ctx
        .ui
        .selection_context(CONTEXT_WINDOW_CHARS, CONTEXT_WINDOW_CHARS)
        .unwrap_or_default();
    Some(
        small_button(
            ctx,
            "selection-define",
            "Define",
            ButtonVariant::Ghost,
            Some(IconKind::Sparkle),
            DefineAction::Open {
                term: term.to_string(),
                context_before: context.before,
                context_after: context.after,
                region: selected.region.clone(),
                bounds: selected.bounds,
            }
            .into(),
        )
        .with_tooltip("Define in context (⌘⇧D)"),
    )
}

pub fn popover(ctx: &RenderCtx<'_>) -> Option<Element> {
    let active = ctx.state.features.define.active.as_ref()?;
    let tokens = ctx.tokens;
    let shown = ctx.ui.motion.value("popover:define", 0.0);

    let heading = match &active.status {
        DefineStatus::Ready(resp) if !resp.term.trim().is_empty() => resp.term.trim(),
        _ => active.term.trim(),
    };
    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                .child(
                    label(heading, tokens.size_sm, FontWeight::SemiBold, tokens.text_strong)
                        .ellipsis()
                        .with_test_id("define-term"),
                ),
        )
        .child(icon_button(
            ctx,
            "define-close",
            "Close definition",
            IconKind::X,
            DefineAction::Close.into(),
        ));

    let mut body_inner = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    match &active.status {
        DefineStatus::Loading => {
            body_inner = body_inner.child(
                paragraph(
                    "Defining in context…",
                    tokens.size_sm,
                    tokens.text_muted,
                    1.45,
                )
                .with_test_id("define-loading"),
            );
        }
        DefineStatus::Ready(resp) => {
            body_inner = body_inner.child(
                paragraph(&resp.summary, tokens.size_sm, tokens.text_primary, 1.45)
                    .with_test_id("define-summary"),
            );
            if let Some(in_context) = resp
                .in_context
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                body_inner = body_inner.child(
                    paragraph(in_context, tokens.size_sm, tokens.text_secondary, 1.45)
                        .with_test_id("define-in-context"),
                );
            }
            if let Some(note) = resp
                .note
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                body_inner = body_inner.child(
                    paragraph(note, tokens.size_xs, tokens.text_muted, 1.4)
                        .with_test_id("define-note"),
                );
            }
        }
        DefineStatus::Failed(err) => {
            body_inner = body_inner
                .child(
                    paragraph(err, tokens.size_sm, tokens.danger, 1.45)
                        .with_test_id("define-error"),
                )
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full().shrink(0.0))
                        .child(small_button(
                            ctx,
                            "define-retry",
                            "Retry",
                            ButtonVariant::Secondary,
                            Some(IconKind::Refresh),
                            DefineAction::Retry.into(),
                        )),
                );
        }
    }

    let body = scroll_area(ctx.ui, "define-body-scroll", tokens)
        .with_label("Definition")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .max_h(BODY_MAX_HEIGHT)
                .min_h(0.0)
                .clip(),
        )
        .child(body_inner);

    let mut card = Element::column(Role::Dialog)
        .with_test_id("define-popover")
        .with_label(format!("Define {heading}"))
        .with_style(
            LayoutStyle::column()
                .w(POPOVER_WIDTH)
                .p(12.0)
                .gap(8.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: tokens.shadow_modal,
        })
        .child(header)
        .child(body);

    if let DefineStatus::Ready(resp) = &active.status {
        let model_text = match (resp.model.trim(), resp.cached) {
            ("", true) => "cached".to_string(),
            ("", false) => String::new(),
            (model, true) => format!("{model} · cached"),
            (model, false) => model.to_string(),
        };
        let (escalate_label, escalate_icon) = if active.can_side_chat {
            ("Ask in side chat", IconKind::MessageSquare)
        } else {
            ("Quote", IconKind::Quote)
        };
        let footer = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                    .child(
                        label(model_text, tokens.size_xs, FontWeight::Regular, tokens.text_muted)
                            .ellipsis()
                            .with_test_id("define-model"),
                    ),
            )
            .child(small_button(
                ctx,
                "define-copy",
                "Copy",
                ButtonVariant::Ghost,
                Some(IconKind::Copy),
                DefineAction::Copy.into(),
            ))
            .child(small_button(
                ctx,
                "define-escalate",
                escalate_label,
                ButtonVariant::Secondary,
                Some(escalate_icon),
                DefineAction::Escalate.into(),
            ));
        card = card.child(divider(tokens)).child(footer);
    }

    Some(
        card.with_layer(LayerSpec {
            kind: LayerKind::Popover,
            anchor: Some(Anchor::Point(Point::new(
                active.bounds.x + active.bounds.width / 2.0,
                active.bounds.bottom(),
            ))),
            placement: Placement {
                side: Side::Bottom,
                align: Align::Center,
                offset: 8.0,
            },
            dismiss: Some(DefineAction::Close.into()),
            takes_focus: false,
            autofocus: None,
            inert: false,
        })
        .with_motion("popover:define", 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (1.0 - shown) * 3.0),
    )
}
