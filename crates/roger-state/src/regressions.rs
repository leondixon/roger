//! why: guards what the user relies on when an answer, a permission or a rule leaves the app.

use super::*;
use crate::approvals::{ApprovalRule, ApprovalScope};
use crate::client::ApiError;
use crate::prefs::UiPrefs;
use roger_core::{CardsAction, CompactTab, PermissionTier, SettingsSection, ShellAction};
use roger_protocol::*;

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![
        Project {
            id: "p1".into(),
            name: "Shop".into(),
            ..Default::default()
        },
        Project {
            id: "p2".into(),
            name: "Depot".into(),
            ..Default::default()
        },
    ];
    state.chat = Some(Chat {
        id: "chat_roger".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    });
    state.load_prefs(UiPrefs::default(), true);
    state.tick(1_798_246_200_000);
    state.take_effects();
    state
}

fn request(id: &str, chat_id: &str, title: &str) -> PermissionRequestEvent {
    let option = |id: &str, kind: &str| PermissionOption {
        option_id: id.into(),
        name: id.replace('_', " "),
        kind: kind.into(),
    };
    PermissionRequestEvent {
        id: id.into(),
        chat_id: chat_id.into(),
        kind: "execute".into(),
        title: title.into(),
        options: vec![
            option("run_once", "allow_once"),
            option("run_session", "allow_always"),
            option("run_always", "allow_always"),
            option("refuse", "reject_once"),
        ],
        ..Default::default()
    }
}

fn arrive(state: &mut AppState, request: PermissionRequestEvent) {
    state.apply_server_event(ServerEvent::PermissionRequested(request));
}

fn answer(state: &mut AppState, id: &str, tier: PermissionTier) -> Option<BackendEffect> {
    state.apply_action(
        CardsAction::AnswerPermission {
            permission_id: id.into(),
            tier,
            option_id: None,
        }
        .into(),
    )
}

fn answers(effects: impl IntoIterator<Item = BackendEffect>) -> Vec<(String, Option<String>)> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Chat(ChatCommand::RespondPermission { id, body }) => {
                    Some((id, body.option_id))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn npm_rule(project_id: &str) -> ApprovalRule {
    ApprovalRule {
        id: format!("rule-{project_id}"),
        project_id: project_id.into(),
        project_name: "Shop".into(),
        tool_key: "execute:run npm test".into(),
        label: "Run npm test".into(),
        scope: ApprovalScope::Always,
        created_at: "2026-12-01T00:00:00.000Z".into(),
    }
}

fn with_rule(rule: ApprovalRule) -> AppState {
    let mut state = live();
    let prefs = UiPrefs {
        approvals: vec![rule],
        ..Default::default()
    };
    state.load_prefs(prefs, true);
    state
}

#[test]
fn each_choice_about_a_thread_answers_the_request_and_never_accepts_the_thread() {
    for (tier, option) in [
        (PermissionTier::Once, "run_once"),
        (PermissionTier::Session, "run_once"),
        (PermissionTier::Always, "run_once"),
        (PermissionTier::Deny, "refuse"),
    ] {
        let mut state = live();
        arrive(&mut state, request("perm", "otask_1", "Run npm test"));
        let effect = answer(&mut state, "perm", tier);
        assert_eq!(
            answers(effect),
            [("perm".to_string(), Some(option.to_string()))],
            "{tier:?}"
        );
        assert!(state.saved_approval_rules().is_empty());
        assert!(state.session_approval_rules().is_empty());
    }
}

#[test]
fn a_choice_that_contradicts_its_button_is_not_sent() {
    for (tier, option) in [
        (PermissionTier::Deny, "run_once"),
        (PermissionTier::Once, "refuse"),
        (PermissionTier::Always, "refuse"),
    ] {
        let mut state = live();
        arrive(&mut state, request("perm", "chat_roger", "Run npm test"));
        let effect = state.apply_action(
            CardsAction::AnswerPermission {
                permission_id: "perm".into(),
                tier,
                option_id: Some(option.into()),
            }
            .into(),
        );
        assert!(answers(effect).is_empty(), "{tier:?} {option}");
        assert!(state.saved_approval_rules().is_empty());
        assert_eq!(state.pending_permissions.len(), 1);
    }
}

#[test]
fn session_and_always_keep_a_rule_of_their_own_kind_outside_threads() {
    let mut state = live();
    arrive(&mut state, request("a", "chat_roger", "Run npm test"));
    answer(&mut state, "a", PermissionTier::Session);
    assert_eq!(state.session_approval_rules().len(), 1);
    assert!(state.saved_approval_rules().is_empty());

    let mut state = live();
    arrive(&mut state, request("a", "chat_roger", "Run npm test"));
    answer(&mut state, "a", PermissionTier::Always);
    assert!(state.session_approval_rules().is_empty());
    let [rule] = state.saved_approval_rules() else {
        panic!("expected one saved rule");
    };
    assert_eq!(rule.project_id, "p1");
    assert_eq!(rule.tool_key, "execute:run npm test");
    assert!(state.take_effects().contains(&BackendEffect::SavePrefs));
}

#[test]
fn an_answer_to_a_request_that_is_gone_is_an_error() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "otask_1".into(),
        status: OrchTaskStatus::NeedsApproval,
        ..Default::default()
    }];
    assert_eq!(answer(&mut state, "gone", PermissionTier::Once), None);
    assert_eq!(state.status_toast_variant, ToastVariant::Error);

    state.clear_toast();
    let accept = state.apply_action(UiAction::AcceptTask("otask_1".into()));
    assert_eq!(accept, None);
    assert_eq!(state.status_toast_variant, ToastVariant::Error);
    assert_eq!(
        state.task_by_id("otask_1").unwrap().status,
        OrchTaskStatus::NeedsApproval
    );
}

#[test]
fn a_saved_rule_answers_only_the_same_action_in_the_same_project() {
    let mut state = with_rule(npm_rule("p1"));
    arrive(&mut state, request("same", "chat_roger", "Run  NPM test"));
    assert!(state.pending_permissions.is_empty());
    assert_eq!(
        answers(state.take_effects()),
        [("same".to_string(), Some("run_once".to_string()))]
    );

    arrive(&mut state, request("tool", "chat_roger", "Run npm publish"));
    arrive(&mut state, request("thread", "otask_1", "Run npm test"));
    assert_eq!(state.pending_permissions.len(), 2);

    let mut elsewhere = with_rule(npm_rule("p2"));
    arrive(
        &mut elsewhere,
        request("other", "chat_roger", "Run npm test"),
    );
    assert_eq!(elsewhere.pending_permissions.len(), 1);
    assert!(answers(elsewhere.take_effects()).is_empty());
}

#[test]
fn rules_never_answer_in_read_only_mode_or_the_demo() {
    for connection in [ConnectionStatus::Connected, ConnectionStatus::Demo] {
        let mut state = with_rule(npm_rule("p1"));
        state.read_only = connection.is_live();
        state.connection = connection;
        arrive(&mut state, request("perm", "chat_roger", "Run npm test"));
        assert_eq!(state.pending_permissions.len(), 1);
        assert!(answers(state.take_effects()).is_empty());
    }
}

#[test]
fn a_revoked_rule_stops_answering() {
    let mut state = with_rule(npm_rule("p1"));
    state.apply_action(UiAction::RevokeApproval("rule-p1".into()));
    assert!(state.saved_approval_rules().is_empty());
    assert!(state.take_effects().contains(&BackendEffect::SavePrefs));

    arrive(&mut state, request("perm", "chat_roger", "Run npm test"));
    assert_eq!(state.pending_permissions.len(), 1);
    assert!(answers(state.take_effects()).is_empty());
}

#[test]
fn a_rule_that_could_not_answer_gives_the_request_back() {
    let mut state = with_rule(npm_rule("p1"));
    arrive(&mut state, request("perm", "chat_roger", "Run npm test"));
    let sent = state
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .unwrap();
    state.apply_failure(&sent, &ApiError::local("offline"));
    assert_eq!(state.pending_permissions.len(), 1);
    assert_eq!(state.status_toast_variant, ToastVariant::Error);
}

#[test]
fn an_approval_request_is_answered_and_is_never_listed_as_a_rule() {
    let mut state = live();
    let approval = ApprovalRequestRecord {
        id: "appr".into(),
        status: "pending".into(),
        summary: "Reply in Slack".into(),
        ..Default::default()
    };
    state.apply_server_event(ServerEvent::ApprovalRequested(approval));
    assert_eq!(state.waiting_approvals().count(), 1);
    assert!(state.saved_approval_rules().is_empty());

    state.apply_action(UiAction::RevokeApproval("appr".into()));
    assert_eq!(state.waiting_approvals().count(), 1);

    let effect = state.apply_action(CardsAction::ApproveRequest("appr".into()).into());
    assert!(matches!(
        effect,
        Some(BackendEffect::Api(command))
            if matches!(*command, ApiCommand::Chat(ChatCommand::RespondApproval { ref id, .. }) if id == "appr")
    ));
}

fn question(id: &str) -> OrchDecisionQuestion {
    OrchDecisionQuestion {
        id: id.into(),
        prompt: format!("{id}?"),
        options: vec![OrchDecisionOption {
            id: format!("{id}_a"),
            label: format!("Answer {id}"),
            ..Default::default()
        }],
        allow_custom: true,
        ..Default::default()
    }
}

fn with_decisions(decisions: Vec<OrchDecision>) -> AppState {
    let mut state = live();
    for (index, decision) in decisions.iter().enumerate() {
        state.tasks.push(OrchTask {
            id: decision.task_id.clone(),
            ticket_number: index as i64 + 1,
            status: OrchTaskStatus::NeedsDecision,
            project_id: Some("p1".into()),
            ..Default::default()
        });
    }
    state.decisions = decisions;
    state
}

fn decision(id: &str, kind: &str, questions: Vec<OrchDecisionQuestion>) -> OrchDecision {
    OrchDecision {
        id: id.into(),
        task_id: format!("otask_{id}"),
        kind: kind.into(),
        status: "pending".into(),
        question: "How?".into(),
        questions,
        ..Default::default()
    }
}

fn resolved_with(effect: Option<BackendEffect>) -> ResolveDecisionBody {
    match effect {
        Some(BackendEffect::Api(command)) => match *command {
            ApiCommand::Decision(DecisionCommand::Resolve { body, .. }) => body,
            other => panic!("unexpected command {other:?}"),
        },
        other => panic!("unexpected effect {other:?}"),
    }
}

#[test]
fn a_plan_is_approved_only_with_an_answer_to_every_question() {
    let open_question = OrchDecisionQuestion {
        options: vec![],
        ..question("scope")
    };
    let mut state = with_decisions(vec![decision(
        "d1",
        "plan",
        vec![question("price"), open_question],
    )]);
    let approve = UiAction::ApproveDecision {
        decision_id: "d1".into(),
    };
    state.apply_action(UiAction::SetPlanStep(1));
    state.apply_action(UiAction::SelectDecisionOption {
        decision_id: "d1".into(),
        option_id: "price_a".into(),
    });
    assert_eq!(state.apply_action(approve.clone()), None);
    assert_eq!(state.plan_step, 2, "shows the question still open");
    assert_eq!(state.decision_by_id("d1").unwrap().status, "pending");

    state.apply_action(
        CardsAction::PickOption {
            decision_id: "d1".into(),
            question_id: "scope".into(),
            option_id: None,
        }
        .into(),
    );
    state.apply_action(UiAction::FocusInput(TextInputTarget::CustomDecision));
    state.apply_action(UiAction::TypeText("Only the basket".into()));
    state.apply_action(UiAction::FocusInput(TextInputTarget::CardNote));
    state.apply_action(UiAction::TypeText("Keep it small".into()));
    let answer = resolved_with(state.apply_action(approve)).answer.unwrap();
    for part in ["Answer price", "Only the basket", "Keep it small"] {
        assert!(answer.contains(part), "{part} missing from {answer}");
    }
}

#[test]
fn a_note_belongs_to_the_decision_it_was_written_on() {
    let mut state = with_decisions(vec![
        decision("d1", "decision", vec![]),
        decision("d2", "decision", vec![]),
    ]);
    state.apply_action(UiAction::SelectDeckIndex(0));
    state.apply_action(UiAction::FocusInput(TextInputTarget::CardNote));
    state.apply_action(UiAction::TypeText("for the first".into()));
    state.apply_action(UiAction::SelectDeckIndex(1));
    assert_eq!(state.card_note_text, "");
    state.apply_action(UiAction::SelectDeckIndex(0));
    assert_eq!(state.card_note_text, "for the first");

    let body = resolved_with(state.apply_action(UiAction::ApproveDecision {
        decision_id: "d1".into(),
    }));
    assert!(body.answer.unwrap().contains("for the first"));
}

#[test]
fn a_live_discussion_shows_only_what_the_backend_said() {
    let mut state = with_decisions(vec![decision("d1", "decision", vec![])]);
    state.apply_action(UiAction::SelectDeckIndex(0));
    state.apply_action(UiAction::ToggleDecisionDiscuss);
    state.apply_action(UiAction::FocusInput(TextInputTarget::Discuss));
    state.apply_action(UiAction::TypeText("Why?".into()));
    let effect = state.apply_action(UiAction::SubmitActiveInput);
    assert!(matches!(effect, Some(BackendEffect::Stream(_))));
    assert!(state
        .discuss_messages
        .iter()
        .all(|(role, _)| role == "user"));
}

#[test]
fn the_autonomy_switch_changes_the_thread_it_belongs_to() {
    let mut state = live();
    for id in ["otask_1", "otask_2"] {
        state.tasks.push(OrchTask {
            id: id.into(),
            status: OrchTaskStatus::Running,
            ..Default::default()
        });
    }
    let effect = state.apply_action(UiAction::ToggleCardAutonomy("otask_2".into()));
    assert_eq!(
        effect,
        Some(BackendEffect::Api(Box::new(
            TaskCommand::SetAutonomy {
                task_id: "otask_2".into(),
                autonomy_mode: AutonomyMode::Full,
            }
            .into()
        )))
    );
    assert!(state.is_autonomous("otask_2"));
    assert!(!state.is_autonomous("otask_1"));
    assert!(!state.autonomous_mode);
}

#[test]
fn an_autonomous_message_says_so() {
    let mut state = live();
    state.apply_action(UiAction::ToggleAutonomous);
    state.apply_action(UiAction::ComposerInput("Ship it".into()));
    let Some(BackendEffect::Stream(stream)) = state.apply_action(UiAction::SubmitComposer) else {
        panic!("expected a message to Roger");
    };
    let StreamCommand::Orchestrator { body, .. } = *stream else {
        panic!("expected a message to Roger");
    };
    assert_eq!(body.content, "[Autonomous mode: full]\nShip it");
}

#[test]
fn a_thread_started_from_the_phone_sheet_goes_out_and_lands_on_threads() {
    let mut state = live();
    state.apply_action(ShellAction::SetCompactTab(CompactTab::More).into());
    state.apply_action(ShellAction::OpenNewThread.into());
    assert!(state.features.shell.new_thread_open);
    state.apply_action(UiAction::ComposerInput("Add a share button".into()));
    let Some(BackendEffect::Stream(stream)) = state.apply_action(UiAction::SubmitComposer) else {
        panic!("expected a message to Roger");
    };
    let StreamCommand::Orchestrator { chat_id, body } = *stream else {
        panic!("expected a message to Roger");
    };
    assert_eq!(chat_id, "chat_roger");
    assert!(body.content.ends_with("Add a share button"));
    assert!(!state.features.shell.new_thread_open);
    assert_eq!(state.features.shell.compact_tab, CompactTab::Threads);
}

#[test]
fn the_phone_sheet_does_not_start_a_thread_while_offline() {
    let mut state = live();
    state.connection = ConnectionStatus::Reconnecting { attempt: 1 };
    state.apply_action(ShellAction::OpenNewThread.into());
    state.apply_action(UiAction::ComposerInput("Add a share button".into()));
    assert_eq!(state.apply_action(UiAction::SubmitComposer), None);
    assert!(state.features.shell.new_thread_open);
    assert_eq!(state.composer_text, "Add a share button");
}

#[test]
fn the_phone_sheet_keeps_a_draft_across_reloads_and_clears_it_on_send() {
    let mut state = live();
    state.apply_action(ShellAction::OpenNewThread.into());
    state.apply_input("launcher-input", "Half a thought".into());
    assert_eq!(state.prefs.new_thread_draft, "Half a thought");

    let mut reloaded = live();
    reloaded.composer_text.clear();
    reloaded.load_prefs(state.prefs.clone(), true);
    assert_eq!(reloaded.composer_text, "Half a thought");

    reloaded.apply_action(ShellAction::OpenNewThread.into());
    assert!(reloaded.apply_action(UiAction::SubmitComposer).is_some());
    assert_eq!(reloaded.prefs.new_thread_draft, "");
}

#[test]
fn cancelling_the_phone_sheet_keeps_what_was_typed() {
    let mut state = live();
    state.apply_action(ShellAction::OpenNewThread.into());
    state.apply_input("launcher-input", "Keep me".into());
    state.apply_action(ShellAction::CloseNewThread.into());
    assert!(!state.features.shell.new_thread_open);
    assert_eq!(state.composer_text, "Keep me");
}

#[test]
fn a_notice_goes_away_by_itself_or_when_dismissed() {
    let mut state = live();
    let start = state.now_ms;
    state.set_info_toast("Saved");
    state.tick(start + 1_000);
    assert_eq!(state.status_toast.as_deref(), Some("Saved"));
    let wait = state.next_tick_in().unwrap();
    assert!(wait > 0);
    state.tick(start + 60_000);
    assert_eq!(state.status_toast, None);

    state.set_error_toast("Broken");
    let id = state.features.shell.toasts.last().unwrap().id;
    state.apply_action(ShellAction::DismissToast(id).into());
    assert_eq!(state.status_toast, None);
}

#[test]
fn following_the_system_is_not_the_same_as_dark() {
    let mut state = live();
    state.theme_system = true;
    state.set_system_theme(ThemeMode::Light);
    assert_eq!(state.theme, ThemeMode::Light);

    state.apply_action(UiAction::SetTheme(ThemeMode::Dark));
    assert!(!state.theme_system);
    state.set_system_theme(ThemeMode::Light);
    assert_eq!(state.theme, ThemeMode::Dark);
}

#[test]
fn cli_theme_override_wins_over_saved_settings_until_user_changes_theme() {
    let mut state = live();
    state.theme = ThemeMode::Light;
    state.theme_override = Some(ThemeMode::Light);
    let settings = roger_protocol::AppSettings {
        theme: "dark".into(),
        ..Default::default()
    };
    state.apply_app_settings(settings);
    assert_eq!(state.theme, ThemeMode::Light);

    state.apply_action(UiAction::SetTheme(ThemeMode::Dark));
    assert_eq!(state.theme_override, None);
    assert_eq!(state.theme, ThemeMode::Dark);
}

#[test]
fn parts_that_could_not_load_keep_what_was_known_and_are_reported_once() {
    let mut state = live();
    let bundle = StateSnapshotBundle {
        failures: vec![LoadFailure {
            key: ApiCommand::from(ProjectCommand::List {}).key(),
            label: "load projects".into(),
            error: "timeout".into(),
        }],
        ..Default::default()
    };
    state.apply_bootstrap(bundle);
    assert_eq!(state.projects.len(), 2);
    assert_eq!(state.status_toast_variant, ToastVariant::Error);
    assert!(state.status_toast.as_deref().unwrap().contains("timeout"));
}

#[test]
fn a_change_that_failed_is_shown_and_the_state_is_read_again() {
    let mut state = live();
    state.tasks.push(OrchTask {
        id: "otask_1".into(),
        status: OrchTaskStatus::Running,
        ..Default::default()
    });
    let command: ApiCommand = TaskCommand::Stop {
        task_id: "otask_1".into(),
    }
    .into();
    state.apply_failure(&command, &ApiError::local("offline"));
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Couldn't stop this thread: offline")
    );
    assert_eq!(state.take_effects(), [BackendEffect::RefreshBootstrap]);
}

#[test]
fn a_choice_between_two_macs_shows_while_its_thread_works_and_changes_only_itself() {
    for status in [
        OrchTaskStatus::Running,
        OrchTaskStatus::Queued,
        OrchTaskStatus::Failed,
    ] {
        let mut state = with_decisions(Vec::new());
        state.tasks.push(OrchTask {
            id: "otask_v".into(),
            status,
            ..Default::default()
        });
        let card = decision("v", "versions", Vec::new());
        state.apply_orch_event(OrchEvent::DecisionRequested {
            decision: card,
            task_title: "Shared".into(),
            artifacts: Vec::new(),
        });
        assert!(state.deck_cards().iter().any(|card| card.id == "v"));
        assert!(state
            .needs_attention_task_ids()
            .contains(&"otask_v".to_string()));
        assert_eq!(state.task_by_id("otask_v").unwrap().status, status);
        state.resolve_pending_decisions_for_new_turn("otask_v", Some("carry on"));
        assert_eq!(state.decision_by_id("v").unwrap().status, "pending");
    }
}

#[test]
fn default_settings_keep_25d_orbit_while_explicit_modes_switch() {
    let mut state = live();
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25);

    state.apply_app_settings(roger_protocol::AppSettings {
        orchestrator_canvas_mode: "orbit25".into(),
        ..Default::default()
    });
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25);

    state.apply_app_settings(roger_protocol::AppSettings {
        orchestrator_canvas_mode: "network".into(),
        ..Default::default()
    });
    assert_eq!(state.canvas_mode, CanvasMode::Cards);
    assert_eq!(state.canvas_style, CanvasStyle::Classic);

    state.apply_app_settings(roger_protocol::AppSettings {
        orchestrator_canvas_mode: "orbit25light".into(),
        ..Default::default()
    });
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25Light);
}

#[test]
fn switching_orbit_style_persists_to_backend_settings_and_local_prefs() {
    let mut state = live();
    state.apply_app_settings(roger_protocol::AppSettings {
        orchestrator_canvas_mode: "orbit25light".into(),
        ..Default::default()
    });
    state.take_effects();
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25Light);

    let effect = state.apply_action(UiAction::SetCanvasStyle(CanvasStyle::Orbit25));
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25);
    assert_eq!(state.prefs.canvas_view.as_deref(), Some("orbit25"));
    assert_eq!(state.prefs.orbit_style.as_deref(), Some("orbit25"));
    assert!(state.take_effects().contains(&BackendEffect::SavePrefs));
    match effect {
        Some(BackendEffect::Api(cmd)) => match *cmd {
            ApiCommand::Settings(SettingsCommand::Patch { patch }) => {
                assert_eq!(patch, serde_json::json!({ "orchestrator_canvas_mode": "orbit25" }));
            }
            other => panic!("expected SettingsCommand::Patch, got {other:?}"),
        },
        other => panic!("expected Api effect, got {other:?}"),
    }

    let effect = state.apply_action(UiAction::SetCanvasStyle(CanvasStyle::Orbit25Light));
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25Light);
    assert_eq!(state.prefs.canvas_view.as_deref(), Some("orbit25light"));
    assert_eq!(state.prefs.orbit_style.as_deref(), Some("orbit25light"));
    assert!(state.take_effects().contains(&BackendEffect::SavePrefs));
    match effect {
        Some(BackendEffect::Api(cmd)) => match *cmd {
            ApiCommand::Settings(SettingsCommand::Patch { patch }) => {
                assert_eq!(
                    patch,
                    serde_json::json!({ "orchestrator_canvas_mode": "orbit25light" })
                );
            }
            other => panic!("expected SettingsCommand::Patch, got {other:?}"),
        },
        other => panic!("expected Api effect, got {other:?}"),
    }
}

#[test]
fn saved_25d_orbit_pref_wins_over_stale_backend_orbit25light_on_launch_and_heals_backend() {
    for canvas_view in [Some("orbit25".to_string()), Some("board".to_string())] {
        let mut state = live();
        state.load_prefs(
            UiPrefs {
                canvas_view,
                orbit_style: Some("orbit25".into()),
                ..Default::default()
            },
            true,
        );
        state.take_effects();
        assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
        assert_eq!(state.canvas_style, CanvasStyle::Orbit25);

        state.apply_bootstrap(StateSnapshotBundle {
            settings: Some(roger_protocol::AppSettings {
                orchestrator_canvas_mode: "orbit25light".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
        assert_eq!(state.canvas_style, CanvasStyle::Orbit25);
        assert_eq!(
            state.settings.as_ref().map(|s| s.orchestrator_canvas_mode.as_str()),
            Some("orbit25")
        );
        let healed = state.take_effects().into_iter().any(|effect| match effect {
            BackendEffect::Api(cmd) => matches!(
                *cmd,
                ApiCommand::Settings(SettingsCommand::Patch { patch })
                    if patch == serde_json::json!({ "orchestrator_canvas_mode": "orbit25" })
            ),
            _ => false,
        });
        assert!(healed);
    }
}

#[test]
fn opening_a_card_keeps_25d_orbit_as_launch_view() {
    let mut state = live();
    let effect = state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    assert!(effect.is_none());
    assert_eq!(state.canvas_mode, CanvasMode::Cards);
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25);
    assert_eq!(state.prefs.canvas_view.as_deref(), Some("orbit25"));
    assert_eq!(state.prefs.orbit_style.as_deref(), Some("orbit25"));

    let saved = state.prefs.clone();
    let mut relaunched = live();
    relaunched.load_prefs(saved, true);
    assert_eq!(relaunched.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(relaunched.canvas_style, CanvasStyle::Orbit25);
}

fn paired_phone() -> AppState {
    let mut state = live();
    state.access = ClientAccess::PairedDevice;
    state
}

#[test]
fn a_paired_phone_never_asks_for_a_route_it_is_refused() {
    let mut state = paired_phone();
    let start = state.now_ms;
    let bundle = StateSnapshotBundle {
        projects: state.projects.clone(),
        ..Default::default()
    };
    state.apply_bootstrap(bundle.clone());
    state.resync_after_reconnect(bundle);
    for section in SettingsSection::ALL {
        state.apply_action(UiAction::OpenSettings(section));
    }
    for minutes in 1..30 {
        state.tick(start + minutes * 60_000);
    }

    let asked: Vec<_> = state
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(command.request()),
            _ => None,
        })
        .collect();
    assert!(!asked.is_empty());
    for request in asked {
        assert!(request.allowed_for_device(), "asked for {}", request.key());
        assert!(!request.path.contains("trust/check"), "asked about trust");
    }
}

#[test]
fn a_refused_change_on_a_phone_says_where_to_make_it() {
    let mut state = paired_phone();
    let delete = McpCommand::DeleteServer { id: "m1".into() };
    let effect = state.apply_action(UiAction::Run(Box::new(delete.into())));
    assert!(effect.is_none());
    assert_eq!(state.status_toast.as_deref(), Some("Do this on your Mac"));
}

#[test]
fn safeguard_blocked_task_reports_blocked_by_safeguards_and_handles_rewrite_and_stop() {
    let block = SafeguardBlockInfo {
        agent_id: "claude-code".into(),
        model: "claude-opus-4-7".into(),
        reason: "Provider safety filter refused the request.".into(),
        message_id: None,
        at: "2026-01-01T00:00:00Z".into(),
    };
    let mut task = OrchTask {
        id: "otask_sg".into(),
        title: "Investigate incident".into(),
        status: OrchTaskStatus::NeedsDecision,
        safeguard_block: Some(block.clone()),
        ..Default::default()
    };
    let described = crate::logic::threads::thread_status::describe_thread_status(&task);
    assert_eq!(described.label, "Blocked by safeguards");
    assert_eq!(described.tone, StatusRefTone::Warn);

    task.status = OrchTaskStatus::Running;
    assert_ne!(
        crate::logic::threads::thread_status::describe_thread_status(&task).label,
        "Blocked by safeguards"
    );
    task.status = OrchTaskStatus::NeedsDecision;

    let sg_decision = OrchDecision {
        id: "dec_sg".into(),
        task_id: "otask_sg".into(),
        kind: "decision".into(),
        title: "Blocked by safeguards".into(),
        options: vec![
            OrchDecisionOption {
                id: SAFEGUARD_SWITCH_OPTION_ID.into(),
                label: "Switch to Gemini · High".into(),
                recommended: true,
                ..Default::default()
            },
            OrchDecisionOption {
                id: SAFEGUARD_REWRITE_OPTION_ID.into(),
                label: "Rewrite the request".into(),
                ..Default::default()
            },
            OrchDecisionOption {
                id: SAFEGUARD_STOP_OPTION_ID.into(),
                label: "Stop this thread".into(),
                ..Default::default()
            },
        ],
        status: "pending".into(),
        ..Default::default()
    };

    let mut state = live();
    state.tasks = vec![task.clone()];
    state.decisions = vec![sg_decision.clone()];
    let tip = state.safeguard_block_tooltip(&task).unwrap();
    assert!(tip.starts_with("Blocked by safeguards ("));
    assert!(tip.contains("Provider safety filter refused the request."));

    let focus = state.apply_action(UiAction::SelectDecisionOption {
        decision_id: "dec_sg".into(),
        option_id: SAFEGUARD_REWRITE_OPTION_ID.into(),
    });
    assert_eq!(
        focus,
        Some(BackendEffect::Ui(roger_core::UiCommand::Focus {
            id: crate::fields::note_field("dec_sg"),
        }))
    );

    assert_eq!(
        state.apply_action(UiAction::ApproveDecision {
            decision_id: "dec_sg".into(),
        }),
        None
    );

    state.apply_action(
        CardsAction::SetNote {
            decision_id: "dec_sg".into(),
            text: "Inspect the auth middleware logs".into(),
        }
        .into(),
    );
    let body = resolved_with(state.apply_action(UiAction::ApproveDecision {
        decision_id: "dec_sg".into(),
    }));
    assert_eq!(
        body.option_id.as_deref(),
        Some(SAFEGUARD_REWRITE_OPTION_ID)
    );
    assert_eq!(
        body.answer.as_deref(),
        Some("Inspect the auth middleware logs")
    );
    assert!(!state.task_by_id("otask_sg").unwrap().is_safeguard_blocked());

    let mut stop_state = live();
    stop_state.tasks = vec![task];
    stop_state.decisions = vec![sg_decision];
    stop_state.apply_action(UiAction::SelectDecisionOption {
        decision_id: "dec_sg".into(),
        option_id: SAFEGUARD_STOP_OPTION_ID.into(),
    });
    let stop_body = resolved_with(stop_state.apply_action(UiAction::ApproveDecision {
        decision_id: "dec_sg".into(),
    }));
    assert_eq!(
        stop_body.option_id.as_deref(),
        Some(SAFEGUARD_STOP_OPTION_ID)
    );
    let stopped = stop_state.task_by_id("otask_sg").unwrap();
    assert!(!stopped.is_safeguard_blocked());
    assert_eq!(stopped.status, OrchTaskStatus::Cancelled);
}
