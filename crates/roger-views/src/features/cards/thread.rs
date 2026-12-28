use super::model_flag;
use super::shell::{body, footer, head, heading, markdown, prose, CardButton};
use crate::features::status_chips::relations_strip;
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Color, DockAction, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    Selectable, TextAlign, TextStyle, UiAction,
};
use roger_kit::{divider, hstack, label, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchTaskStatus, StatusRefTone, TaskCommand};
use roger_state::features::dock::can_resume;
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::logic::threads::thread_blocking::is_thread_blocked;
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::DeckCard;

fn status_ink(ctx: &RenderCtx<'_>, tone: StatusRefTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        StatusRefTone::Live | StatusRefTone::Done => tokens.success,
        StatusRefTone::Warn => tokens.warning,
        StatusRefTone::Fail => tokens.danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => tokens.text_muted,
    }
}

pub fn build_thread_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let Some(task) = ctx.state.task_by_id(&card.task_id) else {
        return base;
    };
    let id = task.id.as_str();
    let status = describe_thread_status(task);
    let ink = status_ink(ctx, status.tone);

    let mut details: Vec<Element> = Vec::new();
    if let Some(key) = assigned_issue_key(task) {
        details.push(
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
            .with_tooltip(format!("This thread is assigned {key}")),
        );
    } else if let Some(ticket_id) = internal_ticket_id(task, &ctx.state.ticket_prefixes()) {
        details.push(
            Element::text(
                ticket_id,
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
            .with_tooltip("Internal ticket"),
        );
    }
    if let Some(branch) = task.branch.as_deref().filter(|b| !b.is_empty()) {
        details.push(
            hstack(4.0)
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
                )),
        );
    } else if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
        details.push(label(project, 11.0, FontWeight::Regular, tokens.text_muted));
    }
    if let Some(flag) = model_flag(ctx, task) {
        details.push(flag);
    }

    let mut content = body(ctx, &format!("thread-body-{id}")).child(
        heading(ctx, &strip_status_refs(&task.title)).with_selectable(Selectable {
            key: format!("thread-title:{id}"),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        }),
    );

    if let Some(push_err) = task
        .merge_push_error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty() && task.acknowledged_at.as_deref().unwrap_or("").is_empty())
    {
        content = content.child(banner(
            ctx,
            "thread-card-push-error",
            Tone::Warning,
            "Merged, not pushed",
            push_err,
            Vec::new(),
        ));
    } else if task.status.is_live() {
        let activity = ctx
            .state
            .live_activity
            .get(id)
            .map(String::as_str)
            .or(task.current_activity.as_deref())
            .map(str::trim)
            .filter(|a| !a.is_empty());
        if let Some(activity) = activity {
            content = content.child(
                prose(activity, 12.5, FontWeight::Regular, tokens.text_secondary).with_selectable(
                    Selectable {
                        key: format!("thread-live:{id}"),
                        brk: BlockBreak::Paragraph,
                        ..Selectable::default()
                    },
                ),
            );
        }
    } else if task.status == OrchTaskStatus::Queued {
        if let Some(reason) = task
            .queue_reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
        {
            content = content.child(
                prose(reason, 12.5, FontWeight::Regular, tokens.text_muted).with_selectable(
                    Selectable {
                        key: format!("thread-queue:{id}"),
                        brk: BlockBreak::Paragraph,
                        ..Selectable::default()
                    },
                ),
            );
        }
    }

    let summary = task.latest_summary.trim();
    if !summary.is_empty() {
        content = content.child(markdown(
            ctx,
            &format!("thread-summary:{id}"),
            summary,
            Some(id),
        ));
    } else if !task.goal.trim().is_empty() {
        content = content.child(markdown(
            ctx,
            &format!("thread-goal:{id}"),
            task.goal.trim(),
            Some(id),
        ));
    }

    let mut right_actions = Vec::new();
    if can_resume(task, false) {
        let resuming = ctx.state.is_loading(TaskCommand::Resume {
            task_id: id.to_string(),
            prompt: None,
        });
        right_actions.push(
            CardButton::new(
                "thread-resume",
                if resuming { "Resuming…" } else { "Resume" },
                DockAction::Resume(id.to_string()),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Play)
            .kbd("⌘1")
            .enabled(!resuming)
            .build(ctx),
        );
    } else if task.status == OrchTaskStatus::Queued && !is_thread_blocked(task) {
        let starting = ctx.state.is_loading(TaskCommand::StartNow {
            task_id: id.to_string(),
        });
        right_actions.push(
            CardButton::new(
                "thread-start-now",
                if starting { "Starting…" } else { "Start now" },
                DockAction::StartNow(id.to_string()),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Play)
            .kbd("⌘1")
            .enabled(!starting)
            .build(ctx),
        );
    }

    let actions = footer(
        vec![
            CardButton::new(
                "thread-dismiss",
                "Dismiss",
                UiAction::DismissDeckCard(card.id.clone()),
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::X)
            .kbd("⌘2")
            .build(ctx),
            CardButton::new(
                "thread-open-activity",
                "Open activity",
                UiAction::OpenInspector {
                    task_id: id.to_string(),
                    tab: InspectorTab::Activity,
                },
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::Activity)
            .build(ctx),
        ],
        right_actions,
    )
    .with_style(
        LayoutStyle::row()
            .w_full()
            .padding(Edges::new(12.0, 22.0, 14.0, 22.0))
            .align(Align::Center)
            .gap(8.0)
            .shrink(0.0),
    );

    base.with_test_id("thread-card")
        .child(head(ctx, status.label, ink, details, (index, total)))
        .children(relations_strip(ctx, task, false))
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
        .child(actions)
}
