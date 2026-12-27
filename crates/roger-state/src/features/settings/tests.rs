use super::*;
use crate::logic::integrations::engine_setup::{build_tier_picker, saved_tier_choices, TierId};
use crate::{ApiError, ConnectionStatus};
use roger_core::{
    AppUpdateState, AppUpdateStatus, KeyCode, Modifiers, NativeAction, NativeEvent,
    SettingsAction as S, SetupAction, SetupStep, TierPick, UiCommand,
};
use roger_protocol::{
    AgentStatusView, ApiCommand, ApiResponse, AppSettings, McpReply, McpServerConfig, McpSignInUrl,
    ModelPreset, ProviderModelOption, SettingsReply, SetupEngine, SetupStatus, TierChoice,
    WorkerNodeStatus, WorkerNodeView, WorkerReply,
};
use serde_json::json;

fn live() -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:1", false);
    state.connection = ConnectionStatus::Connected;
    state.prefs_writable = true;
    state.apply_app_settings(AppSettings::default());
    state.take_effects();
    state
}

fn opened(section: SettingsSection) -> AppState {
    let mut state = live();
    state.apply_action(UiAction::OpenSettings(section));
    state.take_effects();
    state
}

fn act(state: &mut AppState, action: impl Into<UiAction>) -> Vec<BackendEffect> {
    let first = state.apply_action(action.into());
    first.into_iter().chain(state.take_effects()).collect()
}

fn typed(state: &mut AppState, id: &str, text: &str) {
    state.apply_action(UiAction::InputChanged {
        id: id.into(),
        text: text.into(),
    });
}

fn commands(effects: Vec<BackendEffect>) -> Vec<ApiCommand> {
    effects
        .into_iter()
        .flat_map(|effect| match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        })
        .collect()
}

fn keys_of(effects: Vec<BackendEffect>) -> Vec<String> {
    commands(effects).iter().map(ApiCommand::key).collect()
}

fn only(effects: Vec<BackendEffect>) -> ApiCommand {
    let mut commands = commands(effects);
    assert_eq!(commands.len(), 1, "{commands:?}");
    commands.remove(0)
}

fn chord(key: char) -> S {
    S::KeyPressed {
        key: KeyCode::Char(key),
        modifiers: Modifiers {
            cmd: true,
            shift: true,
            ctrl: !cfg!(target_os = "macos"),
            alt: false,
        },
    }
}

fn server(id: &str) -> McpServerConfig {
    McpServerConfig {
        id: id.into(),
        name: "Docs".into(),
        transport: "http".into(),
        url: "https://docs.example.com/mcp".into(),
        enabled: false,
        agents: vec!["claude".into()],
        repos: vec!["/repos/shop".into()],
        oauth: true,
        ..Default::default()
    }
}

#[test]
fn opening_a_section_reads_what_only_it_shows() {
    let mut state = live();
    let effects = act(
        &mut state,
        UiAction::OpenSettings(SettingsSection::McpServers),
    );
    assert_eq!(
        keys_of(effects),
        [
            "GET /api/mcp",
            "GET /api/mcp/discover",
            "GET /api/workspace-trust",
            "GET /api/mcp/sign-in",
        ]
        .map(String::from)
    );
    let workers = act(
        &mut state,
        UiAction::SelectSettingsSection(SettingsSection::Workers),
    );
    assert!(matches!(
        only(workers),
        ApiCommand::Worker(WorkerCommand::List {})
    ));
}

#[test]
fn searching_reads_every_section_once() {
    let mut state = opened(SettingsSection::General);
    typed(&mut state, "settings-search", "w");
    assert!(commands(state.take_effects())
        .iter()
        .any(|c| matches!(c, ApiCommand::Worker(WorkerCommand::List {}))));
    typed(&mut state, "settings-search", "wo");
    assert!(state.take_effects().is_empty());
}

#[test]
fn a_change_is_saved_and_the_demo_only_shows_it() {
    let mut state = opened(SettingsSection::General);
    let patch = json!({ "send_with_cmd_enter": true });
    let effects = act(&mut state, S::Patch(patch.clone()));
    assert_eq!(
        only(effects),
        ApiCommand::Settings(SettingsCommand::Patch { patch })
    );

    let mut demo = AppState::demo();
    let effects = act(&mut demo, S::Patch(json!({ "send_with_cmd_enter": true })));
    assert!(effects.is_empty());
    assert!(demo.settings.unwrap().send_with_cmd_enter);
}

#[test]
fn a_delete_sends_the_item_it_named() {
    let mut state = opened(SettingsSection::Agents);
    act(&mut state, S::Confirm(Some("agent:mine".into())));
    assert_eq!(
        state.features.settings.draft.confirming.as_deref(),
        Some("agent:mine")
    );
    let effects = act(&mut state, S::DeleteAgent("mine".into()));
    assert_eq!(
        only(effects),
        SettingsCommand::DeleteAgent { id: "mine".into() }.into()
    );
    assert_eq!(state.features.settings.draft.confirming, None);
    assert_eq!(
        only(act(&mut state, S::DeleteMcp("docs".into()))),
        McpCommand::DeleteServer { id: "docs".into() }.into()
    );
    assert_eq!(
        only(act(&mut state, S::DeleteWorker("w1".into()))),
        WorkerCommand::Delete { id: "w1".into() }.into()
    );
    assert_eq!(
        only(act(&mut state, S::ClearRoutingFeedback)),
        TaskCommand::ClearRoutingFeedback {}.into()
    );

    let preset = |id: &str| ModelPreset {
        id: id.into(),
        name: id.into(),
        ..Default::default()
    };
    state.settings.as_mut().unwrap().model_presets = vec![preset("a"), preset("b")];
    let effects = act(&mut state, S::DeletePreset("a".into()));
    assert_eq!(
        only(effects),
        SettingsCommand::Patch {
            patch: json!({ "model_presets": [preset("b")] })
        }
        .into()
    );
}

#[test]
fn a_new_shortcut_is_recorded_checked_and_saved() {
    let mut state = opened(SettingsSection::Shortcuts);
    let effects = act(&mut state, S::ShowShortcutForm(true));
    assert!(effects.contains(&BackendEffect::Ui(UiCommand::Focus {
        id: "shortcut-new-keys".into()
    })));
    assert!(state.is_recording_shortcut());

    act(
        &mut state,
        UiAction::KeyCaptured {
            id: "record".into(),
            key: KeyCode::Char('j'),
            modifiers: Modifiers::default(),
        },
    );
    let draft = &state.features.settings.draft;
    assert!(draft.record_error.as_ref().unwrap().starts_with("Include"));
    assert!(state.is_recording_shortcut());

    act(&mut state, chord('j'));
    assert!(!state.is_recording_shortcut());
    let keys = state.features.settings.draft.new_shortcut.clone().unwrap();
    assert!(keys.keys.ends_with("Shift+J"), "{}", keys.keys);

    let effects = act(&mut state, S::SaveNewShortcut);
    assert!(effects.contains(&BackendEffect::SavePrefs));
    assert_eq!(state.prefs.shortcuts.len(), 1);
    assert!(state.features.settings.draft.new_shortcut.is_none());

    act(&mut state, S::ShowShortcutForm(true));
    act(&mut state, chord('j'));
    let draft = &state.features.settings.draft;
    assert!(draft
        .record_error
        .as_ref()
        .unwrap()
        .ends_with("is already used by Toggle theme."));
    assert!(draft.new_shortcut.as_ref().unwrap().keys.is_empty());
    assert!(state.is_recording_shortcut());

    let palette = UiAction::KeyCaptured {
        id: "record".into(),
        key: KeyCode::Char('k'),
        modifiers: Modifiers {
            cmd: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Modifiers::default()
        },
    };
    act(&mut state, palette);
    let error = state.features.settings.draft.record_error.clone().unwrap();
    assert!(
        error.ends_with("is already used by Search & commands."),
        "{error}"
    );

    act(&mut state, S::SaveNewShortcut);
    assert_eq!(state.prefs.shortcuts.len(), 1);
}

#[test]
fn a_shortcut_can_be_rebound_disabled_and_removed() {
    let mut state = opened(SettingsSection::Shortcuts);
    state.tick(1_000);
    let save = |id: Option<&str>, keys: &str, enabled| S::SaveShortcut {
        id: id.map(String::from),
        keys: keys.into(),
        command: "search".into(),
        enabled,
    };
    act(&mut state, save(None, "CommandOrControl+Shift+1", true));
    let id = state.prefs.shortcuts[0].id.clone();
    act(&mut state, S::Record(RecordTarget::Shortcut(id.clone())));
    act(&mut state, chord('9'));
    assert!(state.prefs.shortcuts[0].keys.ends_with("Shift+9"));
    let keys = state.prefs.shortcuts[0].keys.clone();
    act(&mut state, save(Some(&id), &keys, false));
    assert!(!state.prefs.shortcuts[0].enabled);
    act(&mut state, S::RemoveShortcut(id));
    assert!(state.prefs.shortcuts.is_empty());
}

#[test]
fn escape_stops_recording_and_quick_entry_keys_go_to_the_system() {
    let mut state = opened(SettingsSection::General);
    act(&mut state, S::Record(RecordTarget::QuickEntry));
    act(
        &mut state,
        S::KeyPressed {
            key: KeyCode::Escape,
            modifiers: Modifiers::default(),
        },
    );
    assert!(!state.is_recording_shortcut());

    act(&mut state, S::Record(RecordTarget::QuickEntry));
    let effects = act(&mut state, chord(' '));
    assert!(matches!(
        effects.as_slice(),
        [BackendEffect::Native(NativeAction::SetQuickEntry { enabled: None, shortcut: Some(keys) })]
            if keys.ends_with("Shift+Space")
    ));
}

#[test]
fn revoking_removes_saved_and_session_rules() {
    let mut state = opened(SettingsSection::Approvals);
    state.chat = Some(roger_protocol::Chat {
        id: "c1".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    });
    let rule = |id: &str, scope| crate::approvals::ApprovalRule {
        id: id.into(),
        project_id: "p1".into(),
        project_name: "Shop".into(),
        tool_key: format!("execute:{id}"),
        label: id.into(),
        scope,
        created_at: String::new(),
    };
    state.prefs.approvals = vec![rule("saved", crate::approvals::ApprovalScope::Always)];
    state.features.cards.session_rules =
        vec![rule("session", crate::approvals::ApprovalScope::Session)];
    let effects = act(&mut state, S::RevokeApproval("saved".into()));
    assert!(effects.contains(&BackendEffect::SavePrefs));
    assert!(state.saved_approval_rules().is_empty());
    assert_eq!(state.session_approval_rules().len(), 1);
    act(&mut state, S::RevokeProjectApprovals("p1".into()));
    assert!(state.session_approval_rules().is_empty());
}

#[test]
fn a_new_agent_is_checked_sent_and_the_form_cleared() {
    let mut state = opened(SettingsSection::Agents);
    assert!(act(&mut state, S::SubmitAgent).is_empty());
    assert_eq!(
        state.features.settings.draft.agent_error.as_deref(),
        Some("ID, Name, and Command are required.")
    );
    typed(&mut state, field::AGENT_ID, " mine ");
    typed(&mut state, field::AGENT_NAME, "Mine");
    typed(&mut state, field::AGENT_COMMAND, "my-acp");
    typed(&mut state, field::AGENT_ARGS, "--stdio   --quiet");
    let command = only(act(&mut state, S::SubmitAgent));
    let ApiCommand::Settings(SettingsCommand::CreateAgent { body }) = &command else {
        panic!("{command:?}");
    };
    assert_eq!(body.id, "mine");
    assert_eq!(body.args, ["--stdio", "--quiet"]);
    assert_eq!(body.transport, "acp");
    assert!(body.enabled);

    let error = ApiError::local("That ID is taken");
    state.apply_failure(&command, &error);
    assert_eq!(
        state.features.settings.draft.agent_error.as_deref(),
        Some("That ID is taken")
    );
    assert_eq!(state.field_text(field::AGENT_NAME), "Mine");

    state.apply_response(
        &command,
        ApiResponse::Settings(SettingsReply::CreateAgent(Box::new(AgentStatusView {
            id: "mine".into(),
            name: "Mine".into(),
            ..Default::default()
        }))),
    );
    assert_eq!(state.field_text(field::AGENT_NAME), "");
    assert_eq!(state.status_toast.as_deref(), Some("Added agent Mine"));
}

#[test]
fn the_server_form_says_what_is_missing() {
    let mut state = opened(SettingsSection::McpServers);
    let error = |state: &mut AppState| {
        assert!(act(state, S::SubmitMcp).is_empty());
        state.features.settings.draft.mcp.error.clone().unwrap()
    };
    assert_eq!(error(&mut state), "Server ID is required.");
    typed(&mut state, field::MCP_ID, "docs");
    assert_eq!(
        error(&mut state),
        "Command is required for stdio MCP servers."
    );
    act(&mut state, S::SetMcpTransport("sse".into()));
    assert_eq!(
        error(&mut state),
        "URL is required for HTTP/SSE MCP servers."
    );
    act(&mut state, S::SetMcpJson(true));
    assert_eq!(error(&mut state), "Paste an mcpServers JSON object first.");
    typed(&mut state, field::MCP_JSON, "{nope");
    assert!(error(&mut state).starts_with("Invalid JSON: "));
    typed(&mut state, field::MCP_JSON, r#"{"mcpServers":{}}"#);
    assert_eq!(
        only(act(&mut state, S::SubmitMcp)),
        McpCommand::Import {
            payload: json!({ "mcpServers": {} })
        }
        .into()
    );
}

#[test]
fn a_new_server_sends_its_keys_as_lines_say() {
    let mut state = opened(SettingsSection::McpServers);
    typed(&mut state, field::MCP_ID, "files");
    typed(&mut state, field::MCP_COMMAND, "npx");
    typed(&mut state, field::MCP_ARGS, "-y server");
    typed(&mut state, field::MCP_ENV, "# note\nA=1\nB = two=2\nbroken");
    let ApiCommand::Mcp(McpCommand::CreateServer { body }) = only(act(&mut state, S::SubmitMcp))
    else {
        panic!("not a create");
    };
    assert_eq!(body.name, "files");
    assert_eq!(body.env.len(), 2);
    assert_eq!(body.env["B"], "two=2");
    assert!(body.enabled && body.headers.is_empty() && body.url.is_empty());
}

#[test]
fn editing_a_server_keeps_what_the_form_does_not_show() {
    let mut state = opened(SettingsSection::McpServers);
    state.mcp_servers = vec![server("docs")];
    let effects = act(&mut state, S::EditMcp("docs".into()));
    assert!(effects.contains(&BackendEffect::Ui(UiCommand::Focus {
        id: field::MCP_NAME.into()
    })));
    assert_eq!(
        state.field_text(field::MCP_URL),
        "https://docs.example.com/mcp"
    );

    let body = |state: &mut AppState| match only(act(state, S::SubmitMcp)) {
        ApiCommand::Mcp(McpCommand::CreateServer { body }) => body,
        other => panic!("{other:?}"),
    };
    let same = body(&mut state);
    assert!(same.oauth && !same.enabled);
    assert_eq!(same.agents, ["claude"]);
    assert_eq!(same.repos, ["/repos/shop"]);

    state.requests = Default::default();
    typed(&mut state, field::MCP_URL, "https://other.example.com/mcp");
    let moved = body(&mut state);
    assert!(!moved.oauth, "a sign-in belongs to its address");

    state.apply_response(
        &McpCommand::CreateServer { body: moved }.into(),
        ApiResponse::Mcp(McpReply::CreateServer(Box::new(server("docs")))),
    );
    assert_eq!(state.features.settings.draft.mcp.editing, None);
    assert_eq!(state.field_text(field::MCP_URL), "");
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Updated MCP server Docs")
    );
}

#[test]
fn a_found_server_is_added_as_found() {
    let mut state = opened(SettingsSection::McpServers);
    state.features.settings.discovered_mcp_servers = vec![DiscoveredMcpServer {
        config: server("found"),
        ..Default::default()
    }];
    let command = only(act(&mut state, S::ImportDiscovered("found".into())));
    let ApiCommand::Mcp(McpCommand::CreateServer { body }) = &command else {
        panic!("{command:?}");
    };
    assert_eq!((body.id.as_str(), body.enabled), ("found", true));
    state.apply_response(
        &command,
        ApiResponse::Mcp(McpReply::CreateServer(Box::new(server("found")))),
    );
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Imported MCP server Docs")
    );
}

#[test]
fn a_setup_card_closes_settings_once_it_exists() {
    let mut state = opened(SettingsSection::McpServers);
    assert!(act(&mut state, S::SetUpWithCard).is_empty());
    assert_eq!(
        state.features.settings.draft.card_error.as_deref(),
        Some("Enter the name of the service first.")
    );
    typed(&mut state, field::MCP_CARD, "Notion");
    let command = only(act(&mut state, S::SetUpWithCard));
    assert!(state.settings_open);
    state.apply_response(
        &command,
        ApiResponse::Mcp(McpReply::CreateSetup(Box::default())),
    );
    assert!(!state.settings_open);
}

#[test]
fn a_sign_in_link_is_opened_in_the_browser() {
    let mut state = opened(SettingsSection::McpServers);
    state.apply_response(
        &McpCommand::StartSignIn {
            server: "docs".into(),
        }
        .into(),
        ApiResponse::Mcp(McpReply::StartSignIn(Box::new(McpSignInUrl {
            url: "https://auth.example.com/x".into(),
        }))),
    );
    assert!(state
        .take_effects()
        .contains(&BackendEffect::Native(NativeAction::OpenExternal(
            "https://auth.example.com/x".into()
        ))));
}

#[test]
fn pairing_checks_the_form_and_reports_the_answer_in_place() {
    let mut state = opened(SettingsSection::Workers);
    assert!(act(&mut state, S::PairWorker).is_empty());
    assert!(state.features.settings.draft.pair_error.is_some());
    typed(&mut state, field::WORKER_NAME, "Studio");
    typed(&mut state, field::WORKER_URL, "http://100.1.2.3:47822");
    typed(&mut state, field::WORKER_TOKEN, "pair-secret");
    act(&mut state, S::SetPairAutoSync(false));
    let command = only(act(&mut state, S::PairWorker));
    let ApiCommand::Worker(WorkerCommand::Pair { body }) = &command else {
        panic!("{command:?}");
    };
    assert_eq!(body.pairing_token, "pair-secret");
    assert!(!body.auto_sync_configs);

    state.apply_failure(&command, &ApiError::local("No worker answered"));
    assert_eq!(
        state.features.settings.draft.pair_error.as_deref(),
        Some("No worker answered")
    );
    let worker = WorkerNodeView {
        id: "w1".into(),
        name: "Studio".into(),
        status: WorkerNodeStatus::Online,
        ..Default::default()
    };
    state.apply_response(
        &command,
        ApiResponse::Worker(WorkerReply::Pair(Box::new(worker.clone()))),
    );
    assert_eq!(state.field_text(field::WORKER_TOKEN), "");
    assert_eq!(state.workers.len(), 1);

    state.apply_response(
        &WorkerCommand::Test { id: "w1".into() }.into(),
        ApiResponse::Worker(WorkerReply::Test(Box::new(worker))),
    );
    assert_eq!(state.status_toast.as_deref(), Some("Studio: Online"));
}

#[test]
fn each_changed_credential_is_saved_alone_and_never_named() {
    let mut state = opened(SettingsSection::Integrations);
    assert!(act(&mut state, S::SaveCredentials).is_empty());
    typed(&mut state, field::LINEAR_KEY, " lin_api_secret ");
    typed(&mut state, field::SLACK_TOKEN, "xoxp-secret");
    act(&mut state, S::ToggleReveal(field::LINEAR_KEY.into()));
    assert_eq!(state.features.settings.draft.revealed, [field::LINEAR_KEY]);
    let sent = commands(act(&mut state, S::SaveCredentials));
    let patches = [
        json!({ "linear_api_key": "lin_api_secret" }),
        json!({ "slack_user_token": "xoxp-secret" }),
    ];
    assert_eq!(
        sent,
        patches.map(|patch| ApiCommand::from(SettingsCommand::Patch { patch }))
    );

    let mut saved = AppSettings {
        linear_api_key: "lin_api_secret".into(),
        ..Default::default()
    };
    let answer =
        |saved: &AppSettings| ApiResponse::Settings(SettingsReply::Patch(Box::new(saved.clone())));
    state.apply_response(&sent[0], answer(&saved));
    assert_eq!(state.field_text(field::SLACK_TOKEN), "xoxp-secret");
    saved.slack_user_token = "xoxp-secret".into();
    state.apply_response(&sent[1], answer(&saved));
    assert_eq!(state.field_text(field::SLACK_TOKEN), "");
    assert_eq!(state.settings_field(field::SLACK_TOKEN), "xoxp-secret");
    assert_eq!(state.status_toast.as_deref(), Some("API credentials saved"));
}

#[test]
fn a_cli_path_is_saved_once_typing_stops_or_the_window_closes() {
    let mut state = opened(SettingsSection::Providers);
    state.tick(1_000);
    state.take_effects();
    typed(&mut state, field::CLAUDE_PATH, "/opt/claude");
    let patch = ApiCommand::from(SettingsCommand::Patch {
        patch: json!({ "claude_cli_path": "/opt/claude" }),
    });
    let mut sent = Vec::new();
    for at in [2_000, 3_000, 4_000] {
        state.tick(at);
        sent.extend(commands(state.take_effects()));
    }
    assert_eq!(sent.iter().filter(|c| **c == patch).count(), 1);

    let mut state = opened(SettingsSection::Providers);
    typed(&mut state, field::CLAUDE_PATH, "/opt/claude");
    assert!(commands(act(&mut state, UiAction::CloseSettings)).contains(&patch));
    assert_eq!(state.field_text(field::CLAUDE_PATH), "");
}

#[test]
fn closing_forgets_what_was_typed() {
    let mut state = opened(SettingsSection::Agents);
    typed(&mut state, field::AGENT_NAME, "Mine");
    act(&mut state, S::SelectProfile(FallbackProfile::ClaudeLimit));
    act(&mut state, S::NamePreset(true));
    act(&mut state, UiAction::CloseSettings);
    assert_eq!(state.field_text(field::AGENT_NAME), "");
    let draft = &state.features.settings.draft;
    assert_eq!(draft.profile, FallbackProfile::ClaudeLimit);
    assert!(!draft.naming_preset);
}

fn engine(id: &str, models: &[&str]) -> SetupEngine {
    SetupEngine {
        id: id.into(),
        name: id.into(),
        builtin: true,
        models: models
            .iter()
            .map(|model| ProviderModelOption {
                id: (*model).into(),
                name: (*model).into(),
                ..Default::default()
            })
            .collect(),
        default_model: models[0].into(),
        ..Default::default()
    }
}

fn pick_model(state: &AppState, tier: TierId, model: &str) -> TierPick {
    let catalog = state.tier_catalog();
    let choice = TierChoice {
        agent: "claude".into(),
        model: model.into(),
    };
    TierPick::Model {
        tier: tier.as_str().into(),
        option: build_tier_picker(tier, &choice, &catalog).value,
    }
}

fn setting_up() -> AppState {
    let mut state = live();
    state.receive_setup_status(SetupStatus {
        ready: true,
        engines: vec![engine("claude", &["opus", "sonnet", "haiku"])],
        ..Default::default()
    });
    state.apply_action(UiAction::OpenSetup(SetupStep::Engines));
    state.take_effects();
    state
}

#[test]
fn setup_saves_the_models_shown_and_closes_on_the_answer() {
    let mut state = setting_up();
    act(&mut state, SetupAction::ChooseModels);
    assert_eq!(state.setup_step, SetupStep::Models);
    let pick = pick_model(&state, TierId::Main, "sonnet");
    act(&mut state, SetupAction::Pick(pick));
    let command = only(act(&mut state, SetupAction::Save));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = &command else {
        panic!("{command:?}");
    };
    let main = patch["orchestration_main_model"].as_str().unwrap();
    assert!(main.starts_with("sonnet"), "{main}");
    assert_eq!(patch["orchestration_main_agent"], "claude");
    assert!(patch["orchestration_sub_model"].is_string());
    assert!(patch["onboarding_completed_at"].is_string());

    state.apply_failure(&command, &ApiError::local("Disk full"));
    assert!(state.setup_open && state.features.setup.save_failed);

    let command = only(act(&mut state, SetupAction::Save));
    state.apply_response(
        &command,
        ApiResponse::Settings(SettingsReply::Patch(Box::default())),
    );
    assert!(!state.setup_open);
}

#[test]
fn setup_can_go_back_to_the_recommended_models_or_a_preset() {
    let mut state = setting_up();
    act(&mut state, SetupAction::ChooseModels);
    act(&mut state, SetupAction::UseRecommended);
    let recommended = state.setup_selections().unwrap();
    let chat = &recommended.get(TierId::Chat).choice;
    let modeling = &recommended.get(TierId::Modeling3d).choice;
    let preset = state.model_presets(chat, modeling)[0].clone();
    let other = if chat.model == "haiku" {
        "opus"
    } else {
        "haiku"
    };
    let pick = pick_model(&state, TierId::Chat, other);
    act(&mut state, SetupAction::Pick(pick));
    assert_ne!(state.setup_selections().unwrap(), recommended);
    act(&mut state, SetupAction::ApplyPreset(preset.id.clone()));
    let applied = state.setup_selections().unwrap();
    for (tier, row) in applied.iter() {
        assert_eq!(&row.choice, tier.choice(&preset.choices));
    }
    act(&mut state, SetupAction::ShowOtherTools(true));
    assert_eq!(state.features.setup.show_other_tools, Some(true));
}

#[test]
fn a_tier_pick_saves_that_tier_and_a_fallback_saves_its_profile() {
    let mut state = setting_up();
    state.features.settings.provider_limits = Some(Default::default());
    let pick = pick_model(&state, TierId::Sub, "opus");
    let command = only(act(
        &mut state,
        S::PickTier {
            profile: FallbackProfile::All,
            pick,
        },
    ));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = command else {
        panic!("not a patch");
    };
    let sub = patch["orchestration_sub_model"].as_str().unwrap();
    assert!(sub.starts_with("opus"), "{sub}");
    assert_eq!(patch.as_object().unwrap().len(), 2);

    assert_eq!(
        only(act(
            &mut state,
            S::ResetFallback(FallbackProfile::ClaudeLimit)
        )),
        SettingsCommand::Patch {
            patch: json!({ "fallback_on_claude_limit": {} })
        }
        .into()
    );
}

#[test]
fn a_preset_is_saved_under_its_name_and_updated_in_place() {
    let mut state = setting_up();
    state.tick(5_000);
    state.take_effects();
    assert!(act(&mut state, S::SavePreset).is_empty());
    act(&mut state, S::NamePreset(true));
    typed(&mut state, field::PRESET_NAME, " Nights ");
    let command = only(act(&mut state, S::SavePreset));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = command else {
        panic!("not a patch");
    };
    assert_eq!(patch["model_presets"][0]["name"], "Nights");
    let draft = &state.features.settings.draft;
    let id = draft.selected_preset.clone().unwrap();
    assert!(!draft.naming_preset);

    state.requests = Default::default();
    state.settings.as_mut().unwrap().model_presets = vec![ModelPreset {
        id: id.clone(),
        name: "Nights".into(),
        ..Default::default()
    }];
    let command = only(act(&mut state, S::UpdatePreset(id.clone())));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = command else {
        panic!("not a patch");
    };
    assert_eq!(patch["model_presets"][0]["id"], id);
    assert!(patch["model_presets"][0]["main"]["model"].is_string());
}

#[test]
fn a_number_is_saved_once_it_settles_and_clamped_when_closing() {
    let mut state = opened(SettingsSection::Providers);
    state.tick(1_000);
    state.take_effects();
    typed(&mut state, field::CPU_CAP, "75");
    let patch = ApiCommand::from(SettingsCommand::Patch {
        patch: json!({ "compute_max_cpu_pct": 75 }),
    });
    let mut sent = Vec::new();
    for at in [2_000, 3_000, 4_000] {
        state.tick(at);
        sent.extend(commands(state.take_effects()));
    }
    assert_eq!(sent.iter().filter(|c| **c == patch).count(), 1);

    let mut state = opened(SettingsSection::Providers);
    typed(&mut state, field::MAX_THREADS, "900");
    let max = NUMBERS
        .iter()
        .find(|number| number.field == field::MAX_THREADS)
        .unwrap()
        .max;
    let sent = commands(act(&mut state, UiAction::CloseSettings));
    assert!(sent.contains(&ApiCommand::from(SettingsCommand::Patch {
        patch: json!({ "compute_max_concurrent_tasks": max }),
    })));
}

#[test]
fn a_provider_model_and_effort_are_saved_for_that_agent_only() {
    let mut state = opened(SettingsSection::Providers);
    let current = state.provider_model("claude");
    let other = current
        .families
        .iter()
        .enumerate()
        .find(|(at, _)| Some(*at) != current.family)
        .map(|(_, family)| family.key.clone())
        .unwrap();
    let command = only(act(
        &mut state,
        S::PickModelFamily {
            agent: "claude".into(),
            family: other,
        },
    ));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = &command else {
        panic!("{command:?}");
    };
    assert_eq!(patch.as_object().unwrap().len(), 1, "{patch}");
    assert!(patch["claude_model"].is_string(), "{patch}");
}

#[test]
fn a_preset_sets_every_tier_and_a_fallback_reset_empties_only_its_profile() {
    let mut state = setting_up();
    state.apply_action(UiAction::CloseSetup);
    state.apply_action(UiAction::OpenSettings(SettingsSection::Providers));
    state.take_effects();
    let saved = saved_tier_choices(state.settings.as_ref().unwrap());
    let preset = state.model_presets(&saved.chat, &saved.modeling_3d)[0].clone();
    let command = only(act(&mut state, S::ApplyPreset(preset.id)));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = &command else {
        panic!("{command:?}");
    };
    for tier in ["dispatcher", "main", "build", "sub", "chat", "modeling_3d"] {
        assert!(
            patch[format!("orchestration_{tier}_model")].is_string(),
            "{patch}"
        );
    }

    let command = only(act(
        &mut state,
        S::ResetFallback(FallbackProfile::ClaudeLimit),
    ));
    let ApiCommand::Settings(SettingsCommand::Patch { patch }) = &command else {
        panic!("{command:?}");
    };
    let key = fallback_key(FallbackProfile::ClaudeLimit).unwrap();
    assert_eq!(*patch, json!({ key: {} }));
    assert!(commands(act(&mut state, S::ResetFallback(FallbackProfile::All))).is_empty());
}

#[test]
fn refreshing_says_so_only_when_the_person_asked() {
    let mut state = opened(SettingsSection::Integrations);
    let command = ApiCommand::from(SettingsCommand::ExternalStatus {});
    let reply = || ApiResponse::Settings(SettingsReply::ExternalStatus(Box::default()));
    state.apply_response(&command, reply());
    assert_eq!(state.status_toast, None);

    assert_eq!(only(act(&mut state, S::RefreshIntegrations)), command);
    state.apply_response(&command, reply());
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Integration status refreshed")
    );

    let effects = act(&mut state, S::RefreshMcp);
    assert!(keys_of(effects).iter().any(|key| key.contains("mcp")));
}

#[test]
fn checking_for_an_update_asks_the_system_and_reports_the_answer() {
    let mut state = opened(SettingsSection::General);
    let effects = act(&mut state, S::CheckForUpdate);
    assert!(effects.contains(&BackendEffect::Native(NativeAction::CheckForUpdate)));
    state.apply_native_event(NativeEvent::AppUpdate(AppUpdateStatus {
        enabled: true,
        state: AppUpdateState::UpToDate,
        current_version: "1.2.3".into(),
        ..Default::default()
    }));
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Roger 1.2.3 is up to date")
    );
}

#[test]
fn setup_moves_between_its_steps_and_hands_over_to_settings() {
    let mut state = setting_up();
    act(&mut state, SetupAction::ChooseModels);
    act(&mut state, SetupAction::ShowEngines);
    assert_eq!(state.setup_step, SetupStep::Engines);
    let effects = act(&mut state, SetupAction::ShowFallbackSettings);
    assert!(!state.setup_open && state.settings_open);
    assert_eq!(state.settings_section, SettingsSection::Providers);
    assert!(!effects.is_empty());
}

#[test]
fn picking_a_suggested_model_only_fills_the_form_field() {
    let mut state = live();
    let pick = SettingsAction::PickAgentModel("claude-sonnet".into());
    assert!(state.apply_action(pick.into()).is_none());
    assert_eq!(state.settings_field(forms::field::AGENT_MODEL), "claude-sonnet");
}

#[test]
fn closing_setup_marks_onboarding_complete_and_editing_agent_uses_patch() {
    let mut state = setting_up();
    let effect = state.apply_action(UiAction::CloseSetup);
    assert!(matches!(
        effect,
        Some(BackendEffect::Api(ref cmd))
            if matches!(**cmd, ApiCommand::Settings(SettingsCommand::Patch { ref patch })
                if patch.get("onboarding_completed_at").is_some())
    ));

    let mut state = opened(SettingsSection::Agents);
    state.agents = vec![AgentStatusView {
        id: "helper".into(),
        name: "Helper".into(),
        ..Default::default()
    }];
    typed(&mut state, field::AGENT_ID, "helper");
    typed(&mut state, field::AGENT_NAME, "Helper 2");
    typed(&mut state, field::AGENT_COMMAND, "helper-bin");
    let command = only(act(&mut state, S::SubmitAgent));
    assert!(matches!(
        command,
        ApiCommand::Settings(SettingsCommand::UpdateAgent { ref id, .. }) if id == "helper"
    ));

    let select = McpCommand::SelectCandidate {
        id: "s1".into(),
        candidate_id: "c1".into(),
        option_id: None,
    }
    .request();
    assert_eq!(select.body, Some(json!({ "candidate_id": "c1" })));

    let spawn = serde_json::to_value(roger_protocol::TicketBatchSpawnItem {
        identifier: "ENG-1".into(),
        ..Default::default()
    })
    .unwrap();
    assert!(spawn.get("allow_multiple").is_none());
}
