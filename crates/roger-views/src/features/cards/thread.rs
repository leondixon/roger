use super::card_header::{card_header, CardHeader};
use super::controls::{
    merge_notice, open_work_button, retry_push_button, thread_controls, Notice,
};
use super::live::{parent_line, status_line};
use super::shell::{
    body, checkout_progress_section, footer, markdown, prose, CardButton};
use super::progress::progress;
use super::steps::steps;
use crate::features::composer::{composer, Composer, Stop};
use crate::features::inspector::followup::queued_tray;
use crate::features::status_chips::relations_strip;
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Color, DockAction, Edges, FontWeight, IconKind, Role, Selectable, UiAction,
};
use roger_kit::{divider, ButtonVariant, Tone};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::{OrchTask, OrchTaskStatus, StatusRefTone, TaskCommand};
use roger_state::features::composer::composer_field;
use roger_state::features::dock::can_resume;
use roger_state::logic::threads::thread_blocking::is_thread_blocked;
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::DeckCard;

pub(super) fn status_ink(ctx: &RenderCtx<'_>, tone: StatusRefTone) -> Color {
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

    let mut content = body(ctx, &format!("thread-body-{id}"));

    content = content
        .children(status_line(ctx, task))
        .children(parent_line(ctx, task))
        .children(progress(ctx, task));

    if let Some(note) = ctx.state.kept_worktree_note(task) {
        content = content.child(
            prose(note, 12.5, FontWeight::Regular, tokens.text_muted)
                .with_test_id("thread-worktree-kept")
                .with_selectable(Selectable {
                    key: format!("thread-worktree-kept:{id}"),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                }),
        );
    }

    let push_error = task
        .merge_push_error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty() && task.acknowledged_at.as_deref().unwrap_or("").is_empty());
    if let Some(push_error) = push_error {
        let retry = (merge_notice(task) == Some(Notice::PushFailed))
            .then(|| retry_push_button(ctx, task));
        content = content.child(banner(
            ctx,
            "thread-card-push-error",
            Tone::Warning,
            "Merged, not pushed",
            push_error,
            retry.into_iter().collect(),
        ));
    }
    content = content.children(thread_controls(ctx, task, |notice| {
        push_error.is_none() || notice != Notice::PushFailed
    }));
    if task.status == OrchTaskStatus::Queued {
        content = content.children(checkout_progress_section(ctx, task));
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
    content = content.child(steps(ctx, task)).child(follow_up(ctx, task));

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

    let mut actions = footer(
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
            open_work_button(ctx, task),
        ],
        right_actions,
    );
    actions.style.padding = Edges::new(12.0, 22.0, 14.0, 22.0);

    base.with_test_id("thread-card")
        .child(card_header(
            ctx,
            CardHeader::new(ctx, card, status.label, ink, (index, total)),
        ))
        .children(relations_strip(ctx, task, false))
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
        .child(actions)
}

pub(super) fn follow_up_dock(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let mut dock = follow_up(ctx, task);
    dock.style = dock.style.padding(Edges::new(10.0, 22.0, 10.0, 22.0));
    dock
}

fn follow_up(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let id = task.id.as_str();
    let field = composer_field(id);
    let running = task.status == OrchTaskStatus::Running;
    let input = composer(
        ctx,
        &Composer {
            field: &field,
            draft: id,
            value: ctx.state.field_text(&field),
            placeholder: "Follow up…",
            lines: 1..=6,
            submit: DockAction::SendFromCard(id.to_string()).into(),
            send_label: if running {
                "Queue follow-up"
            } else {
                "Send follow-up"
            },
            stop: running.then(|| Stop {
                label: "Stop thread",
                action: UiAction::StopActiveThread(id.to_string()),
            }),
            catch_all: false,
        },
    )
    .with_label(format!("Follow up on {}", task.title));
    Element::column(Role::Region)
        .with_test_id("card-follow-up")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .children((!task.queued_messages.is_empty()).then(|| queued_tray(ctx, task)))
        .child(input)
}

#[cfg(test)]
mod tests {
    use crate::render_view_with;
    use roger_core::{AccentName, CanvasMode, Size, ThemeMode, UiAction, ViewMode};
    use roger_kit::Interaction;
    use roger_protocol::{
        CheckoutFailure, CheckoutState, OrchEvent, OrchTask, OrchTaskStatus, Project, ServerEvent,
        WorkspaceRepo,
    };
    use roger_state::{AppState, ConnectionStatus};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn queued_and_failed_cards_render_checkout_progress_and_recovery_actions() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.projects = vec![Project {
            id: "ws-1".to_string(),
            name: "Platform".to_string(),
            repos: vec![
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r1".to_string(),
                    github_repo: Some("acme/web".to_string()),
                    is_main: true,
                    ..Default::default()
                },
                WorkspaceRepo {
                    project_id: "ws-1".to_string(),
                    repo_id: "r2".to_string(),
                    github_repo: Some("acme/api".to_string()),
                    is_main: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];

        let mut task = OrchTask {
            id: "task-1".to_string(),
            title: "Add pagination".to_string(),
            status: OrchTaskStatus::Queued,
            project_id: Some("ws-1".to_string()),
            node_id: None,
            ..Default::default()
        };
        state.tasks.push(task.clone());
        state.thread_card_task_id = Some(task.id.clone());

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r1".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Ready {
                    path: "/tmp/web".to_string(),
                    reused: true,
                },
            },
        ));
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Cloning {
                    phase: "Receiving objects".to_string(),
                    percent: Some(64),
                },
            },
        ));

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);
        let ui = Interaction::default();

        let cloning_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(cloning_frame
            .ui_tree
            .find_by_test_id("thread-checkout-progress")
            .is_some());
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-status-r1")
                .expect("r1 status")
                .label,
            "Ready"
        );
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-progress-r1")
                .expect("r1 progress")
                .label,
            "100%"
        );
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-status-r2")
                .expect("r2 status")
                .label,
            "Receiving objects, 64%"
        );
        assert_eq!(
            cloning_frame
                .ui_tree
                .find_by_test_id("checkout-progress-r2")
                .expect("r2 progress")
                .label,
            "64%"
        );

        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Failed {
                    reason: CheckoutFailure::NoAccess,
                    message: "Repository access denied".to_string(),
                },
            },
        ));
        let no_access_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert_eq!(
            no_access_frame
                .ui_tree
                .find_by_test_id("checkout-error-message")
                .expect("error message")
                .label,
            "Repository access denied"
        );
        assert_eq!(
            no_access_frame
                .ui_tree
                .find_by_test_id("checkout-sign-in-gh")
                .expect("sign in button")
                .label,
            "Sign in on this Mac"
        );
        assert_eq!(
            no_access_frame
                .ui_tree
                .find_by_test_id("checkout-retry")
                .expect("retry button")
                .label,
            "Try again"
        );

        task.status = OrchTaskStatus::Failed;
        task.error = Some("Checkout failed".to_string());
        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated {
            task,
        }));
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::RepoCheckoutUpdated {
                repo_id: "r2".to_string(),
                node_id: "local".to_string(),
                state: CheckoutState::Failed {
                    reason: CheckoutFailure::FolderBlocked,
                    message: "Target folder is not empty".to_string(),
                },
            },
        ));
        let blocked_frame = render_view_with(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        assert!(blocked_frame
            .ui_tree
            .find_by_test_id("checkout-sign-in-gh")
            .is_none());
        assert_eq!(
            blocked_frame
                .ui_tree
                .find_by_test_id("checkout-retry")
                .expect("clone again button")
                .label,
            "Clone again"
        );
    }
}
