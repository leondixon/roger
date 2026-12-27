#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ResolvedTokens, Role, SettingsAction, SettingsSection, SetupStep, Size, TextMeasurer,
    UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::approvals::{ApprovalRule, ApprovalScope};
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
    state.apply_response(
        &ApiCommand::from(SettingsCommand::Get {}),
        ApiResponse::Settings(SettingsReply::Get(Box::default())),
    );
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

fn clicked(app: &mut TestHarness<impl ViewRenderer>, id: &str) -> UiAction {
    app.click_test_id(id)
        .unwrap()
        .unwrap_or_else(|| panic!("{id} did nothing"))
}

fn sends(command: SettingsCommand) -> UiAction {
    UiAction::Run(Box::new(ApiCommand::from(command)))
}

fn assert_no_demo_data(app: &mut TestHarness<impl ViewRenderer>) {
    let tree = app.dump_tree().unwrap();
    for demo in ["FRUIT-", "cart.js", "Pixel Fruit"] {
        assert!(!tree.contains(demo), "{demo} in {tree}");
    }
}

fn engine(id: &str, name: &str, state: SetupEngineState) -> SetupEngine {
    SetupEngine {
        id: id.into(),
        name: name.into(),
        builtin: true,
        state,
        action_tool_id: Some(id.into()),
        ..Default::default()
    }
}

fn setup_status(engines: Vec<SetupEngine>) -> SetupStatus {
    SetupStatus {
        ready: false,
        homebrew: true,
        engines,
        ..Default::default()
    }
}

#[test]
fn setup_installs_and_signs_in_and_shows_what_the_backend_answers() {
    let mut state = live();
    state.apply_action(UiAction::OpenSetup(SetupStep::Engines));
    let mut claude = engine("claude", "Claude Code", SetupEngineState::NotInstalled);
    claude.install = Some(SetupInstallAction::Auto {
        label: "Install with the official script".into(),
    });
    let mut gemini = engine("agy", "Gemini", SetupEngineState::NeedsSignIn);
    gemini.can_sign_in = true;
    let status = ApiCommand::from(SettingsCommand::SetupStatus { refresh: true });
    state.apply_response(
        &status,
        ApiResponse::Settings(SettingsReply::SetupStatus(Box::new(setup_status(vec![
            claude.clone(),
            gemini.clone(),
        ])))),
    );
    let mut app = harness(state);
    shots(&mut app, "setup-not-ready");
    assert_no_demo_data(&mut app);

    let install = SettingsCommand::InstallTool {
        id: "claude".into(),
    };
    assert_eq!(
        clicked(&mut app, "setup-engine-claude-install"),
        sends(install.clone())
    );
    claude.installing = true;
    app.state_mut().apply_response(
        &ApiCommand::from(install.clone()),
        ApiResponse::Settings(SettingsReply::InstallTool(Box::new(setup_status(vec![
            claude.clone(),
            gemini.clone(),
        ])))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "setup-engine-claude-status", "label_contains": "Installing" }
        ]),
    );

    claude.installing = false;
    claude.last_error = Some("The installer exited with code 1".into());
    app.state_mut().apply_response(
        &status,
        ApiResponse::Settings(SettingsReply::SetupStatus(Box::new(setup_status(vec![
            claude, gemini,
        ])))),
    );
    assert!(app
        .dump_tree()
        .unwrap()
        .contains("The installer exited with code 1"));
    shots(&mut app, "setup-install-failed");

    let sign_in = SettingsCommand::SignInTool { id: "agy".into() };
    assert_eq!(
        clicked(&mut app, "setup-engine-agy-sign-in"),
        sends(sign_in.clone())
    );
    app.state_mut().apply_response(
        &ApiCommand::from(sign_in),
        ApiResponse::Settings(SettingsReply::SignInTool(Default::default())),
    );
    assert_eq!(
        app.state().status_toast.as_deref(),
        Some("Finish signing in in the Terminal window that opened.")
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "setup-choose-models" }]),
    );
}

fn seeded() -> AppState {
    let mut state = live();
    state.agents = vec![AgentStatusView {
        id: "ledgerbot".into(),
        name: "Ledger Bot".into(),
        transport: "acp".into(),
        command: "/usr/local/bin/ledgerbot".into(),
        enabled: true,
        ..Default::default()
    }];
    state.mcp_servers = vec![McpServerConfig {
        id: "docs".into(),
        name: "Docs Search".into(),
        transport: "stdio".into(),
        command: "docs-mcp".into(),
        enabled: true,
        ..Default::default()
    }];
    state.workers = vec![WorkerNodeView {
        id: "studio".into(),
        name: "Studio Mac".into(),
        tailscale_url: "http://studio:4820".into(),
        enabled: true,
        ..Default::default()
    }];
    state.prefs.approvals = vec![ApprovalRule {
        id: "rule-1".into(),
        project_id: "p1".into(),
        project_name: "Ledger".into(),
        tool_key: "shell:cargo test".into(),
        label: "Run cargo test".into(),
        scope: ApprovalScope::Always,
        created_at: "2026-12-19T09:00:00Z".into(),
    }];
    state
}

fn open_at(state: &mut AppState, section: SettingsSection) {
    state.apply_action(UiAction::OpenSettings(section));
}

#[test]
fn every_section_renders_the_live_data_and_search_finds_rows() {
    let mut state = seeded();
    open_at(&mut state, SettingsSection::General);
    let mut app = harness(state);
    for section in SettingsSection::ALL {
        let tab = format!("settings-nav-{}", section.id());
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": tab },
                { "op": "assert_node", "test_id": tab, "selected": true }
            ]),
        );
        assert_eq!(app.state().settings_section, section);
        assert_no_demo_data(&mut app);
        shots(&mut app, &format!("settings-{}", section.id()));
    }
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "settings-search" },
            { "op": "type_text", "text": "compute caps" },
            { "op": "assert_node", "test_id": "compute-card" }
        ]),
    );
    shots(&mut app, "settings-search");
    run(
        &mut app,
        json!([
            { "op": "type_text", "text": " zzqx" },
            { "op": "assert_node", "test_id": "settings-no-match" }
        ]),
    );
    shots(&mut app, "settings-search-empty");
}

#[test]
fn a_removal_asks_first_and_names_the_item_it_removes() {
    let mut state = seeded();
    open_at(&mut state, SettingsSection::Agents);
    let mut app = harness(state);
    let cases = [
        (
            SettingsSection::Agents,
            "agent-delete-ledgerbot",
            "agent-confirm-ledgerbot",
            SettingsAction::DeleteAgent("ledgerbot".into()),
        ),
        (
            SettingsSection::McpServers,
            "mcp-delete-docs",
            "mcp-confirm-docs",
            SettingsAction::DeleteMcp("docs".into()),
        ),
        (
            SettingsSection::Workers,
            "worker-delete-studio",
            "worker-confirm-studio",
            SettingsAction::DeleteWorker("studio".into()),
        ),
    ];
    for (section, button, bar, removal) in cases {
        open_at(app.state_mut(), section);
        let asked = clicked(&mut app, button);
        assert_ne!(asked, UiAction::from(removal.clone()));
        let frame = app.render_frame().unwrap();
        let confirm = frame.ui_tree.find_by_test_id(bar).unwrap();
        assert_eq!(confirm.role, Role::Dialog);
        assert!(
            !frame
                .ui_tree
                .nodes
                .iter()
                .any(|node| node.role == Role::Alert),
            "settings removal confirmation `{bar}` must not render as an alert"
        );
        shots(&mut app, bar);
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": format!("{bar}-cancel") },
                { "op": "assert_absent", "test_id": format!("{bar}-confirm") }
            ]),
        );
        clicked(&mut app, button);
        assert_eq!(
            clicked(&mut app, &format!("{bar}-confirm")),
            UiAction::from(removal)
        );
    }

    open_at(app.state_mut(), SettingsSection::Approvals);
    assert_eq!(
        clicked(&mut app, "approval-revoke-rule-1"),
        UiAction::from(SettingsAction::RevokeApproval("rule-1".into()))
    );
    assert!(app.state().prefs.approvals.is_empty());
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "approvals-empty" }]),
    );
    shots(&mut app, "approvals-empty");
}

#[test]
fn secrets_are_typed_without_reaching_the_accessibility_tree() {
    let mut state = seeded();
    open_at(&mut state, SettingsSection::Integrations);
    let mut app = harness(state);
    let secrets = [
        (
            SettingsSection::Integrations,
            "settings-field-linear-key",
            "lin_api_hunter2",
        ),
        (
            SettingsSection::Integrations,
            "settings-field-slack-token",
            "xoxp-hunter3",
        ),
        (
            SettingsSection::McpServers,
            "settings-field-mcp-env",
            "TOKEN=hunter4",
        ),
        (
            SettingsSection::Workers,
            "settings-field-worker-token",
            "hunter5",
        ),
        (
            SettingsSection::Workers,
            "settings-field-hub-token",
            "hunter7",
        ),
    ];
    for (section, field, secret) in secrets {
        open_at(app.state_mut(), section);
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": field },
                { "op": "type_text", "text": secret }
            ]),
        );
        assert_eq!(app.state().field_text(field), secret);
        let tree = app.dump_tree().unwrap();
        assert!(!tree.contains("hunter"), "{tree}");
    }
    open_at(app.state_mut(), SettingsSection::Integrations);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "settings-field-linear-key" },
            { "op": "type_text", "text": "lin_api_hunter6" },
            { "op": "click", "test_id": "reveal-linear-key" }
        ]),
    );
    shots(&mut app, "integrations-revealed");
    let tree = app.dump_tree().unwrap();
    assert!(!tree.contains("hunter"), "{tree}");
}

#[test]
fn a_shortcut_is_recorded_from_the_keyboard() {
    let mut state = live();
    state.prefs_writable = true;
    open_at(&mut state, SettingsSection::Shortcuts);
    let mut app = harness(state);
    shots(&mut app, "shortcuts-empty");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "shortcut-add" },
            { "op": "assert_focus", "test_id": "shortcut-new-keys" },
            { "op": "press_key", "key": "cmd+k" }
        ]),
    );
    assert!(app.state().is_recording_shortcut());
    assert!(app
        .dump_tree()
        .unwrap()
        .contains("is already used by Search & commands."));
    shots(&mut app, "shortcuts-conflict");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "cmd+shift+u" },
            { "op": "click", "test_id": "shortcut-save" },
            { "op": "assert_absent", "test_id": "shortcut-new" }
        ]),
    );
    assert_eq!(app.state().prefs.shortcuts.len(), 1);
}

#[test]
fn the_models_button_opens_the_models_once_an_engine_is_ready() {
    let mut state = live();
    let mut claude = engine("claude", "Claude Code", SetupEngineState::Ready);
    claude.models = vec![ProviderModelOption {
        id: "sonnet".into(),
        name: "Sonnet".into(),
        ..Default::default()
    }];
    claude.default_model = "sonnet".into();
    state.apply_response(
        &ApiCommand::from(SettingsCommand::SetupStatus { refresh: true }),
        ApiResponse::Settings(SettingsReply::SetupStatus(Box::new(SetupStatus {
            ready: true,
            engines: vec![claude],
            ..Default::default()
        }))),
    );
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "open-models-btn" },
            { "op": "assert_node", "test_id": "setup-modal", "label_contains": "Choose your models" }
        ]),
    );
}

#[test]
fn the_demo_says_setup_is_unavailable_instead_of_checking_forever() {
    let mut app = harness(AppState::demo());
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "open-models-btn" }]),
    );
    let tree = app.dump_tree().unwrap();
    assert!(
        tree.contains("Setup isn't available in the demo."),
        "{tree}"
    );
    assert!(!tree.contains("Checking this Mac"), "{tree}");
    let frame = app.render_frame().unwrap();
    let notice = frame
        .ui_tree
        .find_by_label("Setup isn't available in the demo.")
        .unwrap();
    assert_eq!(notice.role, Role::Status);
    shots(&mut app, "setup-demo");
}

#[test]
fn a_worker_on_an_older_build_offers_the_update() {
    let mut state = seeded();
    open_at(&mut state, SettingsSection::Workers);
    let mut app = harness(state.clone());
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "worker-upgrade-studio" }]),
    );

    state.workers[0].update_available = true;
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "worker-upgrade-studio" }]),
    );
    assert!(app.state().is_loading(WorkerCommand::Upgrade {
        id: "studio".into()
    }));
}

#[test]
fn hub_section_shows_not_connected_in_demo_and_renders_live_states() {
    use roger_protocol::HubInfo;
    use roger_state::{HubEvent, HubProbeOutcome};

    let mut demo = AppState::demo();
    open_at(&mut demo, SettingsSection::Workers);
    let mut app = harness(demo);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workers-hub" },
            { "op": "assert_node", "test_id": "hub-status", "label_contains": "Not connected" }
        ]),
    );

    let mut state = live();
    state.now_ms = 1_000_000;
    open_at(&mut state, SettingsSection::Workers);
    let mut app = harness(state);
    app.state_mut().apply_hub_event(HubEvent::ConnectFinished {
        address: "http://100.64.1.2:47821".into(),
        outcome: HubProbeOutcome::Connected(HubInfo {
            hub: true,
            name: "Mac Mini".into(),
            machine_id: "m-1".into(),
            version: "0.1.0".into(),
            commit: Some("abc1234".into()),
        }),
        saved_token: true,
        at_ms: 1_000_000,
    });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-status", "label_contains": "Connected to Mac Mini" }
        ]),
    );
    app.state_mut().now_ms = 1_180_000;
    app.state_mut().apply_hub_event(HubEvent::HealthCheck {
        outcome: HubProbeOutcome::Unreachable,
        at_ms: 1_180_000,
    });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-status", "label_contains": "Can't reach Mac Mini, last seen 3m ago" }
        ]),
    );
    app.state_mut().apply_hub_event(HubEvent::HealthCheck {
        outcome: HubProbeOutcome::WrongToken,
        at_ms: 1_240_000,
    });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-status", "label_contains": "Wrong token" }
        ]),
    );
    assert_eq!(app.state().status_toast, None);
}
