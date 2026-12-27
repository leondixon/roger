#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    AppUpdateState, AppUpdateStatus, NativeEvent, ResolvedTokens, Size, TextMeasurer, UiAction,
    ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::features::shell::QuickMessage;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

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

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ..Default::default()
    }];
    state.chat = Some(Chat {
        id: "chat_main".into(),
        ..Default::default()
    });
    state
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shots(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    let Ok(folder) = std::env::var("ROGER_SHOTS") else {
        return;
    };
    for theme in ["Dark", "Light"] {
        let path = format!("{folder}/{name}-{}.png", theme.to_lowercase());
        run(
            app,
            json!([{ "op": "set_theme", "theme": theme }, { "op": "shot", "path": path }]),
        );
    }
}

#[test]
fn quick_entry_keeps_its_text_until_the_message_is_taken() {
    let mut state = live();
    state.view_mode = ViewMode::QuickEntry;
    let mut app = harness(state);
    app.set_viewport(Size::new(600.0, 172.0));
    shots(&mut app, "quick-empty");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-input" },
            { "op": "type_text", "text": "Fix the footer" },
            { "op": "press_key", "key": "shift+enter" },
            { "op": "type_text", "text": "and the header" },
            { "op": "click", "test_id": "quick-entry-repo" },
            { "op": "assert_node", "test_id": "quick-entry-repo-auto", "checked": true },
        ]),
    );
    shots(&mut app, "quick-repositories");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "escape" },
            { "op": "assert_absent", "test_id": "quick-entry-repos" },
            { "op": "click", "test_id": "quick-entry-repo" },
            { "op": "click", "test_id": "quick-entry-repo-p1" },
            { "op": "assert_node", "test_id": "quick-entry-repo", "label_contains": "Orchard" },
            { "op": "click", "test_id": "launcher-input" },
            { "op": "press_key", "key": "enter" },
            { "op": "assert_node", "test_id": "launcher-send", "label_contains": "Sending…" },
        ]),
    );
    shots(&mut app, "quick-sending");
    assert_eq!(
        app.state_mut().take_quick_submission(),
        Some(QuickMessage {
            text: "Fix the footer\nand the header".into(),
            project: Some("p1".into()),
        })
    );
    app.state_mut()
        .finish_quick_send(Err("Not sent: Roger isn't connected yet".into()));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "quick-entry-error", "label_contains": "isn't connected" },
            { "op": "assert_node", "test_id": "launcher-input", "value_contains": "and the header" },
            { "op": "assert_node", "test_id": "launcher-send", "label_contains": "Send message" },
        ]),
    );
    shots(&mut app, "quick-error");
}

fn asked_about_orchard() -> AppState {
    let mut state = live();
    state.apply_action(UiAction::SelectProject(Some("p1".into())));
    let check = ApiCommand::from(McpCommand::CheckTrust {
        chat_id: None,
        project_id: Some("p1".into()),
    });
    let folder = WorkspaceTrust {
        root: "/repos/orchard".into(),
        trusted: None,
        servers: vec!["postgres".into(), "browser".into()],
    };
    state.apply_response(
        &check,
        ApiResponse::Mcp(McpReply::CheckTrust(Box::new(folder))),
    );
    state
}

#[test]
fn a_workspace_is_trusted_only_by_pressing_trust() {
    let mut app = harness(asked_about_orchard());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workspace-trust", "label_contains": "Trust orchard?" },
            {
                "op": "assert_node",
                "test_id": "workspace-trust-body",
                "label_contains": "declares 2 MCP servers that agents will run on your machine: postgres, browser."
            },
            { "op": "press_key", "key": "enter" },
            { "op": "press_key", "key": "escape" },
            { "op": "click", "test_id": "workspace-trust-body" },
        ]),
    );
    assert_eq!(app.state().features.shell.trust.saving, None);
    shots(&mut app, "trust-asking");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "workspace-trust-allow" }]),
    );
    assert_eq!(app.state().features.shell.trust.saving, Some(true));
    let save = ApiCommand::from(McpCommand::SetWorkspaceTrust {
        root: "/repos/orchard".into(),
        trusted: Some(true),
    });
    app.state_mut()
        .apply_failure(&save, &roger_state::client::ApiError::local("disk is full"));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "workspace-trust-error", "label_contains": "disk is full" }]),
    );
    shots(&mut app, "trust-failed");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "workspace-trust-deny" }]),
    );
    assert_eq!(app.state().features.shell.trust.saving, Some(false));
}

fn update(state: AppUpdateState, progress: f64, error: Option<&str>) -> NativeEvent {
    NativeEvent::AppUpdate(AppUpdateStatus {
        enabled: true,
        state,
        latest_version: Some("9.1.0".into()),
        progress,
        error: error.map(str::to_string),
        ..Default::default()
    })
}

#[test]
fn the_update_pills_show_progress_failure_and_what_is_outdated() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "app-update-pill" },
            { "op": "assert_absent", "test_id": "agent-update-pill" },
        ]),
    );
    app.state_mut()
        .apply_native_event(update(AppUpdateState::Downloading, 0.4, None));
    app.state_mut().features.settings.agent_updates = Some(AgentUpdatesStatusResponse {
        agents: vec![AgentUpdateInfo {
            id: "claude".into(),
            name: "Claude Code".into(),
            attached: true,
            update_available: true,
            ..Default::default()
        }],
        ..Default::default()
    });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "app-update-pill", "label_contains": "Downloading 40%" },
            { "op": "assert_node", "test_id": "agent-update-pill" },
        ]),
    );
    shots(&mut app, "pills-downloading");
    app.state_mut().apply_native_event(update(
        AppUpdateState::Available,
        0.0,
        Some("The connection was lost."),
    ));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "app-update-pill", "label_contains": "Update failed. The connection was lost." },
            { "op": "click", "test_id": "agent-update-pill" },
            { "op": "assert_node", "test_id": "agent-update-pill", "label_contains": "Updating" },
        ]),
    );
    assert!(app.state().is_updating_agents());
    shots(&mut app, "pills-failed-updating");
}
