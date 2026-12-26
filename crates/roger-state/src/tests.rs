use super::*;
use roger_core::{DevBackendState, DevBuildTarget};
use roger_protocol::*;
use serde_json::json;

fn api(effect: Option<BackendEffect>) -> ApiCommand {
    match effect {
        Some(BackendEffect::Api(command)) => *command,
        other => panic!("expected one command, got {other:?}"),
    }
}

#[test]
fn demo_state_matches_pixel_fruit_shop_dataset_and_six_deck_cards() {
    let state = AppState::demo();
    assert_eq!(state.connection, ConnectionStatus::Demo);
    assert_eq!(state.tasks.len(), 9);
    assert_eq!(state.decisions.len(), 2);
    assert_eq!(state.artifacts.len(), 3);
    assert_eq!(state.selected_deck_index, 1);
    assert_eq!(state.selected_task_id.as_deref(), Some("otask_fruit_5"));
    assert_eq!(state.plan_step, 0);
    assert!(state.plan_note.is_empty());
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    assert!(state.threads_dock_expanded);
    assert_eq!(state.perf_cpu_pct, 19);
    assert_eq!(state.perf_gpu_pct, None);
    assert_eq!(state.perf_ram_pct, 61);
    assert_eq!(state.perf_slots_used, 3);
    assert_eq!(state.perf_slots_total, 4);
    assert_eq!(state.linear_summary, "2 in review · 3 Linear");
    assert_eq!(state.failed_count, 2);
    assert_eq!(state.history_count, 3);

    let cards = state.deck_cards();
    assert_eq!(cards.len(), 6);

    assert_eq!(cards[0].kind, DeckCardKind::Decision);
    assert_eq!(cards[0].task_id, "otask_fruit_4");
    assert_eq!(cards[0].decision_id.as_deref(), Some("odec_fruit_4"));

    assert_eq!(cards[1].kind, DeckCardKind::Plan);
    assert_eq!(cards[1].task_id, "otask_fruit_5");
    assert_eq!(cards[1].decision_id.as_deref(), Some("odec_plan_fruit_5"));
    assert_eq!(cards[1].title, "Plan: gift wrapping");

    assert_eq!(cards[2].kind, DeckCardKind::Permission);
    assert_eq!(cards[2].task_id, "otask_pfs_9");
    assert_eq!(cards[2].decision_id, None);
    assert_eq!(cards[2].title, "Check the basket tests still pass");

    assert_eq!(cards[3].kind, DeckCardKind::Review);
    assert_eq!(cards[3].task_id, "otask_fruit_1");
    assert_eq!(cards[3].subtitle, "roger/discount-codes-126e37");

    assert_eq!(cards[4].kind, DeckCardKind::Review);
    assert_eq!(cards[4].task_id, "otask_fruit_2");
    assert_eq!(cards[4].subtitle, "roger/winter-harvest-banner");

    assert_eq!(cards[5].kind, DeckCardKind::Audit);
    assert_eq!(cards[5].task_id, "otask_pfs_10");
    assert_eq!(cards[5].title, "Find out which fruit sells out first");

    let spec = state.artifacts_for_decision("odec_plan_fruit_5");
    assert_eq!(spec.len(), 1);
    assert_eq!(spec[0].kind, "spec");
    let spec_body = spec[0].content.as_deref().unwrap();
    assert!(spec_body.contains("## Basket"));
    assert!(spec_body.contains("## Price"));
    assert!(spec_body.contains("## Checks"));

    let diff = state.artifacts_for_task("otask_fruit_1");
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].kind, "diff");

    let running_pfs5 = state.task_by_id("otask_pfs_5").unwrap();
    assert_eq!(running_pfs5.status, OrchTaskStatus::Running);
    assert_eq!(
        state.live_activity.get("otask_pfs_5").map(String::as_str),
        Some("Building · Claude Haiku 5.5 (Medium)")
    );

    let running_fruit3 = state.task_by_id("otask_fruit_3").unwrap();
    assert_eq!(running_fruit3.status, OrchTaskStatus::Running);
    assert_eq!(
        state.live_activity.get("otask_fruit_3").map(String::as_str),
        Some("Building · Claude Haiku 5.5 (Medium)")
    );

    let blocked = state.task_by_id("otask_pfs_8").unwrap();
    assert_eq!(blocked.status, OrchTaskStatus::Paused);
    assert_eq!(
        blocked.block_note.as_deref(),
        Some("The box depends on how gift wrapping is planned.")
    );
}

#[test]
fn filtered_tasks_respects_sidebar_filter() {
    let mut state = AppState::demo();
    assert_eq!(state.filtered_tasks().len(), 9);

    state.apply_action(UiAction::SelectSidebarFilter(TaskFilter::Active));
    assert_eq!(state.filtered_tasks().len(), 2);

    state.apply_action(UiAction::SelectSidebarFilter(TaskFilter::NeedsAction));
    assert_eq!(state.filtered_tasks().len(), 5);

    state.apply_action(UiAction::SelectSidebarFilter(TaskFilter::Completed));
    assert_eq!(state.filtered_tasks().len(), 1);
    assert_eq!(state.filtered_tasks()[0].id, "otask_pfs_10");
}

#[test]
fn apply_action_handles_navigation_plan_stepper_dock_canvas_approval_and_theme() {
    let mut state = AppState::demo();
    assert_eq!(state.selected_deck_index, 1);

    state.apply_action(UiAction::SetPlanStep(2));
    assert_eq!(state.plan_step, 2);

    state.apply_action(UiAction::PlanNoteInput("Include ribbon colour".to_string()));
    assert_eq!(state.plan_note, "Include ribbon colour");

    state.apply_action(UiAction::ToggleThreadsDock);
    assert!(!state.threads_dock_expanded);
    state.apply_action(UiAction::ToggleThreadsDock);
    assert!(state.threads_dock_expanded);

    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    assert_eq!(state.canvas_mode, CanvasMode::Cards);

    state.apply_action(UiAction::PrevDeckCard);
    assert_eq!(state.selected_deck_index, 0);
    assert_eq!(state.plan_step, 0);
    assert_eq!(state.selected_task_id.as_deref(), Some("otask_fruit_4"));

    state.apply_action(UiAction::SetPlanStep(1));
    state.apply_action(UiAction::NextDeckCard);
    assert_eq!(state.selected_deck_index, 1);
    assert_eq!(state.plan_step, 0);
    assert_eq!(state.selected_task_id.as_deref(), Some("otask_fruit_5"));

    state.apply_action(UiAction::SetPlanStep(2));
    state.apply_action(UiAction::SelectDeckIndex(2));
    assert_eq!(state.selected_deck_index, 2);
    assert_eq!(state.plan_step, 0);
    assert_eq!(state.selected_task_id.as_deref(), Some("otask_pfs_9"));

    state.apply_action(UiAction::SelectDecisionOption {
        decision_id: "odec_fruit_4".to_string(),
        option_id: "opt_session_storage".to_string(),
    });
    assert_eq!(
        state.selected_option_for("odec_fruit_4"),
        Some("opt_session_storage")
    );

    let mut live = state.clone();
    live.connection = ConnectionStatus::Connected;
    let approve = UiAction::ApproveDecision {
        decision_id: "odec_fruit_4".to_string(),
    };
    let ApiCommand::Decision(DecisionCommand::Resolve { decision_id, body }) =
        api(live.apply_action(approve.clone()))
    else {
        panic!("expected the decision to be resolved");
    };
    assert_eq!(decision_id, "odec_fruit_4");
    assert_eq!(body.option_id.as_deref(), Some("opt_session_storage"));
    assert_eq!(body.answer.as_deref(), Some("Until the tab closes"));
    assert_eq!(body.resume, Some(true));

    assert_eq!(state.apply_action(approve), None);
    assert_eq!(
        state.decision_by_id("odec_fruit_4").unwrap().status,
        "resolved"
    );
    assert_eq!(
        state.task_by_id("otask_fruit_4").unwrap().status,
        OrchTaskStatus::Running
    );
    assert_eq!(state.deck_cards().len(), 5);

    state.apply_action(UiAction::CycleTheme);
    assert_eq!(state.theme, ThemeMode::Light);
    state.apply_action(UiAction::SetTheme(ThemeMode::Dark));
    assert_eq!(state.theme, ThemeMode::Dark);

    state.apply_action(UiAction::CycleAccent);
    assert_eq!(state.accent, AccentName::Blue);
    state.apply_action(UiAction::SetAccent(AccentName::Amber));
    assert_eq!(state.accent, AccentName::Amber);

    state.apply_action(UiAction::ToggleAutonomous);
    assert!(state.autonomous_mode);
}

#[test]
fn composer_submit_creates_demo_task_in_demo_mode_and_emits_effect_in_live_mode() {
    let mut state = AppState::demo();
    state.apply_action(UiAction::ComposerInput(
        "Add keyboard shortcut hints".to_string(),
    ));
    let demo_effect = state.apply_action(UiAction::SubmitComposer);
    assert!(demo_effect.is_none());
    assert!(state.composer_text.is_empty());
    assert_eq!(
        state.dispatched_messages,
        vec!["Add keyboard shortcut hints"]
    );
    assert_eq!(state.tasks.len(), 10);
    assert_eq!(state.tasks.last().unwrap().ticket_number, 11);

    state.connection = ConnectionStatus::Connected;
    state.apply_action(UiAction::ComposerInput("Ship release notes".to_string()));
    let live_effect = state.apply_action(UiAction::SubmitComposer);
    assert!(state.composer_text.is_empty());
    let Some(BackendEffect::Stream(stream)) = live_effect else {
        panic!("expected a streamed message, got {live_effect:?}");
    };
    let StreamCommand::Orchestrator { chat_id, body } = *stream else {
        panic!("expected a message to Roger");
    };
    assert_eq!(chat_id, "chat_pixel_fruit_shop");
    assert_eq!(body.content, "Ship release notes");
}

#[test]
fn apply_server_event_mutates_tasks_decisions_artifacts_and_activity() {
    let mut state = AppState::demo();

    let new_task = OrchTask {
        id: "otask_300".to_string(),
        ticket_number: 300,
        title: "Live WebSocket Task".to_string(),
        status: OrchTaskStatus::Running,
        ..OrchTask::default()
    };
    state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated {
        task: new_task,
    }));
    assert!(state.task_by_id("otask_300").is_some());

    state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskProgress {
        task_id: "otask_300".to_string(),
        activity: "Compiling shaders".to_string(),
        tool_call: None,
        delta_preview: None,
    }));
    assert_eq!(
        state.live_activity.get("otask_300").map(String::as_str),
        Some("Compiling shaders")
    );

    let art = OrchArtifact {
        id: "oart_300".to_string(),
        task_id: "otask_300".to_string(),
        kind: "report".to_string(),
        title: "Build report".to_string(),
        content: Some("All green".to_string()),
        metadata: json!({}),
        ..OrchArtifact::default()
    };
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::ArtifactPublished {
            artifact: art,
            task_title: "Live WebSocket Task".to_string(),
            by_roger: true,
        },
    ));
    assert_eq!(state.artifacts_for_task("otask_300").len(), 1);

    let dec = OrchDecision {
        id: "odec_300".to_string(),
        task_id: "otask_300".to_string(),
        kind: "decision".to_string(),
        title: "Shader precision".to_string(),
        status: "pending".to_string(),
        options: vec![OrchDecisionOption {
            id: "f32".to_string(),
            label: "Full f32".to_string(),
            description: None,
            recommended: true,
        }],
        ..OrchDecision::default()
    };
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::DecisionRequested {
            decision: dec.clone(),
            task_title: "Live WebSocket Task".to_string(),
            artifacts: Vec::new(),
        },
    ));
    assert_eq!(state.selected_option_for("odec_300"), Some("f32"));
    assert_eq!(
        state.task_by_id("otask_300").unwrap().status,
        OrchTaskStatus::NeedsDecision
    );

    let mut resolved_dec = dec;
    resolved_dec.status = "resolved".to_string();
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::DecisionResolved {
            decision: resolved_dec,
            task_title: "Live WebSocket Task".to_string(),
        },
    ));
    assert_eq!(state.decision_by_id("odec_300").unwrap().status, "resolved");

    state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCompleted {
        task_id: "otask_300".to_string(),
        title: "Live WebSocket Task".to_string(),
        summary: "Done".to_string(),
        artifacts: Vec::new(),
    }));
    let task = state.task_by_id("otask_300").unwrap();
    assert_eq!(task.latest_summary, "Done");
    assert_eq!(task.status, OrchTaskStatus::NeedsDecision);
    assert!(!state.live_activity.contains_key("otask_300"));

    state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::WakeupStatus {
        text: "Orchestrator idle".to_string(),
    }));
    assert_eq!(state.status_toast.as_deref(), Some("Orchestrator idle"));

    state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskDeleted {
        task_id: "otask_300".to_string(),
        title: "Live WebSocket Task".to_string(),
        merged: false,
    }));
    assert!(state.task_by_id("otask_300").is_none());
    assert!(state.artifacts_for_task("otask_300").is_empty());
}

#[test]
fn backend_client_ws_url_and_backoff_work() {
    let client_default = BackendClient::new("", None);
    assert_eq!(client_default.base_url(), DEFAULT_BACKEND_URL);
    assert_eq!(client_default.ws_url(), "ws://127.0.0.1:47821/api/ws");

    let client_http_token =
        BackendClient::new("http://127.0.0.1:47821/", Some("tok_123".to_string()));
    assert_eq!(
        client_http_token.ws_url(),
        "ws://127.0.0.1:47821/api/ws?token=tok_123"
    );

    let client_https = BackendClient::new("https://roger.local:8443", Some("a+b".to_string()));
    assert_eq!(
        client_https.ws_url(),
        "wss://roger.local:8443/api/ws?token=a%2Bb"
    );

    let client_empty_token = BackendClient::new("http://127.0.0.1:47821", Some("   ".to_string()));
    assert_eq!(client_empty_token.ws_url(), "ws://127.0.0.1:47821/api/ws");

    assert_eq!(reconnect_backoff_ms(0), 1000);
    assert_eq!(reconnect_backoff_ms(1), 1600);
    assert_eq!(reconnect_backoff_ms(2), 2560);
    assert_eq!(reconnect_backoff_ms(10), 10_000);
}

#[test]
fn apply_snapshot_and_remaining_actions_behave_cleanly() {
    let mut state = AppState::default();
    let demo = AppState::demo();
    state.apply_snapshot(OrchestratorSnapshot {
        chat: demo.chat.clone(),
        tasks: demo.tasks.clone(),
        decisions: demo.decisions.clone(),
        artifacts: demo.artifacts.clone(),
        live_task_activity: HashMap::from([(
            "otask_fruit_3".to_string(),
            roger_protocol::OrchLiveTaskTelemetry {
                activity: Some("Drawing the watermelon sprite".to_string()),
                ..Default::default()
            },
        )]),
        ..OrchestratorSnapshot::default()
    });
    assert_eq!(state.tasks.len(), 9);
    assert_eq!(
        state.live_activity.get("otask_fruit_3").map(String::as_str),
        Some("Drawing the watermelon sprite")
    );
    assert_eq!(
        state.selected_option_for("odec_plan_fruit_5"),
        Some("opt_per_basket")
    );

    state.apply_action(UiAction::SelectTask("otask_fruit_5".to_string()));
    state.apply_action(UiAction::PlanNoteInput("Use flat basket fee".to_string()));
    let revise = UiAction::ReviseDecision {
        decision_id: "odec_plan_fruit_5".to_string(),
    };
    let mut live = state.clone();
    live.connection = ConnectionStatus::Connected;
    let ApiCommand::Decision(DecisionCommand::Resolve { decision_id, body }) =
        api(live.apply_action(revise.clone()))
    else {
        panic!("expected the plan to be sent back");
    };
    assert_eq!(decision_id, "odec_plan_fruit_5");
    assert_eq!(body.action.as_deref(), Some("revise"));
    assert!(body.answer.unwrap().contains("Use flat basket fee"));
    state.connection = ConnectionStatus::Demo;
    assert_eq!(state.apply_action(revise), None);
    assert!(state.plan_note.is_empty());

    state.apply_action(UiAction::DismissDeckCard("odec_fruit_4".to_string()));
    state.apply_action(UiAction::DismissDeckCard(
        "permission:perm_pfs_9".to_string(),
    ));
    assert_eq!(state.deck_cards().len(), 3);
    assert_eq!(state.deck_cards()[0].kind, DeckCardKind::Review);

    let merge = UiAction::MergeTask("otask_fruit_1".to_string());
    let mut live = state.clone();
    live.connection = ConnectionStatus::Connected;
    assert!(matches!(
        api(live.apply_action(merge.clone())),
        ApiCommand::Task(TaskCommand::Merge { task_id, .. }) if task_id == "otask_fruit_1"
    ));
    assert_eq!(state.apply_action(merge), None);
    assert_eq!(
        state.task_by_id("otask_fruit_1").unwrap().status,
        OrchTaskStatus::Completed
    );
    assert_eq!(state.deck_cards().len(), 2);

    state.apply_action(UiAction::AcceptTask("otask_fruit_2".to_string()));
    state.apply_action(UiAction::AcceptTask("otask_pfs_10".to_string()));
    assert!(state.deck_cards().is_empty());

    assert!(matches!(
        state.apply_action(UiAction::ToggleQuickEntry),
        Some(BackendEffect::ToggleQuickEntry)
    ));
    assert_eq!(state.view_mode, ViewMode::QuickEntry);

    assert!(matches!(
        state.apply_action(UiAction::ReloadTokens),
        Some(BackendEffect::ReloadTokens)
    ));
    assert!(matches!(
        state.apply_action(UiAction::ReloadViews),
        Some(BackendEffect::ReloadViews)
    ));

    let shared = SharedAppState::demo();
    shared.apply_action(UiAction::CycleTheme);
    assert_eq!(shared.snapshot().theme, ThemeMode::Light);

    let serialized = serde_json::to_string(&shared.snapshot()).unwrap();
    let roundtrip: AppState = serde_json::from_str(&serialized).unwrap();
    assert_eq!(roundtrip.tasks.len(), 9);
    assert_eq!(roundtrip.theme, ThemeMode::Light);
    assert_eq!(roundtrip.perf_cpu_pct, 19);
    assert_eq!(roundtrip.linear_summary, "2 in review · 3 Linear");

    let legacy_json = r#"{
        "connection": "Demo",
        "backend_url": "http://127.0.0.1:47821",
        "theme": "Dark",
        "accent": "Indigo",
        "view_mode": "Main",
        "chat": null,
        "tasks": [],
        "decisions": [],
        "artifacts": [],
        "selected_task_id": null,
        "selected_deck_index": 0,
        "selected_options": {},
        "sidebar_filter": "All",
        "autonomous_mode": false,
        "composer_text": "",
        "status_toast": null,
        "live_activity": {},
        "dispatched_messages": []
    }"#;
    let legacy: AppState = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(legacy.plan_step, 0);
    assert_eq!(legacy.canvas_mode, CanvasMode::Orbit25);
    assert!(legacy.threads_dock_expanded);
    assert_eq!(legacy.perf_cpu_pct, 19);
    assert_eq!(legacy.perf_gpu_pct, None);
    assert_eq!(legacy.perf_ram_pct, 61);
    assert_eq!(legacy.perf_slots_used, 3);
    assert_eq!(legacy.perf_slots_total, 4);
    assert_eq!(legacy.linear_summary, "2 in review · 3 Linear");
    assert_eq!(legacy.failed_count, 2);
    assert_eq!(legacy.history_count, 3);
}

#[test]
fn multi_input_routing_and_lifecycle_and_overlay_exclusion_work() {
    let mut state = AppState::demo();
    assert_eq!(state.history_tasks.len(), 3);
    assert_eq!(state.failed_tasks.len(), 2);
    assert_eq!(state.in_review_count(), 2);

    state.apply_action(UiAction::FocusInput(TextInputTarget::CardNote));
    state.apply_action(UiAction::TypeText("Keep ribbon blue!".to_string()));
    state.apply_action(UiAction::BackspaceInput);
    assert_eq!(state.card_note_text, "Keep ribbon blue");
    assert_eq!(state.plan_note, "Keep ribbon blue");
    let mut on_plan = state.clone();
    on_plan.apply_action(UiAction::SubmitActiveInput);
    assert!(on_plan.card_note_text.is_empty());
    assert_eq!(
        on_plan
            .decision_by_id("odec_plan_fruit_5")
            .unwrap()
            .outcome
            .as_deref(),
        Some("revise")
    );

    state.apply_action(UiAction::FocusInput(TextInputTarget::Discuss));
    state.apply_action(UiAction::TypeText("What about edge cases?".to_string()));
    state.apply_action(UiAction::SubmitActiveInput);
    assert!(state.discuss_input_text.is_empty());
    assert_eq!(state.discuss_messages.len(), 2);

    state.apply_action(UiAction::FocusInput(TextInputTarget::Inspector));
    state.apply_action(UiAction::TypeText("Add unit test".to_string()));
    state.apply_action(UiAction::SubmitActiveInput);
    assert!(state.inspector_input_text.is_empty());
    assert_eq!(state.status_toast.as_deref(), Some("Follow-up sent"));

    state.apply_action(UiAction::FocusInput(TextInputTarget::SettingsSearch));
    state.apply_action(UiAction::TypeText("theme".to_string()));
    assert_eq!(state.settings_search_text, "theme");
    assert_eq!(state.settings_search, "theme");

    state.apply_action(UiAction::FocusInput(TextInputTarget::CustomDecision));
    state.apply_action(UiAction::TypeText("Use IndexedDB".to_string()));
    state.apply_action(UiAction::SubmitActiveInput);
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Custom instruction saved")
    );

    state.apply_action(UiAction::ApproveDecision {
        decision_id: "odec_plan_fruit_5".to_string(),
    });
    let fruit_5 = state.task_by_id("otask_fruit_5").unwrap();
    assert_eq!(fruit_5.status, OrchTaskStatus::Running);
    assert_eq!(fruit_5.work_stage, "implement");

    state.apply_action(UiAction::MergeTask("otask_fruit_1".to_string()));
    assert!(!state.tasks.iter().any(|t| t.id == "otask_fruit_1"));
    assert_eq!(state.history_tasks.len(), 4);
    assert_eq!(state.history_count, 4);
    assert_eq!(state.in_review_count(), 1);
    assert_eq!(state.linear_summary, "1 in review · 3 Linear");

    state.apply_action(UiAction::DenyPermission {
        task_id: "otask_pfs_9".to_string(),
        decision_id: String::new(),
    });
    assert!(state.permission_for_task("otask_pfs_9").is_none());
    assert_ne!(
        state.task_by_id("otask_pfs_9").unwrap().status,
        OrchTaskStatus::Cancelled
    );
    assert_eq!(state.failed_count, 2);

    state.clear_toast();
    state.apply_action(UiAction::StartAuditThreads);
    assert!(state.status_toast.is_none());
    let tasks_before = state.tasks.len();
    state.apply_action(UiAction::ToggleAuditSuggestion(
        "sact_low_stock".to_string(),
    ));
    state.apply_action(UiAction::StartAuditThreads);
    assert_eq!(state.tasks.len(), tasks_before + 1);
    assert_eq!(
        state.tasks.last().unwrap().model,
        "Claude Haiku 5.5 (Medium)"
    );
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Started 1 follow-up thread")
    );

    state.apply_action(UiAction::DismissDeckCard("odec_fruit_4".to_string()));
    assert!(!state
        .deck_cards()
        .iter()
        .any(|c| c.task_id == "otask_fruit_4"));
    state.apply_action(UiAction::SelectTask("otask_fruit_4".to_string()));
    assert!(state
        .deck_cards()
        .iter()
        .any(|c| c.task_id == "otask_fruit_4"));

    state.apply_action(UiAction::SetCanvasStyle(CanvasStyle::Orbit25Light));
    assert_eq!(state.theme, ThemeMode::Light);
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
    state.apply_action(UiAction::SetTheme(ThemeMode::Dark));
    assert_eq!(state.canvas_style, CanvasStyle::Orbit25);

    state.apply_action(UiAction::ToggleSlackPanel);
    assert!(state.slack_panel_open);
    state.apply_action(UiAction::OpenSettings(SettingsSection::General));
    assert!(state.settings_open);
    assert!(!state.slack_panel_open);
    assert_eq!(state.active_input, TextInputTarget::Launcher);
    state.apply_action(UiAction::CloseOverlay);
    assert!(!state.settings_open);

    state.apply_action(UiAction::ToggleClaudeAgent);
    assert!(!state.claude_agent_enabled);
    state.apply_action(UiAction::SetImpactZoom(15));
    assert_eq!(state.impact_zoom_pct, 120);
    state.apply_action(UiAction::TogglePerfMetric("gpu".to_string()));
    assert!(!state.perf_show_gpu);
    state.apply_action(UiAction::RevokeApproval("npm-test-pfs".to_string()));
    assert!(state
        .saved_approval_rules()
        .iter()
        .all(|rule| rule.id != "npm-test-pfs"));
    state.apply_action(UiAction::CycleProviderModel("claude".to_string()));
    assert_eq!(state.provider_model_idx.get("claude"), Some(&1));
    state.apply_action(UiAction::CycleSetupEffort("coding".to_string()));
    assert_eq!(
        state
            .setup_effort_overrides
            .get("coding")
            .map(String::as_str),
        Some("High")
    );
}

#[test]
fn empty_live_and_bootstrap_hydrate_cleanly_without_demo_bleed() {
    let mut state = AppState::empty_live("http://127.0.0.1:47821", true);
    assert_eq!(state.connection, ConnectionStatus::Connecting);
    assert!(state.read_only);
    assert_eq!(state.perf_cpu_pct, 0);
    assert_eq!(state.perf_ram_pct, 0);
    assert_eq!(state.history_count, 0);
    assert_eq!(state.failed_count, 0);
    assert_eq!(state.linear_summary, "0 in review");

    let bundle = StateSnapshotBundle {
        captured_at: "unix:1700000000".to_string(),
        source_url: Some("http://127.0.0.1:47821".to_string()),
        orchestrator: OrchestratorSnapshot {
            chat: Some(Chat {
                id: "chat_live".to_string(),
                title: "Orchestrator".to_string(),
                ..Chat::default()
            }),
            tasks: vec![
                OrchTask {
                    id: "t_run".to_string(),
                    ticket_number: 1,
                    title: "Running work".to_string(),
                    status: OrchTaskStatus::Running,
                    project_id: Some("proj_1".to_string()),
                    ..OrchTask::default()
                },
                OrchTask {
                    id: "t_merged".to_string(),
                    ticket_number: 2,
                    title: "Shipped PR".to_string(),
                    status: OrchTaskStatus::Completed,
                    merged_at: Some("2026-12-26T09:00:00Z".to_string()),
                    ..OrchTask::default()
                },
                OrchTask {
                    id: "t_failed".to_string(),
                    ticket_number: 3,
                    title: "Broken build".to_string(),
                    status: OrchTaskStatus::Failed,
                    ..OrchTask::default()
                },
            ],
            ..OrchestratorSnapshot::default()
        },
        projects: vec![Project {
            id: "proj_1".to_string(),
            name: "roger-rust".to_string(),
            path: "/tmp/roger-rust".to_string(),
            color: "#6366f1".to_string(),
            ..Project::default()
        }],
        compute: Some(ComputeSnapshot {
            cpu_pct: 42.4,
            gpu_pct: Some(15.2),
            ram_pct: 64.9,
            ram_used_gb: 31.1,
            ram_total_gb: 48.0,
            active_tasks: 1,
            max_concurrent_tasks: 6,
            caps_enabled: true,
            ..ComputeSnapshot::default()
        }),
        ..StateSnapshotBundle::default()
    };

    state.apply_bootstrap(bundle);
    assert_eq!(state.tasks.len(), 1);
    assert_eq!(state.history_tasks.len(), 1);
    assert_eq!(state.failed_tasks.len(), 1);
    assert_eq!(state.history_count, 1);
    assert_eq!(state.failed_count, 1);
    assert_eq!(state.perf_cpu_pct, 42);
    assert_eq!(state.perf_gpu_pct, Some(15));
    assert_eq!(state.perf_ram_pct, 65);
    assert_eq!(state.perf_slots_used, 1);
    assert_eq!(state.perf_slots_total, 6);
    assert_eq!(state.planet_names(), vec!["roger-rust"]);
    assert_eq!(
        state.project_name_for(Some("proj_1")).as_deref(),
        Some("roger-rust")
    );

    // Read-only guard blocks mutating actions in live mode without altering task list
    let eff = state.apply_action(UiAction::MergeTask("t_run".to_string()));
    assert!(eff.is_none());
    assert!(state
        .status_toast
        .as_deref()
        .unwrap_or_default()
        .contains("Read-only mode"));

    // Non-mutating lazy Inspector fetch is still allowed in read-only mode
    let fetch_eff = state.apply_action(UiAction::OpenInspector {
        task_id: "t_run".to_string(),
        tab: InspectorTab::Diff,
    });
    let diff = ApiCommand::Review(ReviewCommand::Diff {
        task_id: "t_run".to_string(),
    });
    assert!(fetch_eff
        .into_iter()
        .chain(state.take_effects())
        .any(|effect| effect == BackendEffect::Api(Box::new(diff.clone()))));
}

#[test]
fn snapshot_bundle_and_hot_view_projection_work() {
    let mut bundle = StateSnapshotBundle::default();
    bundle.task_diffs.insert(
        "t_a".to_string(),
        GitDiffResponse {
            available: true,
            raw_diff: "+big diff a".to_string(),
            ..GitDiffResponse::default()
        },
    );
    bundle.task_diffs.insert(
        "t_b".to_string(),
        GitDiffResponse {
            available: true,
            raw_diff: "+big diff b".to_string(),
            ..GitDiffResponse::default()
        },
    );
    let mut state = AppState::from_snapshot_bundle(bundle, "dev-state.json");
    assert!(state.connection.is_snapshot());
    assert!(state.read_only);
    assert_eq!(state.connection.mode_badge(true), "SNAPSHOT");

    state.inspector_task_id = Some("t_a".to_string());
    let projected = state.hot_view_projection();
    assert!(projected.task_diffs.contains_key("t_a"));
    assert!(!projected.task_diffs.contains_key("t_b"));

    let ro_client = BackendClient::new(DEFAULT_BACKEND_URL, None).with_read_only(true);
    assert!(ro_client.is_read_only());
}

#[test]
fn split_brain_running_task_stays_out_of_deck_cards_and_attention() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.tasks = vec![
        OrchTask {
            id: "otask_split_plan".to_string(),
            ticket_number: 21,
            title: "Split-brain plan".to_string(),
            status: OrchTaskStatus::Running,
            ..OrchTask::default()
        },
        OrchTask {
            id: "otask_split_dec".to_string(),
            ticket_number: 22,
            title: "Split-brain decision".to_string(),
            status: OrchTaskStatus::Testing,
            ..OrchTask::default()
        },
        OrchTask {
            id: "otask_real_plan".to_string(),
            ticket_number: 23,
            title: "Real waiting plan".to_string(),
            status: OrchTaskStatus::NeedsDecision,
            ..OrchTask::default()
        },
    ];
    state.decisions = vec![
        OrchDecision {
            id: "d_stale_plan".to_string(),
            task_id: "otask_split_plan".to_string(),
            kind: "plan".to_string(),
            status: "pending".to_string(),
            ..OrchDecision::default()
        },
        OrchDecision {
            id: "d_stale_dec".to_string(),
            task_id: "otask_split_dec".to_string(),
            kind: "decision".to_string(),
            status: "pending".to_string(),
            ..OrchDecision::default()
        },
        OrchDecision {
            id: "d_real_plan".to_string(),
            task_id: "otask_real_plan".to_string(),
            kind: "plan".to_string(),
            status: "pending".to_string(),
            ..OrchDecision::default()
        },
    ];

    let cards: Vec<(DeckCardKind, String)> = state
        .deck_cards()
        .into_iter()
        .map(|card| (card.kind, card.task_id))
        .collect();
    assert_eq!(
        cards,
        [
            (DeckCardKind::Plan, "otask_real_plan".to_string()),
            (DeckCardKind::Review, "otask_split_dec".to_string()),
        ]
    );
    assert_eq!(state.needs_attention_task_ids(), vec!["otask_real_plan"]);

    // New follow-up turn supersedes pending plan with outcome="revise".
    assert!(state.resolve_pending_decisions_for_new_turn("otask_real_plan", Some("Adjust step 2")));
    let resolved = state.decision_by_id("d_real_plan").unwrap();
    assert_eq!(resolved.status, "resolved");
    assert_eq!(resolved.outcome.as_deref(), Some("revise"));
    assert_eq!(resolved.answer.as_deref(), Some("Adjust step 2"));
    assert!(state
        .deck_cards()
        .iter()
        .all(|card| card.task_id != "otask_real_plan"));
}

#[test]
fn standalone_chat_archive_restore_discard_and_read_only_guard() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.standalone_chats = vec![
        OrchStandaloneChat {
            id: "sc_1".to_string(),
            title: "First".to_string(),
            status: OrchStandaloneChatStatus::Open,
            position: 0,
            ..OrchStandaloneChat::default()
        },
        OrchStandaloneChat {
            id: "sc_2".to_string(),
            title: "Second".to_string(),
            status: OrchStandaloneChatStatus::Open,
            position: 1,
            ..OrchStandaloneChat::default()
        },
    ];
    state.active_standalone_chat_id = Some("sc_2".to_string());

    let eff = state.apply_action(UiAction::ArchiveStandaloneChat("sc_2".to_string()));
    assert!(matches!(
        api(eff),
        ApiCommand::Chat(ChatCommand::PatchStandalone { .. })
    ));
    assert_eq!(state.active_standalone_chat_id.as_deref(), Some("sc_1"));
    assert_eq!(state.open_standalone_chats().len(), 1);
    assert_eq!(state.archived_standalone_chats().len(), 1);

    let eff_restore = state.apply_action(UiAction::RestoreStandaloneChat("sc_2".to_string()));
    assert!(matches!(
        api(eff_restore),
        ApiCommand::Chat(ChatCommand::PatchStandalone { .. })
    ));
    assert_eq!(state.active_standalone_chat_id.as_deref(), Some("sc_2"));
    assert_eq!(state.open_standalone_chats().len(), 2);
    assert!(state.archived_standalone_chats().is_empty());

    let eff_model = state.apply_action(UiAction::SetStandaloneChatModel {
        chat_id: "sc_2".to_string(),
        model_override: Some("claude::sonnet-high".to_string()),
    });
    assert!(matches!(
        api(eff_model),
        ApiCommand::Chat(ChatCommand::PatchStandalone { .. })
    ));
    assert_eq!(
        state
            .active_standalone_chat()
            .and_then(|c| c.model_override.as_deref()),
        Some("claude::sonnet-high")
    );

    let eff_discard = state.apply_action(UiAction::DiscardStandaloneChat("sc_2".to_string()));
    assert!(matches!(
        api(eff_discard),
        ApiCommand::Chat(ChatCommand::DiscardStandalone { .. })
    ));
    assert_eq!(state.standalone_chats.len(), 1);
    assert_eq!(state.active_standalone_chat_id.as_deref(), Some("sc_1"));

    // Read-only mode blocks mutations on standalone chats.
    state.read_only = true;
    assert!(state
        .apply_action(UiAction::ArchiveStandaloneChat("sc_1".to_string()))
        .is_none());
    assert_eq!(state.open_standalone_chats().len(), 1);
}

#[test]
fn repoless_launcher_and_cross_repo_handoff_preserve_null_project_and_source_links() {
    // Demo mode: strict project_id: None with no worktree/branch/project fallback
    let mut demo = AppState::demo();
    demo.chat = Some(Chat {
        id: "chat_demo".to_string(),
        project_id: Some("Pixel Fruit Shop".to_string()),
        ..Chat::default()
    });
    demo.apply_action(UiAction::SelectProject(Some(
        NO_REPO_PROJECT_ID.to_string(),
    )));
    demo.composer_text = "Compare metal vs wgpu".to_string();
    let before_len = demo.tasks.len();
    assert!(demo.apply_action(UiAction::SubmitComposer).is_none());
    assert_eq!(demo.tasks.len(), before_len + 1);
    let research = demo.tasks.last().unwrap().clone();
    assert!(research.project_id.is_none());
    assert!(research.branch.is_none());
    assert!(research.base_branch.is_none());
    assert!(research.worktree_path.is_none());
    assert_eq!(research.work_stage, "research");
    assert!(research.is_repoless());

    // Inspector refuses git-only tabs on repo-less threads
    demo.apply_action(UiAction::OpenInspector {
        task_id: research.id.clone(),
        tab: InspectorTab::Diff,
    });
    assert_eq!(demo.inspector_tab, InspectorTab::Activity);
    demo.apply_action(UiAction::SelectInspectorTab(InspectorTab::Impact));
    assert_eq!(demo.inspector_tab, InspectorTab::Activity);

    // Cross-repo Action in repo creates linked Plan task with source_task_ids
    demo.apply_action(UiAction::ActionTaskInRepo {
        source_task_id: research.id.clone(),
        project_id: "Pixel Fruit Shop".to_string(),
    });
    let handed_off = demo.tasks.last().unwrap();
    assert_eq!(handed_off.project_id.as_deref(), Some("Pixel Fruit Shop"));
    assert_eq!(handed_off.work_stage, "plan");
    assert_eq!(handed_off.source_task_ids, vec![research.id.clone()]);
    assert_eq!(
        demo.format_source_thread_ref(&research.id),
        research.work_key.clone().unwrap()
    );

    // Live mode: launcher prefixes [Repo-less research: omit project_id]
    let mut live = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    live.chat = Some(Chat {
        id: "chat_live".to_string(),
        project_id: Some("proj_1".to_string()),
        ..Chat::default()
    });
    live.projects = vec![
        Project {
            id: "proj_1".to_string(),
            name: "roger".to_string(),
            ticket_prefix: "RGR".to_string(),
            ..Project::default()
        },
        Project {
            id: "proj_2".to_string(),
            name: "roger-rust".to_string(),
            ticket_prefix: "RR".to_string(),
            ..Project::default()
        },
    ];
    live.tasks = vec![OrchTask {
        id: "otask_src".to_string(),
        ticket_number: 7,
        title: "Audit cross-repo sync".to_string(),
        status: OrchTaskStatus::Completed,
        project_id: None,
        work_stage: "research".to_string(),
        suggested_actions: vec![roger_protocol::OrchSuggestedAction {
            id: "act_1".to_string(),
            label: "Port to roger-rust".to_string(),
            prompt: "Implement parity".to_string(),
            kind: "plan".to_string(),
            project_id: Some("proj_2".to_string()),
            ..roger_protocol::OrchSuggestedAction::default()
        }],
        ..OrchTask::default()
    }];
    live.apply_action(UiAction::SelectProject(Some(
        NO_REPO_PROJECT_ID.to_string(),
    )));
    live.composer_text = "Survey native UI crates".to_string();
    match live.apply_action(UiAction::SubmitComposer) {
        Some(BackendEffect::Stream(stream)) => {
            let StreamCommand::Orchestrator { body, .. } = *stream else {
                panic!("expected a message to Roger");
            };
            assert_eq!(
                body.content,
                "[Repo-less research: omit project_id]\nSurvey native UI crates"
            );
        }
        other => panic!("expected a streamed message, got {other:?}"),
    }

    let spawned = |effect: Option<BackendEffect>| -> Vec<(String, SpawnFollowupTaskBody)> {
        let commands = match effect {
            Some(BackendEffect::Batch(commands)) => commands,
            other => vec![api(other)],
        };
        commands
            .into_iter()
            .map(|command| match command {
                ApiCommand::Task(TaskCommand::SpawnFollowup { task_id, body }) => (task_id, body),
                other => panic!("expected a follow-up thread, got {other:?}"),
            })
            .collect()
    };

    // Live StartAuditThreads respects action.project_id and sends source_task_ids
    live.apply_action(UiAction::ToggleAuditSuggestion("act_1".to_string()));
    let bodies = spawned(live.apply_action(UiAction::StartAuditThreads));
    assert_eq!(bodies.len(), 1);
    let (source, body) = &bodies[0];
    assert_eq!(source, "otask_src");
    assert_eq!(body.project_id, Some(Some("proj_2".to_string())));
    assert_eq!(body.source_task_ids, vec!["otask_src".to_string()]);
    assert!(body.start_in_plan_mode);

    // Live StartAuditThreads with explicit No repo override emits Some(None) -> JSON null
    live.apply_action(UiAction::SelectAuditTargetProject(None));
    live.apply_action(UiAction::ToggleAuditSuggestion("act_1".to_string()));
    let bodies = spawned(live.apply_action(UiAction::StartAuditThreads));
    assert_eq!(bodies[0].1.project_id, Some(None));

    // Live ActionTaskInRepo emits explicit target project_id + source_task_ids
    let bodies = spawned(live.apply_action(UiAction::ActionTaskInRepo {
        source_task_id: "otask_src".to_string(),
        project_id: "proj_2".to_string(),
    }));
    assert_eq!(bodies.len(), 1);
    let (source, body) = &bodies[0];
    assert_eq!(source, "otask_src");
    assert_eq!(body.project_id, Some(Some("proj_2".to_string())));
    assert_eq!(body.source_task_ids, vec!["otask_src".to_string()]);
    assert!(body.start_in_plan_mode);

    // Live OpenInspector on repo-less task must NOT request Diff
    let effect = live.apply_action(UiAction::OpenInspector {
        task_id: "otask_src".to_string(),
        tab: InspectorTab::Diff,
    });
    let loads: Vec<ApiCommand> = effect
        .into_iter()
        .chain(live.take_effects())
        .map(|effect| api(Some(effect)))
        .collect();
    assert!(loads
        .iter()
        .any(|load| matches!(load, ApiCommand::Task(TaskCommand::Detail { task_id }) if task_id == "otask_src")));
    assert!(!loads
        .iter()
        .any(|load| matches!(load, ApiCommand::Review(ReviewCommand::Diff { .. }))));
    assert_eq!(live.inspector_tab, InspectorTab::Activity);
}

#[test]
fn reload_dev_backend_failure_sets_error_toast_with_autofix_disabled() {
    let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
    let build_error =
        "error[E0599]: no variant, associated function, or constant named `SiteShowcase` found for enum `SceneLayout` in the current scope";
    let error_status = DevBackendStatus {
        enabled: true,
        state: DevBackendState::Error,
        changed_files: vec!["src/creator/video/mod.rs".to_string()],
        error: Some(build_error.to_string()),
        ..Default::default()
    };
    state.dev_backend_status = DevBackendStatus {
        enabled: true,
        state: DevBackendState::Stale,
        changed_files: vec!["src/creator/video/mod.rs".to_string()],
        error: None,
        ..Default::default()
    };

    let eff = state.apply_action(UiAction::ReloadDevBackend);
    assert!(matches!(eff, Some(BackendEffect::ReloadDevBackend)));
    assert_eq!(state.dev_backend_status.state, DevBackendState::Building);
    // Busy state ignores duplicate click attempts.
    assert!(state.apply_action(UiAction::ReloadDevBackend).is_none());

    state.apply_dev_backend_reload_result(
        false,
        Some(build_error.to_string()),
        0,
        Some(error_status.clone()),
    );
    assert_eq!(state.dev_backend_status, error_status);
    assert_eq!(state.status_toast.as_deref(), Some(build_error));
    assert_eq!(state.status_toast_variant, ToastVariant::Error);
    assert!(!state.status_toast_auto_fix);
    assert!(!state.should_auto_fix_toast());

    // Fallback message when error string is missing.
    state.apply_dev_backend_reload_result(false, None, 0, None);
    assert_eq!(state.status_toast.as_deref(), Some("Backend build failed"));
    assert!(!state.should_auto_fix_toast());

    state.dev_backend_status.target = DevBuildTarget::App;
    state.dev_backend_status.state = DevBackendState::Stale;
    assert!(state.apply_action(UiAction::ReloadDevBackend).is_some());
    assert_eq!(state.dev_backend_status.state, DevBackendState::Reloading);

    // Success toast formats resumed thread count.
    state.apply_dev_backend_reload_result(
        true,
        None,
        1,
        Some(DevBackendStatus {
            enabled: true,
            state: DevBackendState::Clean,
            ..Default::default()
        }),
    );
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Backend reloaded — continuing 1 thread")
    );
    assert_eq!(state.status_toast_variant, ToastVariant::Success);
    assert!(!state.should_auto_fix_toast());

    // Regular error toast keeps auto-fix enabled.
    state.set_error_toast("unexpected crash");
    assert!(state.should_auto_fix_toast());

    // Info toast clears error variant and restores default auto-fix flag.
    state.apply_action(UiAction::ShowToast("Done".to_string()));
    assert_eq!(state.status_toast_variant, ToastVariant::Info);
    assert!(state.status_toast_auto_fix);
    assert!(!state.should_auto_fix_toast());
}

#[test]
fn live_ws_orch_events_mutate_state_using_roger_wire_shapes() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.tasks.push(OrchTask {
        id: "otask_ws_1".to_string(),
        title: "Wire parity".to_string(),
        status: OrchTaskStatus::Running,
        merge_in_progress: true,
        ..OrchTask::default()
    });
    state.pending_permissions.push(PermissionRequestEvent {
        id: "perm_live".to_string(),
        title: "Run tests".to_string(),
        ..PermissionRequestEvent::default()
    });
    state.pending_approvals.push(ApprovalRequestRecord {
        id: "appr_live".to_string(),
        summary: "Push tag".to_string(),
        ..ApprovalRequestRecord::default()
    });

    let events = [
        r#"{"type":"orchestrator:event","payload":{"kind":"standalone_chat_updated","side_chat":{"id":"sc_ws","scope":"standalone","title":"Side thread","status":"open","position":0}}}"#,
        r#"{"type":"orchestrator:event","payload":{"kind":"task_activity_summary_updated","summary":{"task_id":"otask_ws_1","headline":"Checking parity","current_focus":"Auditing WS events","source":"helium","fingerprint":"f1","message_count":2,"tool_call_count":3,"updated_at":"2026-12-26T15:00:00Z"}}}"#,
        r#"{"type":"orchestrator:event","payload":{"kind":"permission_resolved","task_id":"otask_ws_1","permission_id":"perm_live","outcome":"allow_once"}}"#,
        r#"{"type":"orchestrator:event","payload":{"kind":"approval_resolved","task_id":"otask_ws_1","approval":{"id":"appr_live","status":"approved","summary":"Push tag"}}}"#,
        r#"{"type":"orchestrator:event","payload":{"kind":"task_merge_blocked","task_id":"otask_ws_1","title":"Wire parity","error":"Dirty main branch","blocker":{"code":"dirty_primary","summary":"Dirty"}}}"#,
    ];

    let [before_merge @ .., merge_blocked] =
        events.map(|raw| serde_json::from_str::<ServerEvent>(raw).unwrap());
    for event in before_merge {
        state.apply_server_event(event);
    }

    assert_eq!(state.standalone_chats.len(), 1);
    assert_eq!(state.standalone_chats[0].id, "sc_ws");
    assert_eq!(
        state.live_activity.get("otask_ws_1").map(String::as_str),
        Some("Auditing WS events")
    );
    assert_eq!(
        state
            .task_by_id("otask_ws_1")
            .unwrap()
            .current_activity
            .as_deref(),
        Some("Auditing WS events")
    );
    assert!(state.pending_permissions.is_empty());
    assert!(state.pending_approvals.is_empty());

    state.apply_server_event(merge_blocked);
    assert!(!state.task_by_id("otask_ws_1").unwrap().merge_in_progress);
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Couldn’t merge “Wire parity”: Uncommitted changes on primary checkout")
    );
    assert_eq!(state.status_toast_variant, ToastVariant::Error);
}
