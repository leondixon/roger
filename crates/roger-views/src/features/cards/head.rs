use crate::main_view::RenderCtx;
use roger_core::{
    Edges, FontKind, FontWeight, IconKind, InspectorTab, TextAlign, TextStyle, UiAction,
};
use roger_kit::{button, hstack, label, spacer, status_dot, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::OrchTask;
use roger_state::logic::integrations::models::format_task_model_label;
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

/// The top line of a permission or approval card: what is asking and on whose behalf.
pub(super) fn request_head(
    ctx: &RenderCtx<'_>,
    kind: &str,
    task: Option<&OrchTask>,
    chat_id: Option<&str>,
    heading: &str,
    (index, total): (usize, usize),
) -> Element {
    let tokens = ctx.tokens;
    let mut parts: Vec<Element> = Vec::new();
    match task {
        None => {
            let launcher = ctx.state.chat.as_ref().map(|chat| chat.id.as_str());
            parts.push(meta(ctx, request_origin_label(chat_id, launcher)));
        }
        Some(task) => {
            if should_show_card_header_title(Some(&task.title), Some(heading)) {
                parts.push(label(
                    task.title.as_str(),
                    11.0,
                    FontWeight::Medium,
                    tokens.text_strong,
                ));
            }
            if let Some(key) = assigned_issue_key(task) {
                parts.push(label(key, 11.0, FontWeight::SemiBold, tokens.accent_text));
            } else if let Some(id) = internal_id(ctx, task) {
                parts.push(meta(ctx, id));
            }
            if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
                parts.push(meta(ctx, project));
            }
            if let Some(branch) = task.branch.as_deref().filter(|branch| !branch.is_empty()) {
                parts.push(
                    hstack(4.0)
                        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                        .child(meta(ctx, branch)),
                );
            }
            let model =
                format_task_model_label(&task.model, ctx.state.features.settings.models.as_ref());
            if !model.is_empty() {
                parts.push(meta(ctx, model));
            }
        }
    }

    let mut left = hstack(8.0)
        .with_style(
            LayoutStyle::row()
                .gap(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        )
        .child(
            hstack(5.0)
                .child(status_dot(Tone::Danger, 6.0, tokens))
                .child(label(kind, 11.0, FontWeight::SemiBold, tokens.danger)),
        );
    for part in parts {
        left = left.child(meta(ctx, "·")).child(part);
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

/// The footer that opens what the asking thread has produced.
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
