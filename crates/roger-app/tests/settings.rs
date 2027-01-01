#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ResolvedTokens, Role, SettingsAction, SettingsSection, SetupStep, Size, TextMeasurer,
    UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::approvals::{ApprovalRule, ApprovalScope};
use roger_state::client::ApiError;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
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
    state.this_machine.hub = true;
    state.this_machine.role = MachineRole::Hub;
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
        if section == SettingsSection::Workers {
            app.state_mut()
                .features
                .settings
                .draft
                .expanded_workers
                .insert("studio".into());
        }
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
        if field == "settings-field-hub-token" {
            app.state_mut()
                .features
                .settings
                .draft
                .expanded_workers
                .insert("__hub__".into());
        }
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
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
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
            { "op": "press_key", "key": format!("{modifier}+k") }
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
            { "op": "press_key", "key": format!("{modifier}+shift+u") },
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

    state.workers[0].status = WorkerNodeStatus::Online;
    state.workers[0].update_available = true;
    state
        .features
        .settings
        .draft
        .expanded_workers
        .insert("studio".into());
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
            no_project_work: false,
            ..Default::default()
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

#[test]
fn hub_section_shows_a_saved_token_and_says_why_one_cannot_be_used() {
    use roger_state::HubEvent;

    let mut state = live();
    state.prefs.hub.address = Some("http://100.64.1.2:47821".into());
    open_at(&mut state, SettingsSection::Workers);
    let mut app = harness(state);
    app.state_mut()
        .apply_hub_event(HubEvent::TokenStatus { saved: Ok(true) });
    assert!(app.state().features.settings.hub.has_saved_token);
    shots(&mut app, "hub-token-saved");

    let message = "Other users of this computer can open the hub token in /Users/sam/Library/\
                   Application Support/Clankers/hub_token. Run: chmod 600 '/Users/sam/Library/\
                   Application Support/Clankers/hub_token'";
    app.state_mut().apply_hub_event(HubEvent::TokenStatus {
        saved: Err(message.into()),
    });
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "hub-status", "label_contains": message }]),
    );
    assert!(!app.state().features.settings.hub.has_saved_token);
    shots(&mut app, "hub-token-exposed");
}

#[test]
fn worker_and_hub_mismatches_surface_banner_badge_and_workers_guidance_in_dark_and_light() {
    use roger_core::{NativeAction, ThemeMode};
    use roger_state::{HubEvent, HubProbeOutcome};

    let hub_build = WorkerHubBuildInfo {
        version: "0.2.0".into(),
        commit: Some("fedcba987654".into()),
        build_id: Some("9988776655443322".into()),
        protocol_version: 2,
        os: "macos".into(),
        arch: "aarch64".into(),
        ..Default::default()
    };

    let mut state = seeded();
    state.workers[0].name = "Studio Mac".into();
    state.workers[0].status = WorkerNodeStatus::Online;
    state.workers[0].mismatch = Some(WorkerMismatchKind::BuildMismatch);
    state.workers[0].update_available = true;
    state.workers[0].capabilities = WorkerCapabilities {
        worker_version: Some("0.1.0".into()),
        commit: Some("1234567890ab".into()),
        build_id: Some("1a2b3c4d5e6f7788".into()),
        protocol_version: Some(2),
        os: Some("macos".into()),
        arch: Some("aarch64".into()),
        ..Default::default()
    };
    state.workers[0].hub_build = Some(hub_build.clone());

    let mut app = harness(state);
    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "version-mismatch-banner", "label_contains": "Studio Mac" },
                { "op": "assert_node", "test_id": "version-mismatch-open-workers" }
            ]),
        );
        let frame = app.render_frame().unwrap();
        let banner = frame
            .ui_tree
            .find_by_test_id("version-mismatch-banner")
            .unwrap();
        assert_eq!(banner.role, Role::Status);
    }

    assert_eq!(
        clicked(&mut app, "version-mismatch-open-workers"),
        UiAction::OpenSettings(SettingsSection::Workers)
    );
    assert!(app.state().settings_open);
    assert_eq!(app.state().settings_section, SettingsSection::Workers);
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("studio".into());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "settings-section-workers" },
            { "op": "assert_node", "test_id": "settings-nav-workers-badge", "label_contains": "1" },
            { "op": "assert_node", "test_id": "worker-build-compare-studio", "label_contains": "v0.1.0 · 1234567 · build 1a2b3c4d · proto v2" },
            { "op": "assert_node", "test_id": "worker-build-compare-studio", "label_contains": "v0.2.0 · fedcba9 · build 99887766 · proto v2" }
        ]),
    );
    shots(&mut app, "workers-build-mismatch");

    app.state_mut().workers[0].update_status = WorkerUpdateStatus {
        state: WorkerUpdateState::Failed,
        error: Some("HTTP 500 signature check failed".into()),
        attempts: 2,
        next_retry_at: Some("2026-12-28T12:00:00Z".into()),
        ..Default::default()
    };
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        app.state_mut().theme = theme;
        let frame = app.render_frame().unwrap();
        let banner = frame
            .ui_tree
            .find_by_test_id("version-mismatch-banner")
            .unwrap();
        assert_eq!(banner.role, Role::Alert);
        assert!(banner.label.contains("auto-update failed"));
        let err = frame
            .ui_tree
            .find_by_test_id("worker-update-error-studio")
            .unwrap();
        assert_eq!(err.role, Role::Alert);
        assert!(err.label.contains("HTTP 500 signature check failed"));
        assert!(err.label.contains("2 attempts"));
        assert!(err.label.contains("Automatic retry scheduled"));
    }
    assert_eq!(
        clicked(&mut app, "worker-retry-inline-studio"),
        UiAction::Run(Box::new(ApiCommand::from(WorkerCommand::Upgrade {
            id: "studio".into()
        })))
    );
    shots(&mut app, "workers-update-failed");

    app.state_mut().workers[0].mismatch = Some(WorkerMismatchKind::PlatformMismatch);
    app.state_mut().workers[0].capabilities.os = Some("linux".into());
    app.state_mut().workers[0].capabilities.arch = Some("x86_64".into());
    app.state_mut().workers[0].update_status = WorkerUpdateStatus {
        state: WorkerUpdateState::Unsupported,
        error: Some("platform mismatch".into()),
        ..Default::default()
    };
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "worker-manual-update-studio", "label_contains": "linux/x86_64" },
            { "op": "assert_absent", "test_id": "worker-upgrade-studio" }
        ]),
    );
    let copy_action = clicked(&mut app, "worker-copy-update-studio");
    assert!(matches!(
        copy_action,
        UiAction::Native(NativeAction::CopyText(ref text)) if text.contains("install-worker.sh")
    ));
    shots(&mut app, "workers-manual-update");

    app.state_mut().workers.clear();
    app.state_mut().this_machine.hub = false;
    app.state_mut().this_machine.role = MachineRole::Member;
    app.state_mut().settings_open = false;
    app.state_mut().apply_hub_event(HubEvent::ConnectFinished {
        address: "http://100.64.1.2:47821".into(),
        outcome: HubProbeOutcome::Connected(HubInfo {
            hub: true,
            name: "Mac Mini".into(),
            machine_id: "m-1".into(),
            version: "0.2.0".into(),
            commit: Some("fedcba9".into()),
            no_project_work: false,
            ..Default::default()
        }),
        saved_token: true,
        at_ms: 1_000_000,
    });
    app.state_mut().apply_hub_event(HubEvent::SyncStatusUpdated {
        status: SyncStatus {
            on: true,
            hub_name: Some("Mac Mini".into()),
            state: SyncState::NeedsUpdate,
            detail: Some("Update Roger to 0.2.0 to sync.".into()),
            ..Default::default()
        },
    });
    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "version-mismatch-banner", "label_contains": "Hub version mismatch" },
                { "op": "assert_node", "test_id": "version-mismatch-banner", "label_contains": "Update Roger to 0.2.0 to sync." }
            ]),
        );
    }
    assert_eq!(
        clicked(&mut app, "version-mismatch-open-workers"),
        UiAction::OpenSettings(SettingsSection::Workers)
    );
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("__hub__".into());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "settings-nav-workers-badge", "label_contains": "1" },
            { "op": "assert_node", "test_id": "hub-build-info", "label_contains": "Hub v0.2.0 · fedcba9" }
        ]),
    );
    shots(&mut app, "hub-needs-update");
}

#[test]
fn protected_manual_build_mismatches_show_profile_paused_banner_and_match_hub_build_button() {
    let hub_build = WorkerHubBuildInfo {
        version: "0.1.0-alpha.1".into(),
        commit: Some("efc744699999".into()),
        build_profile: Some("debug".into()),
        build_id: Some("a77cb2cd00001111".into()),
        protocol_version: 2,
        os: "macos".into(),
        arch: "aarch64".into(),
        ..Default::default()
    };

    let mut state = seeded();
    state.workers = vec![
        WorkerNodeView {
            id: "studio".into(),
            name: "Studio Mac".into(),
            tailscale_url: "http://studio:4820".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::DifferentProfile),
            capabilities: WorkerCapabilities {
                worker_version: Some("0.1.0-alpha.1".into()),
                commit: Some("efc744699999".into()),
                build_profile: Some("release".into()),
                build_id: Some("87984a1012345678".into()),
                protocol_version: Some(2),
                os: Some("macos".into()),
                arch: Some("aarch64".into()),
                ..Default::default()
            },
            hub_build: Some(hub_build.clone()),
            ..Default::default()
        },
        WorkerNodeView {
            id: "mini".into(),
            name: "Mac Mini".into(),
            tailscale_url: "http://mini:4820".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::WorkerNewer),
            capabilities: WorkerCapabilities {
                worker_version: Some("0.2.0".into()),
                commit: Some("abcdef123456".into()),
                build_profile: Some("release".into()),
                build_id: Some("1122334455667788".into()),
                protocol_version: Some(2),
                os: Some("macos".into()),
                arch: Some("aarch64".into()),
                ..Default::default()
            },
            hub_build: Some(hub_build),
            ..Default::default()
        },
    ];
    open_at(&mut state, SettingsSection::Workers);
    state
        .features
        .settings
        .draft
        .expanded_workers
        .extend(["studio".into(), "mini".into()]);

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 1400.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "worker-build-compare-studio", "label_contains": "v0.1.0-alpha.1 · efc7446 · release · build 87984a10" },
            { "op": "assert_node", "test_id": "worker-build-compare-studio", "label_contains": "v0.1.0-alpha.1 · efc7446 · debug · build a77cb2cd" },
            { "op": "assert_node", "test_id": "worker-update-state-studio", "label_contains": "Auto-update is paused; click Match Hub Build to replace it." },
            { "op": "assert_node", "test_id": "worker-upgrade-studio", "label_contains": "Match Hub Build" },
            { "op": "assert_node", "test_id": "worker-update-state-mini", "label_contains": "Auto-update is paused to avoid downgrading; click Match Hub Build to replace it." },
            { "op": "assert_node", "test_id": "worker-upgrade-mini", "label_contains": "Match Hub Build" }
        ]),
    );

    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("Different profile"), "{tree}");
    assert!(tree.contains("Newer Roger"), "{tree}");
    assert!(!tree.contains("Update Roger"), "{tree}");

    assert_eq!(
        clicked(&mut app, "worker-upgrade-studio"),
        UiAction::Run(Box::new(ApiCommand::from(WorkerCommand::Upgrade {
            id: "studio".into()
        })))
    );
    assert_eq!(
        clicked(&mut app, "worker-upgrade-mini"),
        UiAction::Run(Box::new(ApiCommand::from(WorkerCommand::Upgrade {
            id: "mini".into()
        })))
    );
}

#[test]
fn updating_a_busy_worker_asks_to_wait_or_force() {
    let mut state = seeded();
    state.workers = vec![WorkerNodeView {
        id: "omarchy".into(),
        name: "omarchy".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        mismatch: Some(WorkerMismatchKind::BuildMismatch),
        update_available: true,
        telemetry: WorkerTelemetry {
            active_slots: 2,
            ..Default::default()
        },
        ..Default::default()
    }];
    open_at(&mut state, SettingsSection::Workers);
    state
        .features
        .settings
        .draft
        .expanded_workers
        .insert("omarchy".into());

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 1400.0));
    for (button, force) in [("worker-busy-wait", false), ("worker-busy-force", true)] {
        clicked(&mut app, "worker-upgrade-omarchy");
        run(
            &mut app,
            json!([
                { "op": "wait", "seconds": 0.3 },
                { "op": "assert_node", "test_id": "worker-busy-update-card", "label_contains": "Worker is busy" }
            ]),
        );
        shots(&mut app, "workers-busy-update");
        assert_eq!(
            clicked(&mut app, button),
            UiAction::from(SettingsAction::UpdateBusyWorker {
                id: "omarchy".into(),
                force
            })
        );
        run(&mut app, json!([{ "op": "wait", "seconds": 0.3 }]));
    }
}

#[test]
fn updating_a_worker_with_running_check_or_waiting_for_idle_asks_to_wait_or_force() {
    let mut running_check = seeded();
    running_check.workers = vec![WorkerNodeView {
        id: "mini".into(),
        name: "Mac Mini".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        mismatch: Some(WorkerMismatchKind::BuildMismatch),
        update_available: true,
        telemetry: WorkerTelemetry {
            running_execs: 1,
            ..Default::default()
        },
        ..Default::default()
    }];
    open_at(&mut running_check, SettingsSection::Workers);
    running_check
        .features
        .settings
        .draft
        .expanded_workers
        .insert("mini".into());
    let mut app = harness(running_check);
    app.set_viewport(Size::new(1280.0, 1400.0));
    clicked(&mut app, "worker-upgrade-mini");
    run(
        &mut app,
        json!([
            { "op": "wait", "seconds": 0.3 },
            { "op": "assert_node", "test_id": "worker-busy-update-card", "label_contains": "Worker is busy" }
        ]),
    );
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("1 check is running"), "{tree}");

    let mut waiting = seeded();
    waiting.workers = vec![WorkerNodeView {
        id: "mini".into(),
        name: "Mac Mini".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        mismatch: Some(WorkerMismatchKind::BuildMismatch),
        update_available: true,
        update_status: WorkerUpdateStatus {
            state: WorkerUpdateState::WaitingForIdle,
            ..Default::default()
        },
        ..Default::default()
    }];
    open_at(&mut waiting, SettingsSection::Workers);
    waiting
        .features
        .settings
        .draft
        .expanded_workers
        .insert("mini".into());
    let mut app = harness(waiting);
    app.set_viewport(Size::new(1280.0, 1400.0));
    clicked(&mut app, "worker-upgrade-mini");
    run(
        &mut app,
        json!([
            { "op": "wait", "seconds": 0.3 },
            { "op": "assert_node", "test_id": "worker-busy-update-card", "label_contains": "Worker is busy" }
        ]),
    );
}

#[test]
fn offline_worker_hides_build_mismatch_toast_banner_and_badges() {
    let hub_build = WorkerHubBuildInfo {
        version: "0.1.0-alpha.1".into(),
        commit: Some("ef35937".into()),
        build_profile: Some("debug".into()),
        build_id: Some("5708d318".into()),
        protocol_version: 2,
        os: "macos".into(),
        arch: "aarch64".into(),
        ..Default::default()
    };

    let mut state = seeded();
    state.workers = vec![WorkerNodeView {
        id: "omarchy".into(),
        name: "omarchy".into(),
        tailscale_url: "http://100.109.181.49:47822".into(),
        enabled: true,
        status: WorkerNodeStatus::Offline,
        config_in_sync: true,
        last_error: Some("Worker heartbeat timed out".into()),
        mismatch: Some(WorkerMismatchKind::BuildMismatch),
        update_available: true,
        capabilities: WorkerCapabilities {
            worker_version: Some("0.1.0-alpha.1".into()),
            commit: Some("4fde0d6".into()),
            build_profile: Some("release".into()),
            build_id: Some("5cc4d231".into()),
            protocol_version: Some(2),
            os: Some("linux".into()),
            arch: Some("x86_64".into()),
            ..Default::default()
        },
        hub_build: Some(hub_build),
        ..Default::default()
    }];
    open_at(&mut state, SettingsSection::Workers);

    let mut app = harness(state);
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("omarchy".into());
    app.set_viewport(Size::new(1280.0, 900.0));
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "version-mismatch-banner" },
            { "op": "assert_absent", "test_id": "settings-nav-workers-badge" },
        ]),
    );
    let tree = app.dump_tree().unwrap();
    assert!(!tree.contains("Build mismatch"), "{tree}");
    assert!(!tree.contains("Hub:"), "{tree}");
    assert!(tree.contains("Offline"), "{tree}");
    assert!(tree.contains("Worker heartbeat timed out"), "{tree}");
    let frame = app.render_frame().unwrap();
    let update = frame
        .ui_tree
        .find_by_test_id("worker-upgrade-omarchy")
        .unwrap();
    assert!(update.disabled);
    shots(&mut app, "workers-offline-no-mismatch");
}

#[test]
fn offline_catching_up_returned_and_failed_workers_read_differently() {
    let mut state = seeded();
    state.now_ms = 1_798_563_600_000;
    let worker = |id: &str, status, catch_up: Option<WorkerCatchUp>| WorkerNodeView {
        id: id.into(),
        name: id.into(),
        enabled: true,
        status,
        catch_up,
        ..Default::default()
    };
    let mut offline = worker("shed-box", WorkerNodeStatus::Offline, None);
    offline.last_seen_at = Some(roger_state::clock::iso(state.now_ms - 2 * 3_600_000));
    state.workers = vec![
        offline,
        worker(
            "studio",
            WorkerNodeStatus::Online,
            Some(WorkerCatchUp {
                state: CatchUpState::CatchingUp,
                ..Default::default()
            }),
        ),
        worker(
            "laptop",
            WorkerNodeStatus::Online,
            Some(WorkerCatchUp {
                state: CatchUpState::Done,
                away_secs: 7_300,
                turns_received: 1,
                config_updated: true,
                ..Default::default()
            }),
        ),
        worker(
            "attic",
            WorkerNodeStatus::Online,
            Some(WorkerCatchUp {
                state: CatchUpState::Failed,
                problem: Some("The config could not be copied.".into()),
                ..Default::default()
            }),
        ),
    ];
    open_at(&mut state, SettingsSection::Workers);
    state
        .features
        .settings
        .draft
        .expanded_workers
        .extend(["shed-box".into(), "studio".into(), "laptop".into(), "attic".into()]);

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 1500.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "worker-status-shed-box", "label_contains": "Offline · last seen 2 h ago" },
            { "op": "assert_node", "test_id": "worker-catching-up-studio", "label_contains": "Catching up" },
            { "op": "assert_node", "test_id": "worker-catch-up-laptop", "label_contains": "Back after 2 h · 1 turn received · config updated" },
            { "op": "assert_node", "test_id": "worker-catch-up-failed-attic", "label_contains": "The config could not be copied." },
        ]),
    );
    let tree = app.dump_tree().unwrap();
    assert_eq!(tree.matches("badge \"Out of date\"").count(), 2, "{tree}");
    let top = app
        .render_frame()
        .unwrap()
        .ui_tree
        .find_by_test_id("worker-shed-box")
        .unwrap()
        .bounds
        .y;
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": "settings-scroll-workers", "dy": top - 420.0 }]),
    );
    shots(&mut app, "workers-catch-up");
}

#[test]
fn hub_transfer_preselects_the_machine_with_no_project_work() {
    for (workers, expected) in [
        (vec![("Mac mini", false), ("raspberry-pi", false), ("shed", true)], "shed"),
        (vec![("Mac mini", false), ("raspberry-pi", false)], "raspberry-pi"),
        (vec![("studio", false), ("Mac mini", false)], "Mac mini"),
        (vec![("studio", false), ("laptop", false)], "studio"),
    ] {
        let mut state = seeded();
        state.workers = workers
            .into_iter()
            .map(|(name, no_project_work)| WorkerNodeView {
                id: name.into(),
                name: name.into(),
                no_project_work,
                ..Default::default()
            })
            .collect();
        open_at(&mut state, SettingsSection::Workers);
        state
            .features
            .settings
            .draft
            .expanded_workers
            .insert("__hub__".into());
        let mut app = harness(state);
        app.set_viewport(Size::new(1280.0, 2400.0));
        run(
            &mut app,
            json!([{ "op": "assert_node", "test_id": "hub-transfer", "label_contains": format!("Transfer hub to {expected}") }]),
        );
    }
}

#[test]
fn worker_alert_minimizes_to_left_tray_and_reopens() {
    let mut state = seeded();
    state.workers = vec![WorkerNodeView {
        id: "mini".into(),
        name: "Mac Mini".into(),
        tailscale_url: "http://100.64.0.10:47822".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        config_in_sync: true,
        mismatch: Some(WorkerMismatchKind::BuildMismatch),
        update_available: true,
        update_status: WorkerUpdateStatus {
            state: WorkerUpdateState::Uploading,
            ..Default::default()
        },
        ..Default::default()
    }];
    state.tick(10_000);

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 820.0));

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "version-mismatch-banner", "label_contains": "Mac Mini: updating Roger" },
            { "op": "assert_node", "test_id": "version-mismatch-open-workers" },
            { "op": "assert_node", "test_id": "version-mismatch-minimize" },
            { "op": "assert_absent", "test_id": "version-mismatch-tray" },
        ]),
    );
    let expanded_frame = app.render_frame().unwrap();
    let expanded_bounds = expanded_frame
        .ui_tree
        .find_by_test_id("version-mismatch-banner")
        .unwrap()
        .bounds;
    shots(&mut app, "worker-alert-expanded");

    run(
        &mut app,
        json!([{ "op": "hover", "test_id": "version-mismatch-open-workers" }]),
    );
    app.state_mut().tick(16_000);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "version-mismatch-banner" },
            { "op": "assert_absent", "test_id": "version-mismatch-tray" },
        ]),
    );

    run(&mut app, json!([{ "op": "pointer_leave" }]));
    app.state_mut().tick(21_000);
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "version-mismatch-banner" },
            { "op": "assert_node", "test_id": "version-mismatch-tray", "label_contains": "Mac Mini: updating Roger" },
            { "op": "assert_node", "test_id": "version-mismatch-tray-count", "label_contains": "1" },
        ]),
    );
    let tray_frame = app.render_frame().unwrap();
    let tray_bounds = tray_frame
        .ui_tree
        .find_by_test_id("version-mismatch-tray")
        .unwrap()
        .bounds;
    assert!((tray_bounds.x - expanded_bounds.x).abs() < 1.0);
    assert!(tray_bounds.width < expanded_bounds.width * 0.3);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "version-mismatch-tray" },
            { "op": "assert_node", "test_id": "version-mismatch-banner" },
            { "op": "assert_absent", "test_id": "version-mismatch-tray" },
        ]),
    );

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "version-mismatch-minimize" },
            { "op": "assert_absent", "test_id": "version-mismatch-banner" },
            { "op": "assert_node", "test_id": "version-mismatch-tray" },
        ]),
    );

    let mut two_workers = app.state().workers.clone();
    two_workers.push(WorkerNodeView {
        id: "studio".into(),
        name: "Mac Studio".into(),
        tailscale_url: "http://100.64.0.11:47822".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        config_in_sync: true,
        mismatch: Some(WorkerMismatchKind::BuildMismatch),
        update_available: true,
        ..Default::default()
    });
    app.state_mut()
        .apply_server_event(roger_protocol::ServerEvent::WorkersUpdated(two_workers));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "version-mismatch-banner", "label_contains": "2 workers" },
            { "op": "assert_absent", "test_id": "version-mismatch-tray" },
        ]),
    );
    app.state_mut().tick(26_000);
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "version-mismatch-banner" },
            { "op": "assert_node", "test_id": "version-mismatch-tray-count", "label_contains": "2" },
        ]),
    );
    shots(&mut app, "worker-alert-tray");
}

#[test]
fn worker_card_controls_stay_inside_the_card_at_the_narrowest_window() {
    let mut state = seeded();
    state.workers[0] = WorkerNodeView {
        id: "studio".into(),
        name: "Studio Mac in the upstairs office".into(),
        tailscale_url: "http://studio:4820".into(),
        enabled: true,
        status: WorkerNodeStatus::Degraded,
        mismatch: Some(WorkerMismatchKind::DifferentProfile),
        capabilities: WorkerCapabilities {
            supports_terminal: true,
            ..Default::default()
        },
        telemetry: WorkerTelemetry {
            load: Some(WorkerLoad {
                stage: LoadStage::Holding,
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    open_at(&mut state, SettingsSection::Workers);
    state
        .features
        .settings
        .draft
        .expanded_workers
        .insert("studio".into());
    let mut app = harness(state);
    app.set_viewport(Size::new(780.0, 800.0));

    for update in [
        WorkerUpdateState::Idle,
        WorkerUpdateState::Failed,
        WorkerUpdateState::Restarting,
        WorkerUpdateState::Unsupported,
    ] {
        app.state_mut().workers[0].update_status.state = update;
        let top = app
            .render_frame()
            .unwrap()
            .ui_tree
            .find_by_test_id("worker-studio")
            .unwrap()
            .bounds
            .y;
        run(
            &mut app,
            json!([{ "op": "scroll", "test_id": "settings-scroll-workers", "dy": top - 160.0 }]),
        );
        let frame = app.render_frame().unwrap();
        assert!(frame
            .ui_tree
            .find_by_test_id("worker-delete-studio")
            .is_some());
        let card = frame
            .ui_tree
            .find_by_test_id("worker-studio")
            .unwrap()
            .bounds;
        for node in &frame.ui_tree.nodes {
            let Some(id) = node.test_id.as_deref() else {
                continue;
            };
            if !(id.starts_with("worker-") && id.ends_with("-studio")) {
                continue;
            }
            assert!(
                node.bounds.x >= card.x && node.bounds.x + node.bounds.width <= card.x + card.width,
                "{update:?}: {id} {:?} leaves the card {card:?}",
                node.bounds
            );
        }
        shots(&mut app, &format!("worker-card-narrow-{update:?}"));
    }
}

#[test]
fn a_phone_is_paired_from_the_hub_settings() {
    let mut state = live();
    state.this_machine = HubInfo {
        hub: true,
        name: "Mac Mini".into(),
        ..Default::default()
    };
    state.now_ms = 1_000_000;
    let mut app = harness(state);
    app.state_mut()
        .apply_action(UiAction::OpenSettings(SettingsSection::Workers));
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("__hub__".into());

    let UiAction::Custom(pair) = clicked(&mut app, "hub-pair-phone") else {
        panic!("the button pairs a phone");
    };
    assert_eq!(pair, "hub:pair-phone");
    let command: ApiCommand = HubCommand::OpenPhoneApp {}.into();
    app.state_mut().apply_response(
        &command,
        ApiResponse::Hub(HubReply::OpenPhoneApp(Box::new(PhoneApp {
            hub_name: "Mac Mini".into(),
            url: "https://mini.tail1.ts.net:8443/m/".into(),
            code: "ABCD-EFGH".into(),
            expires_at: 1_300,
        }))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-phone-code", "label_contains": "ABCD-EFGH" },
            { "op": "assert_node", "test_id": "hub-phone-hint", "label_contains": "for 5 more min" }
        ]),
    );
    assert!(matches!(
        clicked(&mut app, "hub-phone-copy-link"),
        UiAction::Native(roger_core::NativeAction::CopyText(ref text)) if text == "https://mini.tail1.ts.net:8443/m/"
    ));
    shots(&mut app, "hub-phone");
}

fn hub_state() -> AppState {
    let mut state = live();
    state.this_machine = HubInfo {
        hub: true,
        name: "Mac Mini".into(),
        ..Default::default()
    };
    state.now_ms = 1_000_000_000;
    state
}

#[test]
fn a_mac_is_revoked_from_the_device_list() {
    let mut app = harness(hub_state());
    app.state_mut()
        .apply_action(UiAction::OpenSettings(SettingsSection::Workers));
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("__hub__".into());
    let effects = app.state_mut().take_effects();
    assert!(effects.iter().any(|effect| matches!(
        effect,
        BackendEffect::Api(command) if **command == ApiCommand::from(HubCommand::Devices {})
    )));

    let device = |id: &str, name: &str, scope| DeviceView {
        id: id.into(),
        name: name.into(),
        scope,
        created_at: 1,
        last_seen_at: Some(1_000_000 - 600),
        revoked_at: None,
        machine_id: None,
    };
    app.state_mut().apply_response(
        &ApiCommand::from(HubCommand::Devices {}),
        ApiResponse::Hub(HubReply::Devices(Box::new(DevicesResponse {
            devices: vec![
                device("p1", "Leon's iPhone", DeviceScope::Mobile),
                device("m1", "Studio", DeviceScope::Member),
            ],
        }))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-device-p1", "label_contains": "Leon's iPhone" },
            { "op": "assert_node", "test_id": "hub-device-p1", "label_contains": "Phone" },
            { "op": "assert_node", "test_id": "hub-device-m1", "label_contains": "Mac" },
            { "op": "assert_node", "test_id": "hub-device-m1", "label_contains": "10m ago" },
            { "op": "assert_node", "test_id": "hub-device-revoke-p1" },
            { "op": "assert_node", "test_id": "hub-device-revoke-m1" }
        ]),
    );
    shots(&mut app, "hub-devices");

    let UiAction::Custom(revoke) = clicked(&mut app, "hub-device-revoke-m1") else {
        panic!("revoke is a custom action");
    };
    assert_eq!(revoke, "hub:revoke-device:m1");
    let effect = app.state_mut().apply_action(UiAction::Custom(revoke));
    assert!(matches!(
        effect,
        Some(BackendEffect::Api(command)) if *command == ApiCommand::from(HubCommand::RevokeDevice { id: "m1".into() })
    ));
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("hub-device-p1"));
    assert!(!tree.contains("hub-device-m1"));
}

#[test]
fn a_mac_is_paired_from_the_hub_settings() {
    let mut app = harness(hub_state());
    app.state_mut()
        .apply_action(UiAction::OpenSettings(SettingsSection::Workers));
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("__hub__".into());

    let UiAction::Custom(pair) = clicked(&mut app, "hub-pair-mac") else {
        panic!("the button pairs a Mac");
    };
    assert_eq!(pair, "hub:pair-mac");
    app.state_mut().apply_response(
        &ApiCommand::from(HubCommand::PairMac {}),
        ApiResponse::Hub(HubReply::PairMac(Box::new(PairingCodeResponse {
            code: "WXYZ-2345".into(),
            expires_at: 1_000_000 + 300,
            install_url: None,
        }))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-mac-code", "label_contains": "WXYZ-2345" },
            { "op": "assert_node", "test_id": "hub-mac-hint", "label_contains": "for 5 more min" }
        ]),
    );
    shots(&mut app, "hub-mac-pairing");
}

fn on_the_hub(update: HubUpdateStatus) -> TestHarness<impl ViewRenderer> {
    let mut state = live();
    state.this_machine.hub = true;
    state.apply_action(UiAction::OpenSettings(SettingsSection::Workers));
    state
        .features
        .settings
        .draft
        .expanded_workers
        .insert("__hub__".into());
    state.apply_response(
        &ApiCommand::from(HubCommand::UpdateStatus {}),
        ApiResponse::Hub(HubReply::UpdateStatus(Box::new(update))),
    );
    state.take_effects();
    let mut app = harness(state);
    app.set_viewport(Size::new(1440.0, 1100.0));
    app
}

fn hub_update(state: HubUpdateState, target: Option<&str>) -> HubUpdateStatus {
    HubUpdateStatus {
        hub_name: "orchard".into(),
        state,
        running_commit: Some("9d5c1aa313f007530069".into()),
        target_commit: target.map(str::to_string),
        error: Some("cargo build stopped with code 101".into()),
        detail: Some("2 threads are still running".into()),
        ..Default::default()
    }
}

fn api_requests(app: &mut TestHarness<impl ViewRenderer>) -> Vec<ApiCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .collect()
}

fn update_requests(app: &mut TestHarness<impl ViewRenderer>) -> Vec<ApiCommand> {
    api_requests(app)
        .into_iter()
        .filter(|command| matches!(command, ApiCommand::Hub(_)))
        .collect()
}

#[test]
fn each_hub_update_state_is_said_in_words_with_its_one_button() {
    use HubUpdateAction::{Check, Retry, UpdateNow};
    use HubUpdateState as State;
    let newer = Some("4be21f07c9a1d35e8f6b");
    let cases = [
        (State::UpToDate, None, "Up to date with main", Some(("Check now", Check))),
        (State::UpToDate, newer, "Behind main (4be21f0)", Some(("Update now", UpdateNow))),
        (State::Building, newer, "Building 4be21f0", None),
        (State::Rehearsing, newer, "Testing the new build", None),
        (State::NeedsApproval, newer, "Needs your OK", Some(("Update now", UpdateNow))),
        (State::WaitingForIdle, newer, "Waiting for work to finish", Some(("Update now", UpdateNow))),
        (State::Restarting, newer, "Restarting", None),
        (State::Failed, newer, "Update failed", Some(("Retry", Retry))),
        (State::RolledBack, newer, "Went back to the previous build", Some(("Retry", Retry))),
        (State::Offline, None, "Can't reach GitHub", Some(("Check now", Check))),
        (State::CustomBuild, None, "Custom build, not updated automatically", Some(("Check now", Check))),
        (State::Unsupported, newer, "Can't update itself", None),
    ];
    for (state, target, said, button) in cases {
        let mut app = on_the_hub(hub_update(state, target));
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "hub-update-state", "label_contains": "9d5c1aa" },
                { "op": "assert_node", "test_id": "hub-update-state", "label_contains": said }
            ]),
        );
        let note = match state {
            State::NeedsApproval => Some("Macs stop syncing until Roger.app is updated"),
            State::Failed | State::RolledBack => Some("cargo build stopped"),
            State::WaitingForIdle => Some("2 threads are still running"),
            _ => None,
        };
        if let Some(note) = note {
            run(
                &mut app,
                json!([{ "op": "assert_node", "test_id": "hub-update-note", "label_contains": note }]),
            );
        }
        let Some((name, action)) = button else {
            run(
                &mut app,
                json!([{ "op": "assert_absent", "test_id": "hub-update-action" }]),
            );
            continue;
        };
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "hub-update-action", "label_contains": name },
                { "op": "click", "test_id": "hub-update-action" }
            ]),
        );
        assert_eq!(
            update_requests(&mut app),
            [ApiCommand::from(HubCommand::Update { action })],
            "{state:?}"
        );
    }
}

#[test]
fn the_follow_main_switch_changes_whether_the_hub_follows_main() {
    let mut app = on_the_hub(hub_update(HubUpdateState::UpToDate, None));
    shots(&mut app, "hub-update");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-follow-main", "checked": true },
            { "op": "click", "test_id": "hub-follow-main" }
        ]),
    );
    assert_eq!(
        update_requests(&mut app),
        [ApiCommand::from(HubCommand::FollowMain { follow_main: false })]
    );
}

#[test]
fn the_hub_is_asked_about_updates_only_with_a_hub_and_an_older_one_shows_nothing() {
    let ask = ApiCommand::from(HubCommand::UpdateStatus {});
    let open = |state: &mut AppState| {
        state.apply_action(UiAction::OpenSettings(SettingsSection::Workers));
        state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(command) => Some(*command),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(!open(&mut live()).contains(&ask));

    let mut member = live();
    member.features.settings.hub.connected = true;
    member.now_ms = 1_000_000;
    assert!(open(&mut member).contains(&ask));
    member.apply_response(
        &ask,
        ApiResponse::Hub(HubReply::UpdateStatus(Box::new(hub_update(
            HubUpdateState::UpToDate,
            None,
        )))),
    );
    let asked_again = |state: &mut AppState, after_ms: i64| {
        state.tick(state.now_ms + after_ms);
        state
            .take_effects()
            .iter()
            .any(|effect| matches!(effect, BackendEffect::Api(command) if **command == ask))
    };
    asked_again(&mut member, 1_000);
    assert!(asked_again(&mut member, 6_000));

    member.status_toast = None;
    member.apply_failure(
        &ask,
        &ApiError {
            status: Some(404),
            ..ApiError::local("Not Found")
        },
    );
    assert_eq!(member.status_toast, None);
    member
        .features
        .settings
        .draft
        .expanded_workers
        .insert("__hub__".into());
    let mut app = harness(member);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-test" },
            { "op": "assert_absent", "test_id": "hub-update-state" },
            { "op": "assert_absent", "test_id": "hub-follow-main" }
        ]),
    );
}

#[test]
fn a_hub_whose_update_needs_someone_raises_the_worker_alert() {
    const CHECKED_MS: i64 = 1_800_000_000_000;
    let hour = 3_600_000;
    let alert = |update: HubUpdateStatus, now_ms: i64| {
        let mut state = live();
        state.now_ms = now_ms;
        state.this_machine.hub = true;
        state.apply_server_event(ServerEvent::HubUpdateChanged(update));
        state.worker_mismatch_alert().map(|alert| alert.title)
    };
    let with = |state| HubUpdateStatus {
        last_checked_at: Some("2027-01-15T08:00:00Z".into()),
        ..hub_update(state, None)
    };
    for (state, title) in [
        (HubUpdateState::Failed, "Hub update failed"),
        (HubUpdateState::RolledBack, "Hub update rolled back"),
        (HubUpdateState::NeedsApproval, "Hub update needs your OK"),
    ] {
        assert_eq!(alert(with(state), CHECKED_MS).as_deref(), Some(title));
    }
    assert_eq!(alert(with(HubUpdateState::WaitingForIdle), CHECKED_MS), None);
    let offline = with(HubUpdateState::Offline);
    assert_eq!(alert(offline.clone(), CHECKED_MS + hour / 2), None);
    assert_eq!(
        alert(offline, CHECKED_MS + 2 * hour).as_deref(),
        Some("Hub can't reach GitHub")
    );
}

#[test]
fn not_set_up_view_shows_setup_and_held_workers_without_pairing_form_in_dark_and_light() {
    let mut state = live();
    state.this_machine = HubInfo {
        hub: false,
        name: "MacBook Pro".into(),
        role: MachineRole::NotSetUp,
        ..Default::default()
    };
    state.apply_response(
        &ApiCommand::from(HubCommand::Workers {}),
        ApiResponse::Hub(HubReply::Workers(Box::new(HubWorkersResponse {
            hub_name: String::new(),
            reachable: false,
            as_of: None,
            workers: Vec::new(),
            held: vec![HeldWorker {
                id: "w-1".into(),
                name: "Studio Box".into(),
                unfinished_threads: 0,
                waiting_for: None,
            }],
        }))),
    );
    open_at(&mut state, SettingsSection::Workers);
    let mut app = harness(state);

    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "workers-not-set-up", "label_contains": "No hub yet" },
                { "op": "assert_node", "test_id": "hub-setup-open", "label_contains": "Set up as hub" },
                { "op": "assert_node", "test_id": "hub-connect-open", "label_contains": "Connect to a hub" },
                { "op": "assert_node", "test_id": "workers-held", "label_contains": "Waiting for a hub" },
                { "op": "assert_node", "test_id": "worker-held-w-1", "label_contains": "no new threads" },
                { "op": "assert_absent", "test_id": "workers-pair" },
                { "op": "assert_absent", "test_id": "workers-list" }
            ]),
        );
    }
    shots(&mut app, "workers-not-set-up");
}

#[test]
fn set_up_as_hub_form_defaults_project_work_by_ram_and_submits_setup_command() {
    let mut state = live();
    state.this_machine = HubInfo {
        hub: false,
        name: "Mac Mini".into(),
        role: MachineRole::NotSetUp,
        ..Default::default()
    };
    state.compute = Some(ComputeSnapshot {
        ram_total_gb: 8.0,
        ..Default::default()
    });
    open_at(&mut state, SettingsSection::Workers);
    state.apply_response(
        &ApiCommand::from(WorkerCommand::List {}),
        ApiResponse::Worker(WorkerReply::List(Box::default())),
    );
    state.apply_response(
        &ApiCommand::from(HubCommand::Workers {}),
        ApiResponse::Hub(HubReply::Workers(Box::default())),
    );
    state.take_effects();
    let mut app = harness(state);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "hub-setup-open" },
            { "op": "assert_node", "test_id": "hub-setup-form" },
            { "op": "assert_node", "test_id": "hub-setup-project-work", "checked": false }
        ]),
    );
    assert_eq!(
        app.state().field_text("settings-field-hub-setup-name"),
        "Mac Mini"
    );

    app.state_mut().compute = Some(ComputeSnapshot {
        ram_total_gb: 32.0,
        ..Default::default()
    });
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "hub-setup-cancel" },
            { "op": "assert_absent", "test_id": "hub-setup-form" },
            { "op": "click", "test_id": "hub-setup-open" },
            { "op": "assert_node", "test_id": "hub-setup-project-work", "checked": true }
        ]),
    );
    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "hub-setup-form" },
                { "op": "assert_node", "test_id": "hub-setup-submit", "label_contains": "Set up hub" }
            ]),
        );
    }
    shots(&mut app, "workers-hub-setup-form");

    app.take_effects();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "hub-setup-project-work" },
            { "op": "assert_node", "test_id": "hub-setup-project-work", "checked": false },
            { "op": "click", "test_id": "hub-setup-submit" }
        ]),
    );
    let sent = api_requests(&mut app);
    assert!(
        sent.contains(&ApiCommand::from(HubCommand::Setup {
            body: HubSetup {
                name: "Mac Mini".into(),
                project_work: false,
            }
        })),
        "expected HubCommand::Setup in {sent:?}"
    );

    let hub_info = HubInfo {
        hub: true,
        name: "Mac Mini".into(),
        role: MachineRole::Hub,
        can_stop_hub: true,
        ..Default::default()
    };
    app.state_mut().apply_response(
        &ApiCommand::from(HubCommand::Setup {
            body: HubSetup {
                name: "Mac Mini".into(),
                project_work: false,
            },
        }),
        ApiResponse::Hub(HubReply::Setup(Box::new(hub_info))),
    );
    let refreshed: Vec<ApiCommand> = app
        .state_mut()
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .collect();
    assert!(refreshed.contains(&ApiCommand::from(WorkerCommand::List {})));
    assert!(refreshed.contains(&ApiCommand::from(HubCommand::Workers {})));
    assert!(refreshed.contains(&ApiCommand::from(HubCommand::Devices {})));

    run(&mut app, json!([{ "op": "click", "test_id": "hub-toggle" }]));
    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "hub-stop-setup", "label_contains": "Stop being a hub" },
                { "op": "assert_node", "test_id": "workers-list", "label_contains": "Machines" },
                { "op": "assert_node", "test_id": "workers-hub", "label_contains": "Mac Mini" }
            ]),
        );
    }
    shots(&mut app, "workers-hub-can-stop");

    run(&mut app, json!([{ "op": "click", "test_id": "hub-stop-setup" }]));
    assert!(api_requests(&mut app).contains(&ApiCommand::from(HubCommand::StopSetup {})));
}

#[test]
fn member_view_shows_hub_workers_held_moving_and_hub_away_in_dark_and_light() {
    let mut state = live();
    state.now_ms = 1_798_365_900_000;
    state.this_machine = HubInfo {
        hub: false,
        name: "MacBook Air".into(),
        role: MachineRole::Member,
        ..Default::default()
    };
    state.features.settings.hub.connected = true;
    state.features.settings.hub.hub_name = Some("Mac Mini".into());
    state.apply_response(
        &ApiCommand::from(HubCommand::Workers {}),
        ApiResponse::Hub(HubReply::Workers(Box::new(HubWorkersResponse {
            hub_name: "Mac Mini".into(),
            reachable: true,
            as_of: Some("2026-12-27T10:05:00Z".into()),
            workers: vec![HubWorkerView {
                id: "studio".into(),
                name: "Studio Mac".into(),
                status: WorkerNodeStatus::Online,
                enabled: true,
                active_slots: 1,
                max_slots: 4,
                providers: vec!["claude".into()],
                ..Default::default()
            }],
            held: vec![HeldWorker {
                id: "old-box".into(),
                name: "Old Box".into(),
                unfinished_threads: 2,
                waiting_for: None,
            }],
        }))),
    );
    open_at(&mut state, SettingsSection::Workers);
    let mut app = harness(state);

    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "workers-hub", "label_contains": "Mac Mini" },
                { "op": "assert_absent", "test_id": "workers-hub-group" },
                { "op": "assert_node", "test_id": "hub-worker-role-studio", "label_contains": "Worker" },
                { "op": "assert_node", "test_id": "member-add-worker", "label_contains": "+ Add worker to Mac Mini", "disabled": false },
                { "op": "assert_node", "test_id": "hub-worker-studio", "label_contains": "Studio Mac" },
                { "op": "assert_absent", "test_id": "worker-open-terminal-studio" },
                { "op": "assert_node", "test_id": "workers-held", "label_contains": "Moving to Mac Mini" },
                { "op": "assert_node", "test_id": "worker-held-old-box", "label_contains": "2 threads to finish" }
            ]),
        );
    }
    shots(&mut app, "workers-member-online");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "member-add-worker" },
            { "op": "assert_node", "test_id": "workers-pair" }
        ]),
    );

    app.state_mut().apply_server_event(ServerEvent::HubWorkersUpdated(
        HubWorkersResponse {
            hub_name: "Mac Mini".into(),
            reachable: false,
            as_of: Some("2026-12-27T10:00:00Z".into()),
            workers: vec![HubWorkerView {
                id: "studio".into(),
                name: "Studio Mac".into(),
                status: WorkerNodeStatus::Online,
                enabled: true,
                active_slots: 1,
                max_slots: 4,
                ..Default::default()
            }],
            held: Vec::new(),
        },
    ));
    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "hub-status", "label_contains": "Hub away" },
                { "op": "assert_node", "test_id": "member-add-worker", "disabled": true },
                { "op": "assert_node", "test_id": "hub-worker-studio", "label_contains": "Studio Mac" },
                { "op": "assert_absent", "test_id": "workers-pair" }
            ]),
        );
    }
    shots(&mut app, "workers-member-away");
}

#[test]
fn worker_role_view_hides_pairing_list_and_transfer_in_dark_and_light() {
    let mut state = live();
    state.this_machine = HubInfo {
        hub: false,
        name: "Omarchy Box".into(),
        role: MachineRole::Worker,
        ..Default::default()
    };
    open_at(&mut state, SettingsSection::Workers);
    let mut app = harness(state);

    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "workers-role-worker", "label_contains": "This machine is a worker" },
                { "op": "assert_node", "test_id": "workers-role-worker-note", "label_contains": "Add workers on the hub." },
                { "op": "assert_absent", "test_id": "workers-pair" },
                { "op": "assert_absent", "test_id": "workers-list" },
                { "op": "assert_absent", "test_id": "hub-transfer" },
                { "op": "assert_absent", "test_id": "workers-hub" }
            ]),
        );
    }
    shots(&mut app, "workers-role-worker");
}

#[test]
fn hub_away_auto_prompts_before_starting_on_this_mac_while_explicit_local_works_immediately() {
    let mut state = live();
    state.chat = Some(Chat {
        id: "chat-1".into(),
        is_orchestrator: true,
        ..Default::default()
    });
    state.this_machine = HubInfo {
        hub: false,
        name: "MacBook Pro".into(),
        role: MachineRole::Member,
        ..Default::default()
    };
    state.features.settings.hub.connected = true;
    state.features.settings.hub.hub_name = Some("Mac Mini".into());
    state.apply_server_event(ServerEvent::HubWorkersUpdated(HubWorkersResponse {
        hub_name: "Mac Mini".into(),
        reachable: false,
        as_of: None,
        workers: vec![HubWorkerView {
            id: "studio".into(),
            name: "Studio Mac".into(),
            status: WorkerNodeStatus::Online,
            enabled: true,
            active_slots: 0,
            max_slots: 4,
            ..Default::default()
        }],
        held: Vec::new(),
    }));
    let mut app = harness(state);

    app.state_mut().composer_text = "Fix the login redirect".into();
    let effect = app.state_mut().apply_action(UiAction::SubmitComposer);
    assert!(effect.is_none(), "Auto submit while hub is away must not dispatch silently");

    for theme in ["Dark", "Light"] {
        run(
            &mut app,
            json!([
                { "op": "set_theme", "theme": theme },
                { "op": "assert_node", "test_id": "launcher-hub-away", "label_contains": "Mac Mini is away" },
                { "op": "assert_node", "test_id": "launcher-hub-away-start-local", "label_contains": "Start on this Mac" }
            ]),
        );
    }
    shots(&mut app, "launcher-hub-away");

    app.take_effects();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-hub-away-start-local" },
            { "op": "assert_absent", "test_id": "launcher-hub-away" }
        ]),
    );
    let started_local = app.take_effects().into_iter().any(|effect| match effect {
        BackendEffect::Stream(stream) => matches!(
            *stream,
            StreamCommand::Orchestrator { body, .. } if body.requested_node_id.as_deref() == Some("local")
        ),
        _ => false,
    });
    assert!(started_local, "clicking Start on this Mac must submit with requested_node_id=local");

    app.state_mut().apply_action(roger_core::ComposerAction::SetNode(Some("local".into())).into());
    app.state_mut().composer_text = "Run locally right now".into();
    let direct_local = app.state_mut().apply_action(UiAction::SubmitComposer);
    assert!(
        app.state().features.composer.hub_away_prompt.is_none(),
        "explicit local must not show hub-away prompt"
    );
    assert!(
        direct_local.is_some() || !app.state().features.composer.queue.is_empty(),
        "explicit local must submit or queue immediately"
    );
}

#[test]
fn member_connecting_or_unprobed_startup_does_not_prompt_hub_away() {
    let mut state = live();
    state.chat = Some(Chat {
        id: "chat-1".into(),
        is_orchestrator: true,
        ..Default::default()
    });
    state.features.settings.hub.connected = true;
    state.features.settings.hub.hub_name = Some("Raspberry Pi 5".into());
    state.apply_bootstrap(StateSnapshotBundle {
        this_machine: HubInfo {
            hub: false,
            name: "MacBook Pro".into(),
            role: MachineRole::NotSetUp,
            ..Default::default()
        },
        hub_workers: HubWorkersResponse {
            hub_name: String::new(),
            reachable: false,
            as_of: None,
            workers: Vec::new(),
            held: Vec::new(),
        },
        orchestrator: OrchestratorSnapshot {
            chat: Some(Chat {
                id: "chat-1".into(),
                is_orchestrator: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    });
    state.apply_hub_event(roger_state::HubEvent::SyncStatusUpdated {
        status: SyncStatus {
            on: true,
            hub_name: Some("Raspberry Pi 5".into()),
            state: SyncState::Connecting,
            ..Default::default()
        },
    });

    assert!(
        !state.is_member_hub_away(),
        "startup bootstrap before sync connects and SyncState::Connecting must not mark hub away"
    );
    assert!(!state.features.settings.hub.is_unreachable());

    state.composer_text = "Start a thread right after reload".into();
    let dispatched = state.apply_action(UiAction::SubmitComposer);
    assert!(
        state.features.composer.hub_away_prompt.is_none(),
        "Auto submit while connecting must not show the hub-away prompt"
    );
    assert!(
        dispatched.is_some(),
        "Auto submit while connecting should dispatch to the backend"
    );

    state.apply_hub_event(roger_state::HubEvent::SyncStatusUpdated {
        status: SyncStatus {
            on: true,
            hub_name: Some("Raspberry Pi 5".into()),
            state: SyncState::Unreachable,
            ..Default::default()
        },
    });
    assert!(state.is_member_hub_away());
    assert!(state.features.settings.hub.is_unreachable());
}

#[test]
fn workers_collapsed_and_expanded_cards_with_hub_toggle() {
    use roger_state::{HubEvent, HubProbeOutcome};

    let mut state = seeded();
    state.this_machine.hub = false;
    state.this_machine.role = MachineRole::Member;
    state.apply_hub_event(HubEvent::ConnectFinished {
        address: "http://100.64.1.2:47821".into(),
        outcome: HubProbeOutcome::Connected(HubInfo {
            hub: true,
            name: "Studio Hub".into(),
            machine_id: "hub-1".into(),
            version: "0.1.0".into(),
            commit: Some("abcdef1".into()),
            no_project_work: false,
            ..Default::default()
        }),
        saved_token: true,
        at_ms: 1_798_365_900_000,
    });
    state.workers = vec![
        WorkerNodeView {
            id: "mini".into(),
            name: "Mac Mini".into(),
            tailscale_url: "http://100.64.1.10:47822".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            config_in_sync: true,
            no_project_work: false,
            max_slots_override: Some(4),
            capabilities: WorkerCapabilities {
                hostname: Some("mac-mini.local".into()),
                cpu_model: Some("Apple M4 Pro".into()),
                supports_terminal: true,
                ..Default::default()
            },
            telemetry: WorkerTelemetry {
                active_slots: 1,
                cpu_pct: 22.0,
                ram_pct: 48.0,
                ram_used_gb: 23.0,
                ram_total_gb: 48.0,
                ..Default::default()
            },
            ..Default::default()
        },
        WorkerNodeView {
            id: "pi".into(),
            name: "Raspberry Pi".into(),
            tailscale_url: "http://100.64.1.11:47822".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            config_in_sync: true,
            no_project_work: true,
            capabilities: WorkerCapabilities {
                hostname: Some("pi5.local".into()),
                cpu_model: Some("ARM Cortex-A76".into()),
                supports_terminal: true,
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    open_at(&mut state, SettingsSection::Workers);

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 1400.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "hub-no-project-work" },
            { "op": "assert_node", "test_id": "local-no-project-work" },
            { "op": "assert_node", "test_id": "worker-slots-summary-mini", "label_contains": "1/4" },
            { "op": "assert_node", "test_id": "worker-slots-summary-pi", "label_contains": "0 · Auto" },
            { "op": "assert_node", "test_id": "worker-no-project-work-mini" },
            { "op": "assert_node", "test_id": "worker-no-project-work-pi" },
            { "op": "assert_absent", "test_id": "worker-autosync-mini" },
            { "op": "assert_absent", "test_id": "worker-autosync-pi" }
        ]),
    );
    let hub_action = clicked(&mut app, "hub-no-project-work");
    assert_eq!(
        hub_action,
        UiAction::Run(Box::new(ApiCommand::from(HubCommand::SetProjectWork {
            no_project_work: true
        })))
    );
    app.state_mut().apply_response(
        &ApiCommand::from(HubCommand::SetProjectWork {
            no_project_work: true,
        }),
        ApiResponse::Hub(HubReply::SetProjectWork(Box::new(HubInfo {
            hub: true,
            name: "Studio Hub".into(),
            machine_id: "hub-1".into(),
            version: "0.1.0".into(),
            commit: Some("abcdef1".into()),
            no_project_work: true,
            ..Default::default()
        }))),
    );
    shots(&mut app, "workers-hub-and-collapsed");

    let top = app
        .render_frame()
        .unwrap()
        .ui_tree
        .find_by_test_id("workers-list")
        .unwrap()
        .bounds
        .y;
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": "settings-scroll-workers", "dy": top - 120.0 }]),
    );
    shots(&mut app, "workers-collapsed-list");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "worker-toggle-mini" },
            { "op": "assert_node", "test_id": "worker-autosync-mini" },
            { "op": "assert_node", "test_id": "worker-metric-running-mini" },
            { "op": "assert_absent", "test_id": "worker-autosync-pi" }
        ]),
    );
    shots(&mut app, "workers-expanded-list");
}

#[test]
fn machines_tab_hub_collapsed_and_expanded_with_client_and_phone_view() {
    use roger_state::{HubEvent, HubProbeOutcome};

    let mut state = seeded();
    state.this_machine = HubInfo {
        hub: false,
        name: "MacBook Pro".into(),
        machine_id: "client-1".into(),
        version: "0.2.0".into(),
        commit: Some("1234567".into()),
        no_project_work: false,
        ..Default::default()
    };
    state.apply_hub_event(HubEvent::ConnectFinished {
        address: "http://100.64.1.2:47821".into(),
        outcome: HubProbeOutcome::Connected(HubInfo {
            hub: true,
            name: "Studio Hub".into(),
            machine_id: "hub-1".into(),
            version: "0.2.0".into(),
            commit: Some("abcdef1".into()),
            no_project_work: false,
            ..Default::default()
        }),
        saved_token: true,
        at_ms: 1_798_365_900_000,
    });
    state.features.settings.hub.update = Some(hub_update(HubUpdateState::UpToDate, None));
    state.workers = vec![WorkerNodeView {
        id: "mini".into(),
        name: "Mac Mini".into(),
        tailscale_url: "http://100.64.1.10:47822".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        config_in_sync: true,
        max_slots_override: Some(4),
        capabilities: WorkerCapabilities {
            supports_terminal: true,
            ..Default::default()
        },
        ..Default::default()
    }];
    open_at(&mut state, SettingsSection::Workers);

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 900.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "settings-nav-workers", "label_contains": "Machines" },
            { "op": "assert_node", "test_id": "workers-list" },
            { "op": "assert_node", "test_id": "workers-hub" },
            { "op": "assert_node", "test_id": "hub-status", "label_contains": "Connected to Studio Hub" },
            { "op": "assert_node", "test_id": "worker-mini" },
            { "op": "assert_node", "test_id": "machine-client", "label_contains": "MacBook Pro" },
            { "op": "assert_node", "test_id": "local-no-project-work" },
            { "op": "assert_absent", "test_id": "hub-connect" },
            { "op": "assert_absent", "test_id": "hub-follow-main" },
            { "op": "assert_absent", "test_id": "hub-pair-phone" },
            { "op": "assert_absent", "test_id": "client-open-terminal" }
        ]),
    );

    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "worker-role-mini", "label_contains": "Worker" }]),
    );
    let frame = app.render_frame().unwrap();
    let y = |id: &str| frame.ui_tree.find_by_test_id(id).unwrap().bounds.y;
    assert!(
        y("machine-client") < y("workers-hub") && y("workers-hub") < y("worker-mini"),
        "machines should be ordered this Mac, hub, workers"
    );
    let list_y = y("workers-list");
    let routing_y = frame
        .ui_tree
        .find_by_test_id("workers-routing")
        .unwrap()
        .bounds
        .y;
    assert!(list_y < routing_y, "machines list should appear above routing");

    let hub_h = frame.ui_tree.find_by_test_id("workers-hub").unwrap().bounds.height;
    let worker_h = frame.ui_tree.find_by_test_id("worker-mini").unwrap().bounds.height;
    let client_h = frame
        .ui_tree
        .find_by_test_id("machine-client")
        .unwrap()
        .bounds
        .height;
    assert!(
        (hub_h - worker_h).abs() <= 4.0,
        "collapsed hub height ({hub_h}) should match worker card height ({worker_h})"
    );
    assert!(
        (client_h - worker_h).abs() <= 4.0,
        "collapsed client height ({client_h}) should match worker card height ({worker_h})"
    );
    shots(&mut app, "machines-collapsed");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "hub-toggle" },
            { "op": "assert_node", "test_id": "hub-connect" },
            { "op": "assert_node", "test_id": "hub-disconnect" },
            { "op": "assert_node", "test_id": "hub-test" },
            { "op": "assert_node", "test_id": "hub-follow-main" },
            { "op": "assert_node", "test_id": "hub-pair-phone" },
            { "op": "assert_node", "test_id": "workers-hub-open-terminal" },
            { "op": "click", "test_id": "client-machine-toggle" },
            { "op": "assert_node", "test_id": "client-open-terminal" },
            { "op": "assert_node", "test_id": "client-build-info", "label_contains": "v0.2.0 · 1234567" }
        ]),
    );
    shots(&mut app, "machines-expanded");

    app.set_viewport(Size::new(390.0, 844.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workers-hub" },
            { "op": "assert_node", "test_id": "worker-mini" },
            { "op": "assert_absent", "test_id": "machine-client" }
        ]),
    );
}
