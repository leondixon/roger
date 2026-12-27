use super::deck::deck_card_inner_width;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DockAction, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    ResolvedTokens, Role, TextAlign, TextMeasurer, TextStyle, ThemeMode, UiAction,
};
use roger_kit::{button, hstack, label, status_dot, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::OrchTask;
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::integrations::provider_limits::with_standing_in_note;
use roger_state::logic::integrations::request_origin::request_origin_label;
use roger_state::logic::plan::card_deck::should_show_card_header_title;
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};
use roger_text::FontEngine;
use std::sync::OnceLock;

static HEAD_FONTS: OnceLock<FontEngine> = OnceLock::new();

pub(crate) fn measure_head_text(
    text: &str,
    font: FontKind,
    size: f32,
    weight: FontWeight,
) -> f32 {
    HEAD_FONTS
        .get_or_init(FontEngine::new)
        .measure(
            text,
            &TextStyle {
                font,
                size,
                weight,
                line_height: 1.35,
                color: Color::WHITE,
                align: TextAlign::Left,
                wrap: false,
            },
            None,
        )
        .width
}

pub(crate) fn meta_sep(tokens: &ResolvedTokens) -> Element {
    Element::text(
        "·",
        TextStyle {
            font: FontKind::Sans,
            size: 11.0,
            weight: FontWeight::Regular,
            line_height: 1.3,
            color: tokens.border_medium,
            align: TextAlign::Left,
            wrap: false,
        },
    )
    .with_style(LayoutStyle::default().margin(Edges::xy(-1.5, 0.0)).shrink(0.0))
}

pub(crate) struct HeadItem {
    pub element: Element,
    pub width: f32,
    pub sep: bool,
}

impl HeadItem {
    pub(crate) fn new(element: Element, width: f32) -> Self {
        Self {
            element,
            width,
            sep: true,
        }
    }

    pub(crate) fn without_sep(element: Element, width: f32) -> Self {
        Self {
            element,
            width,
            sep: false,
        }
    }
}

pub(crate) fn wrap_head_items(
    items: Vec<HeadItem>,
    max_width: f32,
    tokens: &ResolvedTokens,
) -> Element {
    let limit = max_width.max(160.0);
    let dot_sep_w =
        (measure_head_text("·", FontKind::Sans, 11.0, FontWeight::Regular) - 3.0).max(1.0) + 14.0;
    let mut rows: Vec<Vec<Element>> = Vec::new();
    let mut current: Vec<Element> = Vec::new();
    let mut used = 0.0_f32;

    for item in items {
        let sep_w = if item.sep && !current.is_empty() {
            dot_sep_w
        } else if !current.is_empty() {
            7.0
        } else {
            0.0
        };
        if !current.is_empty() && used + sep_w + item.width > limit {
            rows.push(std::mem::take(&mut current));
            used = 0.0;
        }
        if !current.is_empty() {
            if item.sep {
                current.push(meta_sep(tokens));
                used += dot_sep_w;
            } else {
                used += 7.0;
            }
        }
        used += item.width;
        current.push(item.element);
    }
    if !current.is_empty() {
        rows.push(current);
    }

    let make_row = |children: Vec<Element>| {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_h(15.95)
                    .gap(7.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .clip(),
            )
            .children(children)
    };

    if rows.len() <= 1 {
        let mut row = make_row(rows.into_iter().next().unwrap_or_default());
        row.style = row.style.grow(1.0).shrink(1.0);
        return row;
    }

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(7.0)
                .clip(),
        )
        .children(rows.into_iter().map(make_row))
}

fn meta(ctx: &RenderCtx<'_>, text: impl Into<String>) -> Element {
    label(text, 11.0, FontWeight::Regular, ctx.tokens.text_muted)
}

fn internal_id(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<String> {
    let prefixes = ctx
        .state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    internal_ticket_id(task, &prefixes)
}

pub(crate) fn model_flag(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    const ID: &str = "card-model-flag";
    let tokens = ctx.tokens;
    let models = ctx.state.features.settings.models.as_ref();
    let label_text = format_task_model_label(&task.model, models);
    let name = if label_text.is_empty() {
        task.model.clone()
    } else {
        label_text
    };
    if name.is_empty() {
        return None;
    }
    let flagged = ctx.state.is_model_flagged(&task.id);
    let title = if flagged {
        format!("{name} — Model flagged (click to submit another note)")
    } else {
        format!("{name} — Click to flag wrong model")
    };
    let focused = ctx.is_focused(ID);
    let lit = ctx.is_hovered(ID) || focused;
    let fg = if flagged {
        tokens.warning
    } else if lit {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let flag = if flagged || lit {
        tokens.warning
    } else {
        tokens.text_muted.with_alpha(0.45)
    };
    let border = if focused {
        tokens.focus_ring
    } else if lit {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };
    Some(
        Element::row(Role::Button)
            .with_test_id(ID)
            .with_label(format!("Flag wrong model ({name})"))
            .with_tooltip(with_standing_in_note(
                &title,
                task.preferred_model.as_deref(),
                models,
            ))
            .with_action(DockAction::FlagModel(task.id.clone()).into())
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(6.0, 1.0))
                    .margin(Edges::xy(-4.0, -1.0))
                    .gap(4.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if lit {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_border(Border::new(1.0, border))
            .with_radius(5.0)
            .child(Element::text(
                name,
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: fg,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(Element::icon(IconKind::Flag, flag, 10.0)),
    )
}

pub(super) fn request_head(
    ctx: &RenderCtx<'_>,
    kind: &str,
    task: Option<&OrchTask>,
    chat_id: Option<&str>,
    heading: &str,
    (index, total): (usize, usize),
) -> Element {
    let tokens = ctx.tokens;
    let (tone, kind_color) = if kind == "Approval" {
        (Tone::Warning, tokens.warning)
    } else {
        (Tone::Danger, tokens.danger)
    };
    let kind_font = FontKind::Sans.tracked(11.0 * 0.02);
    let mut items = vec![HeadItem::without_sep(
        hstack(6.0)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
            .child(status_dot(tone, 6.0, tokens))
            .child(label(kind, 11.0, FontWeight::SemiBold, kind_color).with_letter_spacing_em(0.02)),
        12.0 + measure_head_text(kind, kind_font, 11.0, FontWeight::SemiBold),
    )];

    match task {
        None => {
            let launcher = ctx.state.chat.as_ref().map(|chat| chat.id.as_str());
            let origin = request_origin_label(chat_id, launcher);
            let width = measure_head_text(origin, FontKind::Sans, 11.0, FontWeight::Regular);
            items.push(HeadItem::new(
                meta(ctx, origin).with_style(LayoutStyle::default().shrink(0.0)),
                width,
            ));
        }
        Some(task) => {
            if should_show_card_header_title(Some(&task.title), Some(heading)) {
                let mut title = crate::features::status_chips::issue_linked_text(
                    ctx,
                    task.title.as_str(),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                    false,
                )
                .ellipsis();
                title.style.max_width = Dim::Px(262.0);
                title.style.flex_shrink = 0.0;
                let width =
                    measure_head_text(&task.title, FontKind::Sans, 11.0, FontWeight::Medium)
                        .min(262.0);
                items.push(HeadItem::new(
                    title.with_tooltip(task.title.clone()),
                    width,
                ));
            }
            if let Some(key) = assigned_issue_key(task) {
                let width = measure_head_text(key, FontKind::Sans, 11.0, FontWeight::SemiBold);
                items.push(HeadItem::new(
                    crate::features::status_chips::issue_linked_text(
                        ctx,
                        key,
                        TextStyle {
                            font: FontKind::Sans,
                            size: 11.0,
                            weight: FontWeight::SemiBold,
                            line_height: 1.3,
                            color: tokens.text_primary,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                        false,
                    )
                    .with_tooltip(format!("This thread is assigned {key}"))
                    .with_style(LayoutStyle::default().shrink(0.0)),
                    width,
                ));
            } else if let Some(id) = internal_id(ctx, task) {
                let width = measure_head_text(&id, FontKind::Mono, 11.0, FontWeight::Medium);
                items.push(HeadItem::new(
                    Element::text(
                        id,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.0,
                            weight: FontWeight::Medium,
                            line_height: 1.3,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .with_tooltip("Internal ticket")
                    .with_style(LayoutStyle::default().shrink(0.0)),
                    width,
                ));
            }
            if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
                let width = measure_head_text(&project, FontKind::Sans, 11.0, FontWeight::Regular);
                items.push(HeadItem::new(
                    meta(ctx, project).with_style(LayoutStyle::default().shrink(0.0)),
                    width,
                ));
            }
            if let Some(branch) = task.branch.as_deref().filter(|branch| !branch.is_empty()) {
                let width =
                    15.0 + measure_head_text(branch, FontKind::Mono, 11.0, FontWeight::Regular);
                let name = hstack(4.0)
                    .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
                    .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                    .child(Element::text(
                        branch,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.0,
                            weight: FontWeight::Regular,
                            line_height: 1.3,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    ));
                items.push(HeadItem::new(name, width));
            }
            let model =
                format_task_model_label(&task.model, ctx.state.features.settings.models.as_ref());
            let model_text = if model.is_empty() {
                task.model.clone()
            } else {
                model
            };
            if !model_text.is_empty() {
                let width =
                    measure_head_text(&model_text, FontKind::Sans.normal(), 11.0, FontWeight::Regular);
                items.push(HeadItem::new(
                    meta(ctx, model_text)
                        .with_tooltip(task.model.clone())
                        .with_style(LayoutStyle::default().shrink(0.0)),
                    width,
                ));
            }
        }
    }

    let pos_text = format!("{} / {total}", index + 1);
    let right_w =
        measure_head_text(&pos_text, FontKind::Mono, 11.0, FontWeight::Regular) + 12.0;
    let left = wrap_head_items(
        items,
        deck_card_inner_width(ctx, false, false) - right_w,
        tokens,
    );

    Element::row(roger_core::Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(left)
        .child(
            Element::text(
                pos_text,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Right,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestButtonTone {
    Primary,
    Secondary,
    QuietDanger,
    Danger,
    Ghost,
}

pub(super) fn danger_soft(tokens: &ResolvedTokens) -> Color {
    match tokens.theme {
        ThemeMode::Dark => Color::rgba(229.0 / 255.0, 72.0 / 255.0, 77.0 / 255.0, 0.14),
        ThemeMode::Light => Color::rgba(196.0 / 255.0, 38.0 / 255.0, 43.0 / 255.0, 0.09),
    }
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub(super) fn request_action_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    tone: RequestButtonTone,
    icon: Option<(IconKind, f32)>,
    kbd: Option<&str>,
    pill_badge: Option<&str>,
    action: UiAction,
    disabled: bool,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(test_id);
    let focused = !disabled && ctx.is_focused(test_id);
    let (bg, fg) = match tone {
        RequestButtonTone::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            tokens.text_on_accent,
        ),
        RequestButtonTone::Secondary => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ),
        RequestButtonTone::QuietDanger => (
            if hovered {
                danger_soft(tokens)
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.danger
            } else {
                tokens.text_secondary
            },
        ),
        RequestButtonTone::Danger => (
            if hovered {
                tokens.danger_fill_hover
            } else {
                tokens.danger_fill
            },
            Color::WHITE,
        ),
        RequestButtonTone::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ),
    };
    let text = text.into();
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .padding(Edges::xy(12.0, 0.0))
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(tokens.radius_md)
        .with_action(action)
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        });
    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    if let Some((icon_kind, size)) = icon {
        el = el.child(Element::icon(icon_kind, fg, size));
    }
    if !text.is_empty() {
        el = el.child(Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size: 12.5,
                weight: FontWeight::Medium,
                line_height: 16.0 / 12.5,
                color: fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if let Some(badge_text) = pill_badge {
        el = el.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .h(16.0)
                        .px(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface_hover)
                .with_radius(999.0)
                .child(Element::text(
                    badge_text,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 10.0,
                        weight: FontWeight::Medium,
                        line_height: 1.6,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    }
    if let Some(key) = kbd {
        el = el.child(Element::text(
            key,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Medium,
                line_height: 16.0 / 11.0,
                color: fg.with_alpha(0.7),
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if disabled {
        el.with_effects(0.5, 0.0, 0.0)
    } else {
        el
    }
}

pub(super) fn request_mono_pill(tokens: &ResolvedTokens, text: impl Into<String>) -> Element {
    Element::row(Role::Badge)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 1.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_hover)
        .with_radius(999.0)
        .child(Element::text(
            text,
            TextStyle {
                font: FontKind::Mono,
                size: 10.5,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_secondary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
}

pub(super) fn artifacts_footer(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let count = roger_state::logic::threads::artifacts::group_artifact_versions(
        ctx.state
            .artifacts
            .iter()
            .filter(|artifact| artifact.task_id == task.id),
    )
    .len();
    (count > 0).then(|| {
        Element::row(roger_core::Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(22.0, 10.0))
                    .shrink(0.0),
            )
            .child(
                button(
                    "request-artifacts",
                    format!("Artifacts ({count})"),
                    ButtonVariant::Ghost,
                    Some(IconKind::Layers),
                    UiAction::OpenInspector {
                        task_id: task.id.clone(),
                        tab: InspectorTab::Artifacts,
                    },
                    ctx.is_hovered("request-artifacts"),
                    ctx.is_focused("request-artifacts"),
                    ctx.tokens,
                )
                .with_tooltip("Inspect every artifact produced by this thread"),
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{AccentName, ThemeMode};

    #[test]
    fn slack_approval_head_stays_single_line_at_1440_and_wraps_at_1100() {
        let tokens = crate::resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let widths = [
            12.0 + measure_head_text("Approval", FontKind::Sans, 11.0, FontWeight::SemiBold),
            measure_head_text(
                "Post release readiness update for receipt VAT fix",
                FontKind::Sans,
                11.0,
                FontWeight::Medium,
            )
            .min(262.0),
            measure_head_text("RETD-70", FontKind::Mono, 11.0, FontWeight::Medium),
            measure_head_text("returns-desk", FontKind::Sans, 11.0, FontWeight::Regular),
            15.0 + measure_head_text("roger/r3-70", FontKind::Mono, 11.0, FontWeight::Regular),
            measure_head_text(
                "Claude Opus 5.6 (High)",
                FontKind::Sans,
                11.0,
                FontWeight::Regular,
            ),
        ];
        let make = || {
            widths
                .iter()
                .enumerate()
                .map(|(i, &w)| {
                    let el = Element::container(Role::Region);
                    if i == 0 {
                        HeadItem::without_sep(el, w)
                    } else {
                        HeadItem::new(el, w)
                    }
                })
                .collect()
        };
        let pos = measure_head_text("2 / 7", FontKind::Mono, 11.0, FontWeight::Regular) + 12.0;
        let wide = wrap_head_items(make(), 774.0 - pos, &tokens);
        assert_eq!(wide.style.direction, roger_layout::Direction::Row);
        let narrow = wrap_head_items(make(), 520.0 - pos, &tokens);
        assert_eq!(narrow.style.direction, roger_layout::Direction::Column);
    }
}
