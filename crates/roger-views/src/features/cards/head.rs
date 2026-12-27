use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DockAction, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::{button, hstack, label, spacer, status_dot, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::OrchTask;
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::integrations::provider_limits::with_standing_in_note;
use roger_state::logic::integrations::request_origin::request_origin_label;
use roger_state::logic::plan::card_deck::should_show_card_header_title;
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};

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
                    .px(4.0)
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
            .with_radius(4.0)
            .child(label(name, 11.0, FontWeight::Regular, fg))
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
    let mut line1 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .clip(),
        )
        .child(
            hstack(6.0)
                .child(status_dot(tone, 6.0, tokens))
                .child(label(kind, 11.0, FontWeight::SemiBold, kind_color)),
        );
    let mut line2_parts: Vec<Element> = Vec::new();
    match task {
        None => {
            let launcher = ctx.state.chat.as_ref().map(|chat| chat.id.as_str());
            line1 = line1.child(meta(ctx, request_origin_label(chat_id, launcher)));
        }
        Some(task) => {
            if should_show_card_header_title(Some(&task.title), Some(heading)) {
                let title = label(
                    task.title.as_str(),
                    11.0,
                    FontWeight::Medium,
                    tokens.text_strong,
                );
                line1 = line1.child(title.ellipsis());
            }
            if let Some(key) = assigned_issue_key(task) {
                line1 = line1.child(label(key, 11.0, FontWeight::SemiBold, tokens.text_primary));
            } else if let Some(id) = internal_id(ctx, task) {
                line1 = line1.child(Element::text(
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
                ));
            }
            if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
                line1 = line1.child(meta(ctx, project));
            }
            if let Some(branch) = task.branch.as_deref().filter(|branch| !branch.is_empty()) {
                let mut name = hstack(4.0)
                    .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                    .child(
                        Element::text(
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
                        )
                        .ellipsis(),
                    );
                name.style = name.style.min_w(0.0).shrink(1.0);
                line2_parts.push(name);
            }
            let model =
                format_task_model_label(&task.model, ctx.state.features.settings.models.as_ref());
            if !model.is_empty() {
                line2_parts.push(meta(ctx, model).ellipsis());
            }
        }
    }

    let mut left = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(4.0)
                .clip(),
        )
        .child(line1);
    if !line2_parts.is_empty() {
        left = left.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(10.0)
                        .align(Align::Center)
                        .clip(),
                )
                .children(line2_parts),
        );
    }

    Element::row(roger_core::Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(left)
        .child(spacer())
        .child(
            Element::text(
                format!("{} / {total}", index + 1),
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

pub(super) fn artifacts_footer(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let count = ctx
        .state
        .artifacts
        .iter()
        .filter(|artifact| artifact.task_id == task.id)
        .count();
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
