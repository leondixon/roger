//! Checks the wire models against JSON from the real backend.
//!
//! `recorded_answers_are_read_completely` runs on answers recorded from it. The other test talks
//! to a running one, on throwaway data, and records them again when `ROGER_RECORD_WIRE` is `1`:
//!
//! ```sh
//! cargo build -p roger-backend
//! ROGER_RECORD_WIRE=1 cargo test -p roger-state --test backend_contract -- --ignored
//! ```

use futures_util::StreamExt;
use roger_core::UiAction;
use roger_protocol::*;
use roger_state::{AppState, BackendClient, BackendEffect, ConnectionStatus, LinkEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "contract-test";
const WAIT: Duration = Duration::from_secs(30);

#[derive(Default, Serialize, Deserialize)]
struct Recording {
    answers: Vec<Answer>,
    events: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    command: ApiCommand,
    body: Value,
}

fn recording_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/backend-wire.json")
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

// why: the backend writes some numbers in single precision, and they gain digits when read.
fn is_close(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
    (a - b).abs() <= a.abs() * f64::from(f32::EPSILON)
}

/// Every value in `sent` that `read` lost or changed.
fn differences(sent: &Value, read: &Value, at: &str, found: &mut Vec<String>) {
    match (sent, read) {
        (Value::Object(sent), Value::Object(read)) => {
            for (key, value) in sent {
                match read.get(key) {
                    Some(kept) => differences(value, kept, &format!("{at}.{key}"), found),
                    None if is_blank(value) => {}
                    None => found.push(format!("{at}.{key} is not read")),
                }
            }
        }
        (Value::Array(sent), Value::Array(read)) if sent.len() == read.len() => {
            for (value, kept) in sent.iter().zip(read) {
                differences(value, kept, &format!("{at}[]"), found);
            }
        }
        (Value::Number(sent), Value::Number(read)) if is_close(sent, read) => {}
        _ if sent == read || (is_blank(sent) && is_blank(read)) => {}
        _ => found.push(format!("{at}: {sent} was read as {read}")),
    }
}

fn check(recording: &Recording) {
    let mut found = Vec::new();
    for Answer { command, body } in &recording.answers {
        let key = command.key();
        match command.decode(body.clone()) {
            Ok(read) => differences(body, &serde_json::to_value(read).unwrap(), &key, &mut found),
            Err(error) => found.push(format!("{key}: {error}")),
        }
    }
    for event in &recording.events {
        match serde_json::from_value::<ServerEvent>(event.clone()) {
            Ok(
                ServerEvent::Unknown { .. } | ServerEvent::OrchestratorEvent(OrchEvent::Unknown),
            ) => {
                found.push(format!("unknown event {event}"));
            }
            Ok(_) => {}
            Err(error) => found.push(format!("{error} in {event}")),
        }
    }
    found.sort();
    found.dedup();
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn recorded_answers_are_read_completely() {
    let raw = std::fs::read_to_string(recording_path()).unwrap();
    let recording: Recording = serde_json::from_str(&raw).unwrap();
    assert!(recording.answers.len() > 20 && !recording.events.is_empty());
    check(&recording);
}

struct Backend {
    process: Child,
    url: String,
    home: tempfile::TempDir,
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
    }
}

impl Backend {
    fn start() -> Self {
        let binary = std::env::var_os("ROGER_BACKEND_BIN").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/roger-backend"),
            PathBuf::from,
        );
        let home = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        // why: an empty home and a bare PATH keep it away from the user's data and agents.
        let process = Command::new(&binary)
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/sh")
            .env("ROGER_DATA_DIR", home.path().join("data"))
            .env("ROGER_PORT", port.to_string())
            .env("ROGER_AUTH_TOKEN", TOKEN)
            .env("ROGER_DISABLE_PREWARM", "1")
            .current_dir(home.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| panic!("{}: {error}", binary.display()));
        Self {
            process,
            url: format!("http://127.0.0.1:{port}"),
            home,
        }
    }

    fn client(&self) -> BackendClient {
        BackendClient::new(&self.url, Some(TOKEN.to_string()))
    }

    fn repository(&self) -> PathBuf {
        let repo = self.home.path().join("shop");
        std::fs::create_dir(&repo).unwrap();
        std::fs::write(repo.join("README.md"), "# Shop\n").unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-qm",
                "Start",
            ],
        ] {
            let done = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap();
            assert!(done.success(), "git {args:?}");
        }
        repo
    }

    async fn raw_answer(&self, command: &ApiCommand) -> Value {
        let request = command.request();
        assert_eq!(request.method, HttpMethod::Get, "{}", request.key());
        let response = reqwest::Client::new()
            .get(format!("{}{}", self.url, request.path))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert!(status.is_success(), "{}: {status} {body}", request.key());
        serde_json::from_str(&body).unwrap()
    }
}

/// Runs what an action asked for, the way the app does.
async fn act(state: &mut AppState, client: &BackendClient, action: impl Into<UiAction>) {
    let first = state.apply_action(action.into());
    let effects: Vec<_> = first.into_iter().chain(state.take_effects()).collect();
    for effect in effects {
        let BackendEffect::Api(command) = effect else {
            continue;
        };
        match client.execute(&command).await {
            Ok(response) => state.apply_response(&command, response),
            Err(error) => panic!("{}: {error}", command.key()),
        }
    }
}

async fn next_event(
    link: &mut UnboundedReceiver<LinkEvent>,
    state: &mut AppState,
    what: &str,
    is_it: impl Fn(&ServerEvent) -> bool,
) {
    let wait = async {
        while let Some(event) = link.recv().await {
            if let LinkEvent::Server(event) = event {
                let found = is_it(&event);
                state.apply_server_event(event);
                if found {
                    return;
                }
            }
        }
        panic!("the connection ended");
    };
    tokio::time::timeout(WAIT, wait)
        .await
        .unwrap_or_else(|_| panic!("no event: {what}"));
}

/// Reads that need no other service and no agent.
fn reads(project_id: &str, chat_id: &str) -> Vec<ApiCommand> {
    vec![
        TaskCommand::Snapshot {}.into(),
        TaskCommand::List {}.into(),
        TaskCommand::RepoActivity {}.into(),
        TaskCommand::ListRoutingFeedback {}.into(),
        ChatCommand::ActiveStreams {}.into(),
        ChatCommand::Permissions {}.into(),
        ChatCommand::Approvals {}.into(),
        ChatCommand::ListStandalone {}.into(),
        ChatCommand::Messages {
            chat_id: chat_id.into(),
        }
        .into(),
        ChatCommand::Skills {
            chat_id: None,
            project_id: Some(project_id.into()),
            agent_id: None,
        }
        .into(),
        ProjectCommand::List {}.into(),
        ProjectCommand::RepoIndexes {}.into(),
        ProjectCommand::RepoIndex {
            project_id: project_id.into(),
        }
        .into(),
        SettingsCommand::Get {}.into(),
        SettingsCommand::ProviderLimits {}.into(),
        SettingsCommand::IntegrationsStatus {}.into(),
        SettingsCommand::ListAgents {}.into(),
        SettingsCommand::ExternalStatus {}.into(),
        McpCommand::ListServers {}.into(),
        McpCommand::ListTrust {}.into(),
        McpCommand::SignIns {}.into(),
        McpCommand::ListSetups {}.into(),
        SlackCommand::Threads {}.into(),
        RunCommand::ListSandboxes {}.into(),
        WorkerCommand::Compute {}.into(),
        WorkerCommand::List {}.into(),
    ]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built roger-backend"]
async fn the_client_follows_a_real_backend() {
    let backend = Backend::start();
    let client = backend.client();
    let started = std::time::Instant::now();
    while let Err(error) = client.health().await {
        assert!(
            started.elapsed() < WAIT,
            "the backend did not start: {error}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let (events, mut raw_events) = unbounded_channel();
    let (socket, _) = tokio_tungstenite::connect_async(client.ws_url())
        .await
        .unwrap();
    tokio::spawn(async move {
        let mut socket = socket;
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                let _ = events.send(serde_json::from_str::<Value>(&text).unwrap());
            }
        }
    });
    let (link_tx, mut link) = unbounded_channel();
    let (_outbound, outbound_rx) = unbounded_channel();
    client.spawn_link(link_tx, outbound_rx, None);
    loop {
        match link.recv().await.unwrap() {
            LinkEvent::Status(ConnectionStatus::Connected) => break,
            LinkEvent::Status(ConnectionStatus::Offline(error)) => panic!("{error}"),
            _ => {}
        }
    }

    let mut state = AppState::empty_live(&backend.url, false);
    let bundle = client.fetch_bootstrap().await.unwrap();
    assert_eq!(bundle.failures, []);
    state.connection = ConnectionStatus::Connected;
    state.apply_bootstrap(bundle);
    state.take_effects();
    let chat_id = state.chat.clone().expect("Roger's own chat").id;
    assert!(state.projects.is_empty());

    let create = ProjectCommand::Create {
        body: CreateProjectReq {
            name: "Shop".into(),
            path: Some(backend.repository().to_string_lossy().into_owned()),
            ..Default::default()
        },
    };
    act(&mut state, &client, UiAction::Run(Box::new(create.into()))).await;
    let [project] = state.projects.as_slice() else {
        panic!("expected the new project, got {:?}", state.projects);
    };
    let project_id = project.id.clone();

    let open = ChatCommand::CreateStandalone {
        body: CreateStandaloneChatBody::default(),
    };
    act(&mut state, &client, UiAction::Run(Box::new(open.into()))).await;
    let side_chat = state.open_standalone_chats()[0].id.clone();
    act(
        &mut state,
        &client,
        UiAction::ArchiveStandaloneChat(side_chat.clone()),
    )
    .await;
    next_event(&mut link, &mut state, "the archived chat", |event| {
        matches!(
            event,
            ServerEvent::OrchestratorEvent(OrchEvent::StandaloneChatUpdated { side_chat: chat })
                if chat.id == side_chat && chat.status == OrchStandaloneChatStatus::Archived
        )
    })
    .await;
    assert_eq!(state.archived_standalone_chats().len(), 1);

    let refused = client
        .clone()
        .with_read_only(true)
        .execute(&ChatCommand::DiscardStandalone { chat_id: side_chat }.into())
        .await;
    assert!(refused.unwrap_err().message.contains("Read-only"));

    let mut recording = Recording::default();
    for command in reads(&project_id, &chat_id) {
        let body = backend.raw_answer(&command).await;
        recording.answers.push(Answer { command, body });
    }
    while let Ok(event) = raw_events.try_recv() {
        recording.events.push(event);
    }
    assert!(!recording.events.is_empty());
    if std::env::var("ROGER_RECORD_WIRE").is_ok_and(|value| value == "1") {
        let home = backend.home.path().canonicalize().unwrap();
        let json = serde_json::to_string_pretty(&recording)
            .unwrap()
            .replace(&*home.to_string_lossy(), "/Users/someone")
            .replace(&*backend.home.path().to_string_lossy(), "/Users/someone");
        std::fs::write(recording_path(), json + "\n").unwrap();
    }
    check(&recording);
}
