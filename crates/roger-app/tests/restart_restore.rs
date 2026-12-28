#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ArtifactViewMode, CanvasMode, DocMode, InspectorTab, ResolvedTokens, Size, TextInputTarget,
    TextMeasurer, ViewMode,
};
use roger_kit::{Interaction, KitSnapshot};
use roger_protocol::*;
use roger_state::features::cards::DecisionDraft;
use roger_state::features::inspector::OpenFile;
use roger_state::features::shell::RestartState;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::json;

fn renderer() -> impl ViewRenderer {
    FnViewRenderer::new(
        |state: &AppState,
         tokens: &ResolvedTokens,
         viewport: Size,
         mode: ViewMode,
         time: f32,
         ui: &Interaction,
         fonts: &dyn TextMeasurer| {
            Ok(roger_views::render_view_with(
                state, tokens, viewport, mode, time, ui, 1, fonts,
            ))
        },
    )
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn live_bundle() -> StateSnapshotBundle {
    let demo = AppState::demo();
    StateSnapshotBundle {
        projects: demo.projects,
        orchestrator: OrchestratorSnapshot {
            chat: demo.chat,
            tasks: demo.tasks,
            decisions: demo.decisions,
            artifacts: demo.artifacts,
            standalone_chats: demo.standalone_chats,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn dev_restart_waits_for_bootstrap_and_restores_exact_spot_headlessly() {
    let bundle = live_bundle();
    let mut source = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    source.connection = ConnectionStatus::Connected;
    source.apply_bootstrap(bundle.clone());
    assert!(source.is_loaded());

    let deck_cards = source.deck_cards();
    assert!(deck_cards.len() >= 2);
    let target_card = deck_cards[1].clone();
    let target_task_id = target_card.task_id.clone();
    let target_artifact_id = source
        .artifacts
        .first()
        .map(|a| a.id.clone())
        .unwrap_or_else(|| "art_plan_1".to_string());

    source.canvas_mode = CanvasMode::Cards;
    source.selected_deck_index = 1;
    source.selected_task_id = Some(target_task_id.clone());
    source.plan_step = 2;
    source.decision_discuss_open = true;
    source.composer_text = "keep this launcher draft".to_string();
    source.discuss_input_text = "keep this decision chat draft".to_string();
    source.features.cards.drafts.insert(
        target_card.id.clone(),
        DecisionDraft {
            note: "card note with quote".to_string(),
            quotes: vec![OrchPlanQuote {
                label: "Design".to_string(),
                text: "quoted spec line".to_string(),
                section_heading: Some("Design".to_string()),
            }],
            ..Default::default()
        },
    );
    source.features.chats.active_plan_side_chat.insert(
        target_card.id.clone(),
        "psc_restore_1".to_string(),
    );
    source.features.chats.active_artifact_side_chat.insert(
        target_artifact_id.clone(),
        "asc_restore_1".to_string(),
    );
    source.features.artifacts.documents.quotes.insert(
        "asc_restore_1".to_string(),
        vec![OrchSideChatQuote {
            id: "sq_1".to_string(),
            kind: "text".to_string(),
            label: "Design".to_string(),
            text: Some("quoted artifact passage".to_string()),
            section_heading: Some("Design".to_string()),
            ..Default::default()
        }],
    );
    source.inspector_task_id = Some(target_task_id.clone());
    source.inspector_tab = InspectorTab::Artifacts;
    source.features.artifacts.open = Some(target_artifact_id.clone());
    source.artifact_view_mode = ArtifactViewMode::SplitEdit;
    source.features.artifacts.zoom = Some(125);
    source.features.inspector.open_file = Some(OpenFile {
        task_id: Some(target_task_id.clone()),
        chat_id: None,
        path: "crates/roger-app/src/main.rs".to_string(),
        line: Some(10),
        line_end: Some(25),
        file: None,
    });
    source.active_input = TextInputTarget::Inspector;
    source.features.inspector.drafts.insert(
        target_task_id.clone(),
        "follow-up draft in inspector".to_string(),
    );

    let mut before_app = harness(source);
    before_app
        .run_script_json(
            &json!([
                { "op": "click", "test_id": "inspector-input" }
            ])
            .to_string(),
        )
        .unwrap();
    let kit_snap = before_app.ui().capture_snapshot();
    let restart_snap = before_app.state_mut().restart_state();

    let raw_state = serde_json::to_string(&restart_snap).unwrap();
    let raw_kit = serde_json::to_string(&kit_snap).unwrap();
    let parsed_state: RestartState = serde_json::from_str(&raw_state).unwrap();
    let parsed_kit: KitSnapshot = serde_json::from_str(&raw_kit).unwrap();

    let mut after_state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    after_state.connection = ConnectionStatus::Connected;
    after_state.restore_unsent(&parsed_state);

    after_state.chat = bundle.orchestrator.chat.clone();
    assert!(!after_state.is_loaded());

    after_state.apply_bootstrap(bundle.clone());
    assert!(after_state.is_loaded());

    after_state.restore_screen(&parsed_state);
    let effects = after_state.take_effects();

    assert_eq!(after_state.canvas_mode, CanvasMode::Cards);
    assert_eq!(after_state.selected_deck_index, 1);
    assert_eq!(
        after_state.selected_task_id.as_deref(),
        Some(target_task_id.as_str())
    );
    assert_eq!(after_state.plan_step, 2);
    assert!(after_state.decision_discuss_open);
    assert_eq!(after_state.composer_text, "keep this launcher draft");
    assert_eq!(
        after_state.discuss_input_text,
        "keep this decision chat draft"
    );
    assert_eq!(
        after_state.inspector_task_id.as_deref(),
        Some(target_task_id.as_str())
    );
    assert_eq!(after_state.inspector_tab, InspectorTab::Artifacts);
    assert_eq!(
        after_state.features.artifacts.open.as_deref(),
        Some(target_artifact_id.as_str())
    );
    assert_eq!(after_state.artifact_view_mode, ArtifactViewMode::SplitEdit);
    assert_eq!(after_state.features.artifacts.zoom, Some(125));
    assert_eq!(
        after_state
            .features
            .chats
            .active_plan_side_chat
            .get(&target_card.id)
            .map(String::as_str),
        Some("psc_restore_1")
    );
    assert_eq!(
        after_state
            .features
            .chats
            .active_artifact_side_chat
            .get(&target_artifact_id)
            .map(String::as_str),
        Some("asc_restore_1")
    );
    assert_eq!(
        after_state
            .features
            .cards
            .drafts
            .get(&target_card.id)
            .map(|d| d.quotes.len()),
        Some(1)
    );
    assert_eq!(
        after_state
            .features
            .artifacts
            .documents
            .quotes
            .get("asc_restore_1")
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        after_state.inspector_input_text,
        "follow-up draft in inspector"
    );
    assert!(after_state.features.inspector.open_file.is_some());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        BackendEffect::Api(cmd) if matches!(cmd.as_ref(), ApiCommand::Review(ReviewCommand::ReadFile { .. }))
    )));

    after_state.apply_snapshot(bundle.orchestrator);
    assert_eq!(after_state.selected_deck_index, 1);

    let mut after_app = harness(after_state);
    after_app.render_frame().unwrap();
    after_app.ui_mut().restore_focus(&parsed_kit);
    let _ = after_app.ui_mut().apply_scroll_snapshot(&parsed_kit);
    let _ = after_app.ui_mut().apply_caret_snapshot(&parsed_kit);
    after_app.state_mut().restore_scroll(&parsed_state);
    after_app.render_frame().unwrap();
    assert_eq!(
        after_app.focus().focused_test_id,
        parsed_kit.focused_test_id
    );
}

#[test]
fn dev_restart_restores_orbit_mode_and_standalone_artifact_side_chat_state() {
    let mut source = AppState::demo();
    source.canvas_mode = CanvasMode::Orbit25;
    source.orbit_focused_planet = Some(1);
    source.inspector_task_id = None;
    let artifact_id = source
        .artifacts
        .first()
        .map(|a| a.id.clone())
        .unwrap_or_else(|| "art_1".to_string());
    source.features.artifacts.open = Some(artifact_id.clone());
    let _ = source.apply_action(
        roger_core::ArtifactsAction::Document(roger_core::DocumentAction::SetMode {
            artifact_id: artifact_id.clone(),
            mode: DocMode::Split,
        })
        .into(),
    );
    let _ = source.apply_action(
        roger_core::ArtifactsAction::Document(roger_core::DocumentAction::SelectSideChat {
            artifact_id: artifact_id.clone(),
            chat_id: "asc_open_42".to_string(),
        })
        .into(),
    );

    let snapshot = source.restart_state();
    let raw = serde_json::to_string(&snapshot).unwrap();
    let parsed: RestartState = serde_json::from_str(&raw).unwrap();

    let mut restored = AppState::demo();
    restored.canvas_mode = CanvasMode::Cards;
    restored.orbit_focused_planet = None;
    restored.restore_unsent(&parsed);
    restored.restore_screen(&parsed);

    assert_eq!(restored.canvas_mode, CanvasMode::Orbit25);
    assert_eq!(restored.orbit_focused_planet, Some(1));
    assert_eq!(
        restored.features.artifacts.open.as_deref(),
        Some(artifact_id.as_str())
    );
    assert_eq!(
        restored.features.artifacts.documents.mode(&artifact_id),
        DocMode::Split
    );
    assert_eq!(
        restored
            .features
            .chats
            .active_artifact_side_chat
            .get(&artifact_id)
            .map(String::as_str),
        Some("asc_open_42")
    );
}
