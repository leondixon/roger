#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ApiKeyAction, CanvasMode, ProjectFormAction, ResolvedTokens, SettingsSection, ShellAction,
    Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::client::ApiError;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const SECRET: &str = "sk-ui-project-secret-979797";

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

fn project(id: &str, name: &str, bitwarden: Option<&str>) -> Project {
    Project {
        id: id.into(),
        name: name.into(),
        ticket_prefix: name.to_uppercase().chars().take(3).collect(),
        vault_project_id: bitwarden.map(str::to_string),
        ..Default::default()
    }
}

fn live(configured: bool) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![
        project("p1", "Orchard", Some("bw-1")),
        project("p2", "Harbor", Some("bw-1")),
        project("p3", "Quarry", None),
    ];
    state.selected_project = Some("p1".into());
    state.features.settings.vault_status = VaultStatus {
        configured,
        bws_available: true,
        ..Default::default()
    };
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

type App<R> = TestHarness<R>;

fn harness(state: AppState) -> App<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(1280.0, 1000.0));
    app
}

fn run(app: &mut App<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn click(app: &mut App<impl ViewRenderer>, test_id: &str) {
    run(app, json!([{ "op": "click", "test_id": test_id }]));
}

fn type_into(app: &mut App<impl ViewRenderer>, test_id: &str, text: &str) {
    run(
        app,
        json!([{ "op": "click", "test_id": test_id }, { "op": "type_text", "text": text }]),
    );
}

fn press(app: &mut App<impl ViewRenderer>, key: &str) {
    app.press_key(key).unwrap();
}

fn shots(app: &mut App<impl ViewRenderer>, name: &str) {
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

fn commands(app: &mut App<impl ViewRenderer>) -> Vec<ApiCommand> {
    let mut effects = app.take_effects();
    effects.extend(app.state_mut().take_effects());
    effects
        .into_iter()
        .flat_map(|effect| match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        })
        .collect()
}

fn puts(commands: &[ApiCommand]) -> Vec<(&str, &str, &PutProjectSecretReq)> {
    commands
        .iter()
        .filter_map(|command| match command {
            ApiCommand::Vault(VaultCommand::PutProjectSecret {
                project_id,
                key,
                body,
            }) => Some((project_id.as_str(), key.as_str(), body)),
            _ => None,
        })
        .collect()
}

fn reply(app: &mut App<impl ViewRenderer>, command: VaultCommand, reply: VaultReply) {
    app.state_mut()
        .apply_response(&command.into(), ApiResponse::Vault(reply));
}

fn answer_bitwarden_projects(app: &mut App<impl ViewRenderer>) {
    let projects = [("bw-1", "Shared keys"), ("bw-2", "Personal keys")]
        .map(|(id, name)| VaultProjectSummary {
            id: id.into(),
            name: name.into(),
        })
        .to_vec();
    reply(
        app,
        VaultCommand::ListProjects {},
        VaultReply::ListProjects(Box::new(projects)),
    );
}

fn answer_secrets(app: &mut App<impl ViewRenderer>, list: ProjectSecrets) {
    let project_id = list.project_id.clone();
    reply(
        app,
        VaultCommand::ProjectSecrets { project_id },
        VaultReply::ProjectSecrets(Box::new(list)),
    );
}

fn fail_put(app: &mut App<impl ViewRenderer>, sent: &[ApiCommand], status: u16, message: &str) {
    let command = sent
        .iter()
        .find(|command| {
            matches!(
                command,
                ApiCommand::Vault(VaultCommand::PutProjectSecret { .. })
            )
        })
        .unwrap();
    let error = ApiError {
        message: message.into(),
        status: Some(status),
        data: Value::Null,
    };
    app.state_mut().apply_failure(command, &error);
}

fn assert_secret_hidden(app: &mut App<impl ViewRenderer>) {
    let tree = app.dump_tree().unwrap();
    assert!(
        !tree.contains(SECRET),
        "secret leaked into the accessibility tree"
    );
    let state = format!("{:?}", app.state().features);
    assert!(!state.contains(SECRET), "secret leaked into Debug state");
}

fn open_dialog(app: &mut App<impl ViewRenderer>) {
    app.state_mut().apply_action(
        ShellAction::ApiKey(ApiKeyAction::Open {
            project_id: None,
            key: None,
        })
        .into(),
    );
    app.render_frame().unwrap();
    answer_bitwarden_projects(app);
    app.render_frame().unwrap();
}

fn fill(app: &mut App<impl ViewRenderer>) {
    type_into(app, "api-key:name", "openai-api key");
    type_into(app, "api-key:value", SECRET);
}

#[test]
fn a_key_is_added_from_project_settings() {
    let mut app = harness(live(true));
    app.state_mut()
        .apply_action(ShellAction::OpenProjectEditor(Some("p1".into())).into());
    let sent = commands(&mut app);
    assert!(sent.contains(
        &VaultCommand::ProjectSecrets {
            project_id: "p1".into()
        }
        .into()
    ));
    answer_secrets(
        &mut app,
        ProjectSecrets {
            project_id: "p1".into(),
            vault: VaultState::Ready,
            ..Default::default()
        },
    );
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("No API keys yet"));
    assert!(tree.contains("Threads in Orchard get these as environment variables"));
    assert!(!tree.contains("Vault secret keys"));
    assert!(!tree.contains("Bitwarden project ID"));
    shots(&mut app, "api-keys-empty");

    click(&mut app, "api-keys-add");
    answer_bitwarden_projects(&mut app);
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("Also used by Harbor. Replacing a key changes it there too."));
    fill(&mut app);
    assert_eq!(app.state().api_key_value(), SECRET);
    assert_secret_hidden(&mut app);
    shots(&mut app, "api-key-filled");
    click(&mut app, "api-key-reveal");
    assert_secret_hidden(&mut app);

    commands(&mut app);
    click(&mut app, "api-key:value");
    press(&mut app, "Enter");
    let sent = commands(&mut app);
    let [(project_id, key, body)] = puts(&sent)[..] else {
        panic!("expected one PutProjectSecret in {sent:?}");
    };
    assert_eq!((project_id, key), ("p1", "OPENAI_API_KEY"));
    assert_eq!(body.value.as_deref(), Some(SECRET));
    assert!(!body.replace);
    assert_eq!(body.bitwarden_project_id.as_deref(), Some("bw-1"));
    assert!(!format!("{sent:?}").contains(SECRET));

    press(&mut app, "Escape");
    assert!(app.state().features.shell.api_keys.dialog.open);

    reply(
        &mut app,
        VaultCommand::PutProjectSecret {
            project_id: "p1".into(),
            key: "OPENAI_API_KEY".into(),
            body: body.clone(),
        },
        VaultReply::PutProjectSecret(Box::default()),
    );
    let sent = commands(&mut app);
    assert!(sent.contains(
        &VaultCommand::ProjectSecrets {
            project_id: "p1".into()
        }
        .into()
    ));
    assert!(sent.contains(&ProjectCommand::List {}.into()));
    assert!(!app.state().features.shell.api_keys.dialog.open);
    assert!(app.state().api_key_value().is_empty());
    assert!(app.state().features.shell.project_editor.is_some());
    assert_secret_hidden(&mut app);
}

#[test]
fn search_opens_the_dialog_for_the_current_project() {
    let mut app = harness(live(true));
    app.state_mut().apply_action(ShellAction::OpenSearch.into());
    run(
        &mut app,
        json!([{ "op": "type_text", "text": "bitwarden" }]),
    );
    assert!(app.dump_tree().unwrap().contains("Add API key"));
    press(&mut app, "Enter");
    assert!(app.state().features.shell.search.is_none());
    let sent = commands(&mut app);
    assert!(sent.contains(&VaultCommand::ListProjects {}.into()));
    answer_bitwarden_projects(&mut app);
    assert_eq!(app.state().features.shell.api_keys.dialog.project_id, "p1");

    click(&mut app, "api-key-project");
    click(&mut app, "api-key-project-p3");
    assert_eq!(app.state().features.shell.api_keys.dialog.project_id, "p3");
    assert!(app.state().api_key_bitwarden_project().is_none());
    fill(&mut app);
    click(&mut app, "api-key-submit");
    assert!(puts(&commands(&mut app)).is_empty());
    assert!(app
        .dump_tree()
        .unwrap()
        .contains("Choose a Bitwarden project."));

    click(&mut app, "api-key-bitwarden-project");
    click(&mut app, "api-key-bitwarden-project-bw-2");
    click(&mut app, "api-key-submit");
    let sent = commands(&mut app);
    let [(project_id, key, body)] = puts(&sent)[..] else {
        panic!("expected one PutProjectSecret in {sent:?}");
    };
    assert_eq!((project_id, key), ("p3", "OPENAI_API_KEY"));
    assert_eq!(body.bitwarden_project_id.as_deref(), Some("bw-2"));
}

#[test]
fn an_existing_name_offers_to_use_or_replace_it() {
    let mut app = harness(live(true));
    open_dialog(&mut app);
    fill(&mut app);
    click(&mut app, "api-key-submit");
    let sent = commands(&mut app);
    fail_put(
        &mut app,
        &sent,
        409,
        "OPENAI_API_KEY is already in Bitwarden",
    );

    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("OPENAI_API_KEY is already in Bitwarden. Use it, or replace its value?"));
    assert_eq!(app.state().api_key_value(), SECRET);
    assert_secret_hidden(&mut app);
    shots(&mut app, "api-key-conflict");

    click(&mut app, "api-key:value");
    press(&mut app, "Enter");
    assert!(puts(&commands(&mut app)).is_empty());

    click(&mut app, "api-key-submit");
    let sent = commands(&mut app);
    let [(_, _, body)] = puts(&sent)[..] else {
        panic!("expected one PutProjectSecret in {sent:?}");
    };
    assert!(body.replace);
    assert_eq!(body.value.as_deref(), Some(SECRET));

    fail_put(&mut app, &sent, 502, "Bitwarden refused the write");
    assert!(app.state().api_key_value().is_empty());
    assert!(app
        .dump_tree()
        .unwrap()
        .contains("Bitwarden refused the write"));
    assert_secret_hidden(&mut app);
    shots(&mut app, "api-key-error");

    type_into(&mut app, "api-key:value", SECRET);
    click(&mut app, "api-key-submit");
    let sent = commands(&mut app);
    fail_put(&mut app, &sent, 409, "already there");
    click(&mut app, "api-key-use-existing");
    let sent = commands(&mut app);
    let [(_, _, body)] = puts(&sent)[..] else {
        panic!("expected one PutProjectSecret in {sent:?}");
    };
    assert_eq!(body.value, None);
    assert!(!body.replace);
    assert!(app.state().api_key_value().is_empty());
    assert_secret_hidden(&mut app);
}

#[test]
fn closing_the_dialog_forgets_the_value() {
    for close in ["api-key-cancel", "api-key-close", "Escape", "backdrop"] {
        let mut app = harness(live(true));
        open_dialog(&mut app);
        fill(&mut app);
        match close {
            "Escape" => press(&mut app, "Escape"),
            "backdrop" => run(
                &mut app,
                json!([{ "op": "click_point", "x": 20, "y": 500 }]),
            ),
            button => click(&mut app, button),
        }
        assert!(!app.state().features.shell.api_keys.dialog.open, "{close}");
        assert!(app.state().api_key_value().is_empty(), "{close}");
        assert!(puts(&commands(&mut app)).is_empty(), "{close}");
        assert_secret_hidden(&mut app);
    }
}

#[test]
fn without_bitwarden_the_dialog_sends_the_user_to_connect_it() {
    let mut app = harness(live(false));
    app.state_mut().apply_action(
        ShellAction::ApiKey(ApiKeyAction::Open {
            project_id: None,
            key: None,
        })
        .into(),
    );
    reply(
        &mut app,
        VaultCommand::Status {},
        VaultReply::Status(Box::default()),
    );
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("Roger saves keys in Bitwarden. Connect it first"));
    assert!(!tree.contains("api-key:value"));
    shots(&mut app, "api-key-connect");

    click(&mut app, "api-key-connect");
    assert!(!app.state().features.shell.api_keys.dialog.open);
    assert!(app.state().settings_open);
    assert_eq!(app.state().settings_section, SettingsSection::Integrations);
}

#[test]
fn connecting_from_project_settings_comes_back_to_the_project() {
    let mut app = harness(live(false));
    app.state_mut()
        .apply_action(ShellAction::OpenProjectEditor(Some("p1".into())).into());
    answer_secrets(
        &mut app,
        ProjectSecrets {
            project_id: "p1".into(),
            vault: VaultState::NotConnected,
            ..Default::default()
        },
    );
    shots(&mut app, "api-keys-not-connected");
    click(&mut app, "api-keys-connect");
    assert!(app.state().settings_open);
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("Not connected"));
    assert!(!tree.contains("Local fallback"));
    click(&mut app, "bitwarden-vault-card");
    press(&mut app, "Escape");
    assert!(!app.state().settings_open);
    assert!(app.state().features.shell.project_editor.is_some());
}

#[test]
fn listed_keys_can_be_replaced_allowed_and_removed() {
    let mut app = harness(live(true));
    app.state_mut()
        .apply_action(ShellAction::OpenProjectEditor(Some("p1".into())).into());
    let secret = |key: &str, source| ProjectSecret {
        key: key.into(),
        source,
    };
    answer_secrets(
        &mut app,
        ProjectSecrets {
            project_id: "p1".into(),
            vault: VaultState::Ready,
            secrets: vec![
                secret("OPENAI_API_KEY", ProjectSecretSource::Bitwarden),
                secret("LOCAL_TOKEN", ProjectSecretSource::ThisMachine),
                secret("GEMINI_API_KEY", ProjectSecretSource::Missing),
                secret("STRIPE_KEY", ProjectSecretSource::Unknown),
            ],
            available: vec!["SENTRY_DSN".into()],
            error: None,
        },
    );
    commands(&mut app);
    let tree = app.dump_tree().unwrap();
    for status in [
        "In Bitwarden",
        "On this machine",
        "Not in Bitwarden",
        "Unavailable",
        "In Bitwarden, not allowed here",
        "The value stays in Bitwarden",
    ] {
        assert!(tree.contains(status), "{status} missing");
    }
    shots(&mut app, "api-keys-missing");

    click(&mut app, "api-key-SENTRY_DSN-allow");
    let sent = commands(&mut app);
    let [(project_id, key, body)] = puts(&sent)[..] else {
        panic!("expected one PutProjectSecret in {sent:?}");
    };
    assert_eq!((project_id, key), ("p1", "SENTRY_DSN"));
    assert_eq!((body.value.as_deref(), body.replace), (None, false));

    click(&mut app, "api-key-LOCAL_TOKEN-remove");
    let remove: ApiCommand = VaultCommand::RemoveProjectSecret {
        project_id: "p1".into(),
        key: "LOCAL_TOKEN".into(),
    }
    .into();
    assert!(commands(&mut app).contains(&remove));

    for (key, replace, title) in [
        ("OPENAI_API_KEY", true, "Replace API key"),
        ("GEMINI_API_KEY", false, "Add API key"),
    ] {
        click(&mut app, &format!("api-key-{key}-replace"));
        answer_bitwarden_projects(&mut app);
        let frame = app.render_frame().unwrap();
        let card = frame.ui_tree.find_by_test_id("api-key-card").unwrap();
        assert_eq!(card.label, title);
        run(&mut app, json!([{ "op": "type_text", "text": SECRET }]));
        press(&mut app, "Enter");
        let sent = commands(&mut app);
        let [(_, sent_key, body)] = puts(&sent)[..] else {
            panic!("expected one PutProjectSecret in {sent:?}");
        };
        assert_eq!((sent_key, body.replace), (key, replace));
        assert_eq!(body.value.as_deref(), Some(SECRET));
        reply(
            &mut app,
            VaultCommand::PutProjectSecret {
                project_id: "p1".into(),
                key: key.into(),
                body: body.clone(),
            },
            VaultReply::PutProjectSecret(Box::default()),
        );
        assert_secret_hidden(&mut app);
    }
}

#[test]
fn an_unreachable_vault_says_why_and_a_new_project_has_no_keys_yet() {
    let mut app = harness(live(true));
    app.state_mut()
        .apply_action(ShellAction::OpenProjectEditor(Some("p1".into())).into());
    answer_secrets(
        &mut app,
        ProjectSecrets {
            project_id: "p1".into(),
            vault: VaultState::Unreachable,
            error: Some("bws timed out".into()),
            ..Default::default()
        },
    );
    assert!(app.dump_tree().unwrap().contains("bws timed out"));
    shots(&mut app, "api-keys-unreachable");

    app.state_mut()
        .apply_action(ShellAction::OpenProjectEditor(None).into());
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("Save the project first to add keys"));
    assert!(!tree.contains("api-keys-add"));
}

#[test]
fn saving_the_project_leaves_its_keys_alone() {
    let mut app = harness(live(true));
    app.state_mut()
        .apply_action(ShellAction::OpenProjectEditor(Some("p1".into())).into());
    let effect = app
        .state_mut()
        .apply_action(ShellAction::Project(ProjectFormAction::Save).into());
    let Some(BackendEffect::Api(command)) = effect else {
        panic!("expected a request, got {effect:?}");
    };
    let ApiCommand::Project(ProjectCommand::Update { body, .. }) = *command else {
        panic!("expected an update, got {command:?}");
    };
    assert_eq!(body.vault_secret_keys, None);
    assert_eq!(body.vault_project_id, None);
}
