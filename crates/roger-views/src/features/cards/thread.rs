use super::model_flag;
use super::shell::{
    body, checkout_progress_section, footer, head, heading, markdown, prose, CardButton,
};
use crate::features::status_chips::relations_strip;
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Color, DockAction, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    Selectable, TextAlign, TextStyle, UiAction,
};
use roger_kit::{divider, hstack, label, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchTask, OrchTaskStatus, StatusRefTone, TaskCommand};
use roger_state::features::dock::can_resume;
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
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

pub(super) fn thread_details(ctx: &RenderCtx<'_>, task: &OrchTask) -> Vec<Element> {
    let tokens = ctx.tokens;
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
                .with_style(
                    LayoutStyle::row()
                        .gap(4.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .max_w_full()
                        .shrink(1.0),
                )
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
                ),
        );
    } else if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
        details.push(label(project, 11.0, FontWeight::Regular, tokens.text_muted).ellipsis());
    }
    if let Some(flag) = model_flag(ctx, task) {
        details.push(flag);
    }
    details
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

    let details = thread_details(ctx, task);

    let mut content = body(ctx, &format!("thread-body-{id}")).child(
        heading(ctx, &strip_status_refs(&task.title)).with_selectable(Selectable {
            key: format!("thread-title:{id}"),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        }),
    );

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
    );
    actions.style.padding = Edges::new(12.0, 22.0, 14.0, 22.0);

    base.with_test_id("thread-card")
        .child(head(ctx, status.label, ink, details, (index, total)))
        .children(relations_strip(ctx, task, false))
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
        .child(actions)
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
