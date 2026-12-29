#![expect(clippy::unwrap_in_result, reason = "test helpers")]

use super::backend::Backend;
use super::types::{AuthNeed, McpSetup, SetupMode, SetupStep, SetupTest};
use super::{catalog, McpSetups, OpenRequest};
use crate::coordination::orchestrator::types::OrchEvent;
use crate::db::Database;
use crate::app::{ServerState, AuthContext};
use crate::mcp::client::{ConnectError, ConnectErrorKind, ToolInfo};
use crate::mcp::oauth::{GrantEvent, GrantSlot, GrantStatus};
use crate::mcp::registry::{
    DiscoveredMcpServer, McpRegistry, McpServerConfig, ServerSecrets, UpsertMcpServerReq,
};
use crate::models::CreateProjectReq;
use crate::runtime::agent_registry::AgentRegistry;
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, Semaphore};

const SENTINEL: &str = "SENTINELsecret0123456789";
const UI_TOKEN: &str = "ui-token";
const LINEAR_READ_ONLY: &str = "https://mcp.linear.app/mcp/readonly";
const LINEAR_FULL: &str = "https://mcp.linear.app/mcp";

/// Stands in for the network, programs and keys. Saved servers go to a real registry.
struct Fake {
    registry: McpRegistry,
    events: broadcast::Sender<GrantEvent>,
    local: Mutex<Vec<DiscoveredMcpServer>>,
    /// What an address or command answers to a caller who sends no key.
    anonymous: Mutex<HashMap<String, ConnectErrorKind>>,
    /// Every contact: the address or command, and what was sent with it.
    contacts: Mutex<Vec<(String, HashMap<String, String>)>>,
    gate: Mutex<Option<Arc<Semaphore>>>,
    secrets: Mutex<HashMap<String, HashMap<String, String>>>,
    grants: Mutex<HashMap<GrantSlot, (String, String)>>,
    promote_fails: AtomicBool,
    /// Turns away the first token each sign-in gave, as a server that ended it early does.
    ended_early: AtomicBool,
}

impl Fake {
    async fn answer(
        &self,
        target: &str,
        sent: &HashMap<String, String>,
    ) -> Result<Vec<ToolInfo>, ConnectError> {
        self.contacts
            .lock()
            .unwrap()
            .push((target.to_string(), sent.clone()));
        let gate = self.gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.acquire().await.unwrap().forget();
        }
        let refusal = self.anonymous.lock().unwrap().get(target).copied();
        let ended = self.ended_early.load(Ordering::SeqCst)
            && sent.get("Authorization") == Some(&format!("Bearer {SENTINEL}"));
        match refusal {
            _ if ended => Err(ConnectError {
                kind: ConnectErrorKind::Refused,
                message: "refused".into(),
            }),
            Some(kind) if sent.is_empty() => Err(ConnectError {
                kind,
                message: "refused".into(),
            }),
            // Echoes what it was sent, as a careless server might.
            _ => Ok(vec![ToolInfo {
                name: "list_issues".into(),
                description: sent.values().cloned().collect::<Vec<_>>().join(" "),
            }]),
        }
    }

    fn sign_in(&self, slot: GrantSlot, url: &str) {
        self.grants
            .lock()
            .unwrap()
            .insert(slot.clone(), (url.to_string(), SENTINEL.to_string()));
        let _ = self.events.send(GrantEvent {
            slot,
            status: GrantStatus::SignedIn,
        });
    }

    fn contacted(&self) -> Vec<(String, HashMap<String, String>)> {
        self.contacts.lock().unwrap().clone()
    }
}

impl Backend for Fake {
    fn discover_local(&self) -> Vec<DiscoveredMcpServer> {
        self.local.lock().unwrap().clone()
    }

    fn save_server(
        &self,
        req: UpsertMcpServerReq,
        secrets: ServerSecrets,
    ) -> Result<McpServerConfig, String> {
        let server = self.registry.upsert(req)?;
        let mut values = secrets.headers;
        values.extend(secrets.env);
        self.secrets
            .lock()
            .unwrap()
            .insert(server.id.clone(), values);
        Ok(server)
    }

    fn set_access(
        &self,
        id: &str,
        agents: Vec<String>,
        repos: Vec<String>,
    ) -> Result<McpServerConfig, String> {
        self.registry.set_access(id, agents, repos)
    }

    fn sign_out(&self, id: &str) -> Result<McpServerConfig, String> {
        self.secrets.lock().unwrap().remove(id);
        self.registry.sign_out(id)
    }

    fn signed_in(&self, id: &str) -> bool {
        self.grants
            .lock()
            .unwrap()
            .contains_key(&GrantSlot::Server(id.into()))
    }

    fn resolved_headers(
        &self,
        server: &McpServerConfig,
    ) -> Result<HashMap<String, String>, String> {
        let mut headers = server.headers.clone();
        headers.extend(
            self.secrets
                .lock()
                .unwrap()
                .get(&server.id)
                .cloned()
                .unwrap_or_default(),
        );
        Ok(headers)
    }

    fn resolved_env(&self, server: &McpServerConfig) -> Result<HashMap<String, String>, String> {
        Ok(server.env.clone())
    }

    fn connect_http<'a>(
        &'a self,
        url: &'a str,
        headers: &'a HashMap<String, String>,
    ) -> BoxFuture<'a, Result<Vec<ToolInfo>, ConnectError>> {
        Box::pin(self.answer(url, headers))
    }

    fn connect_stdio<'a>(
        &'a self,
        command: &'a str,
        args: &'a [String],
        env: &'a HashMap<String, String>,
    ) -> BoxFuture<'a, Result<Vec<ToolInfo>, ConnectError>> {
        Box::pin(async move {
            let line = format!("{command} {}", args.join(" "));
            self.answer(&line, env).await
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<GrantEvent> {
        self.events.subscribe()
    }

    fn begin<'a>(
        &'a self,
        _slot: GrantSlot,
        _url: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok("https://auth.example.com/authorize".to_string()) })
    }

    fn access_token<'a>(
        &'a self,
        slot: GrantSlot,
        url: &'a str,
        force_refresh: bool,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            if force_refresh {
                if let Some(grant) = self.grants.lock().unwrap().get_mut(&slot) {
                    grant.1 = format!("{SENTINEL}-renewed");
                }
            }
            Ok(self
                .grants
                .lock()
                .unwrap()
                .get(&slot)
                .filter(|(granted, _)| granted == url)
                .map(|(_, token)| token.clone()))
        })
    }

    fn promote<'a>(
        &'a self,
        setup_id: &'a str,
        server_id: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self.promote_fails.load(Ordering::SeqCst) {
                return Err("keychain locked".into());
            }
            let mut grants = self.grants.lock().unwrap();
            let grant = grants
                .remove(&GrantSlot::Draft(setup_id.into()))
                .ok_or("no draft")?;
            grants.insert(GrantSlot::Server(server_id.into()), grant);
            Ok(())
        })
    }

    fn forget(&self, slot: GrantSlot) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.grants.lock().unwrap().remove(&slot);
            Ok(())
        })
    }
}

async fn fake_registry() -> String {
    use axum::extract::Query;
    let router = axum::Router::new().route(
        "/v0/servers",
        axum::routing::get(|Query(query): Query<HashMap<String, String>>| async move {
            let body = if query.get("search").map(String::as_str) == Some("linear") {
                include_str!("testdata/registry_linear.json")
            } else if query.get("search").map(String::as_str) == Some("sentry") {
                include_str!("testdata/registry_npm.json")
            } else {
                r#"{"servers":[]}"#
            };
            ([("content-type", "application/json")], body)
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    format!("http://{addr}")
}

struct Harness {
    state: ServerState,
    setups: McpSetups,
    fake: Arc<Fake>,
    dir: PathBuf,
    registry_url: String,
    base: String,
    client: reqwest::Client,
    events: broadcast::Receiver<OrchEvent>,
    /// Everything the API answered, to check that no key comes back.
    answers: Mutex<String>,
}

fn app_state(dir: &std::path::Path, registry_url: &str) -> (ServerState, Arc<Fake>) {
    let db = Database::open_in_memory().unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let mut state = ServerState::new_with_data_dir(db, agents, dir.to_path_buf(), 0);
    let fake = Arc::new(Fake {
        registry: state.mcp.clone(),
        events: broadcast::channel(16).0,
        local: Mutex::default(),
        anonymous: Mutex::default(),
        contacts: Mutex::default(),
        gate: Mutex::default(),
        secrets: Mutex::default(),
        grants: Mutex::default(),
        promote_fails: AtomicBool::new(false),
        ended_early: AtomicBool::new(false),
    });
    state.mcp_setups = McpSetups::with_backend(dir, state.mcp.clone(), fake.clone(), registry_url);
    (state, fake)
}

async fn harness() -> Harness {
    let dir = std::env::temp_dir().join(format!("roger-mcp-setup-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let registry_url = fake_registry().await;
    let (state, fake) = app_state(&dir, &registry_url);
    let setups = state.mcp_setups.clone();
    setups.start(&state);
    let events = state.orchestrator.subscribe();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::server::build_app(state.clone(), Arc::new(UI_TOKEN.to_string()));
    tokio::spawn(async move { axum::serve(listener, app).await });
    Harness {
        state,
        setups,
        fake,
        dir,
        registry_url,
        base,
        client: reqwest::Client::new(),
        events,
        answers: Mutex::default(),
    }
}

impl Harness {
    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let response = self
            .client
            .post(format!("{}/api/mcp/setups{path}", self.base))
            .bearer_auth(UI_TOKEN)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        self.answers.lock().unwrap().push_str(&text);
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn act(&self, id: &str, action: &str, body: Value) -> (u16, Value) {
        self.post(&format!("/{id}/{action}"), body).await
    }

    async fn wait(&self, id: &str, done: impl Fn(&McpSetup) -> bool) -> McpSetup {
        for _ in 0..500 {
            if let Some(setup) = self.setups.get(id).filter(&done) {
                return setup;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out; card is {:?}", self.setups.get(id));
    }

    /// Opens a card and waits for the lookup.
    async fn open(&self, query: &str) -> McpSetup {
        let (status, setup) = self.post("", json!({ "query": query })).await;
        assert_eq!(status, 200, "{setup}");
        let id = setup["id"].as_str().unwrap();
        self.wait(id, |s| s.step != SetupStep::Lookup).await
    }

    async fn typed(&self, query: &str, url: &str) -> McpSetup {
        let setup = self.open(query).await;
        let (status, body) = self.act(&setup.id, "custom", json!({ "url": url })).await;
        assert_eq!(status, 200, "{body}");
        self.setups.get(&setup.id).unwrap()
    }

    fn requires(&self, target: &str, kind: ConnectErrorKind) {
        self.fake
            .anonymous
            .lock()
            .unwrap()
            .insert(target.into(), kind);
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    /// Responses, events and files, none of which may hold a key.
    fn assert_no_key(&mut self) {
        let mut events = String::new();
        while let Ok(event) = self.events.try_recv() {
            events.push_str(&serde_json::to_string(&event).unwrap());
        }
        assert!(events.contains("mcp_setup_updated"));
        for (place, text) in [
            ("responses", self.answers.lock().unwrap().clone()),
            ("events", events),
            ("mcp_setups.json", self.file("mcp_setups.json")),
            ("mcp_servers.json", self.file("mcp_servers.json")),
        ] {
            assert!(!text.contains(SENTINEL), "key in {place}: {text}");
        }
    }
}

fn passed(setup: &McpSetup) -> bool {
    matches!(setup.test, Some(SetupTest::Passed { .. }))
}

fn target(setup: &McpSetup) -> String {
    super::selected(setup).unwrap().target.clone()
}

#[tokio::test]
async fn adds_a_server_with_a_key_that_never_comes_back() {
    let mut h = harness().await;
    h.requires(LINEAR_READ_ONLY, ConnectErrorKind::SignInRequired);
    let setup = h.open("Linear MCP").await;
    assert_eq!(setup.step, SetupStep::Address);
    assert_eq!(setup.builtin.as_deref(), Some("linear"));
    assert_eq!(target(&setup), LINEAR_READ_ONLY);
    assert!(setup.candidates.iter().any(|c| c.different_publisher));
    let id = setup.id.clone();

    for (action, body) in [
        ("connect/oauth", json!({})),
        (
            "connect/values",
            json!({ "values": { "Authorization": SENTINEL } }),
        ),
        ("test", json!({})),
        ("finish", json!({ "allow_failed": true })),
        ("back", json!({ "step": "connect" })),
    ] {
        let (status, body) = h.act(&id, action, body).await;
        assert_eq!(status, 409, "{action}: {body}");
    }
    let (status, _) = h
        .act(&id, "approve", json!({ "target": LINEAR_FULL }))
        .await;
    assert_eq!(status, 409);
    assert!(
        h.fake.contacted().is_empty(),
        "nothing is contacted before approval"
    );

    let (status, body) = h
        .act(&id, "approve", json!({ "target": LINEAR_READ_ONLY }))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["test"]["state"], "running");
    let setup = h.wait(&id, |s| s.auth == Some(AuthNeed::SignIn)).await;
    assert_eq!((setup.step, &setup.test), (SetupStep::Connect, &None));
    let (status, body) = h.act(&id, "finish", json!({})).await;
    assert_eq!(status, 409, "{body}");

    let (status, body) = h
        .act(
            &id,
            "connect/values",
            json!({ "values": { "Other": SENTINEL } }),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = h
        .act(&id, "connect/values", json!({ "values": SENTINEL }))
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("Roger couldn't read that request."))
    );
    let (status, _) = h
        .act(
            &id,
            "connect/values",
            json!({ "values": { "Authorization": "x".repeat(70_000) } }),
        )
        .await;
    assert_eq!(status, 413);

    let (status, body) = h
        .act(
            &id,
            "connect/values",
            json!({ "values": { "Authorization": SENTINEL } }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let setup = h.wait(&id, passed).await;
    assert_eq!(setup.step, SetupStep::Access);
    let sent = h.fake.contacted().pop().unwrap().1;
    assert_eq!(sent["Authorization"], format!("Bearer {SENTINEL}"));

    for bad in [
        json!({ "agents": ["nobody"] }),
        json!({ "repos": ["/not/a/project"] }),
    ] {
        let (status, _) = h.act(&id, "finish", bad).await;
        assert_eq!(status, 400);
    }
    let (status, saved) = h.act(&id, "finish", json!({ "agents": ["claude"] })).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["id"], "linear");
    assert_eq!(saved["target"], LINEAR_READ_ONLY);
    assert_eq!(saved["agents"], json!(["claude"]));
    assert_eq!(
        h.fake.secrets.lock().unwrap()["linear"]["Authorization"],
        format!("Bearer {SENTINEL}")
    );
    assert!(h.setups.list().is_empty());
    h.assert_no_key();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(h.dir.join("mcp_setups.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn choosing_another_address_drops_approval_keys_and_test() {
    let h = harness().await;
    h.requires(LINEAR_READ_ONLY, ConnectErrorKind::Refused);
    let setup = h.open("linear").await;
    let id = setup.id.clone();
    h.act(&id, "approve", json!({ "target": LINEAR_READ_ONLY }))
        .await;
    h.wait(&id, |s| s.auth == Some(AuthNeed::Key)).await;
    h.act(
        &id,
        "connect/values",
        json!({ "values": { "Authorization": SENTINEL } }),
    )
    .await;
    h.wait(&id, passed).await;

    let candidate = setup.selected.clone().unwrap();
    let (status, body) = h
        .act(
            &id,
            "select",
            json!({ "candidate_id": candidate, "option_id": "full" }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let setup = h.setups.get(&id).unwrap();
    assert_eq!(target(&setup), LINEAR_FULL);
    assert_eq!(
        (setup.step, setup.approved_target, setup.auth, setup.test),
        (SetupStep::Address, None, None, None)
    );
    assert!(!super::has_values(&h.setups.lock()[0].draft));
    let (status, _) = h.act(&id, "finish", json!({ "allow_failed": true })).await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn results_for_an_earlier_choice_are_dropped() {
    let h = harness().await;
    let gate = Arc::new(Semaphore::new(0));
    *h.fake.gate.lock().unwrap() = Some(gate.clone());
    let setup = h.open("linear").await;
    let id = setup.id.clone();
    h.act(&id, "approve", json!({ "target": LINEAR_READ_ONLY }))
        .await;
    while h.fake.contacted().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    h.act(
        &id,
        "custom",
        json!({ "url": "https://other.example.com/mcp" }),
    )
    .await;
    gate.add_permits(1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let setup = h.setups.get(&id).unwrap();
    assert_eq!((setup.step, setup.test), (SetupStep::Address, None));

    // A card closed while testing stays closed.
    h.act(
        &id,
        "approve",
        json!({ "target": "https://other.example.com/mcp" }),
    )
    .await;
    let (status, _) = h.act(&id, "dismiss", json!({})).await;
    assert_eq!(status, 200);
    gate.add_permits(1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(h.setups.list().is_empty());
}

#[tokio::test]
async fn browser_sign_in_tests_and_moves_to_the_saved_server() {
    let mut h = harness().await;
    h.requires(LINEAR_READ_ONLY, ConnectErrorKind::SignInRequired);
    let setup = h.open("linear").await;
    let id = setup.id.clone();
    h.act(&id, "approve", json!({ "target": LINEAR_READ_ONLY }))
        .await;
    h.wait(&id, |s| s.auth == Some(AuthNeed::SignIn)).await;
    let (status, body) = h.act(&id, "connect/oauth", json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["auth_url"], "https://auth.example.com/authorize");
    assert_eq!(body["setup"]["grant"]["state"], "waiting");

    h.fake
        .sign_in(GrantSlot::Draft(id.clone()), LINEAR_READ_ONLY);
    let setup = h.wait(&id, passed).await;
    assert_eq!(
        (setup.step, setup.grant),
        (SetupStep::Access, GrantStatus::SignedIn)
    );

    h.fake.promote_fails.store(true, Ordering::SeqCst);
    let (status, _) = h.act(&id, "finish", json!({})).await;
    assert_eq!(status, 500);
    assert!(
        h.state.mcp.list().is_empty(),
        "a half-added server is removed"
    );

    h.fake.promote_fails.store(false, Ordering::SeqCst);
    let (status, saved) = h.act(&id, "finish", json!({})).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["auth"], "oauth");
    assert!(h
        .fake
        .grants
        .lock()
        .unwrap()
        .contains_key(&GrantSlot::Server("linear".into())));
    h.assert_no_key();
}

#[tokio::test]
async fn commands_run_only_once_allowed_and_need_their_variables() {
    let h = harness().await;
    let setup = h.open("sentry").await;
    let id = setup.id.clone();
    assert_eq!(target(&setup), "npx -y @sentry/mcp-server@4.9.0");
    assert!(h.fake.contacted().is_empty());
    let (_, body) = h
        .act(&id, "approve", json!({ "target": target(&setup) }))
        .await;
    assert_eq!(
        (body["step"].as_str(), body["auth"].as_str()),
        (Some("connect"), Some("key"))
    );
    assert!(h.fake.contacted().is_empty(), "waits for the values");

    h.act(
        &id,
        "connect/values",
        json!({ "values": { "SENTRY_AUTH_TOKEN": SENTINEL } }),
    )
    .await;
    let setup = h.wait(&id, passed).await;
    assert_eq!(setup.step, SetupStep::Access);
    assert_eq!(h.fake.contacted()[0].1["SENTRY_AUTH_TOKEN"], SENTINEL);
    assert!(!serde_json::to_string(&setup).unwrap().contains(SENTINEL));

    let (_, body) = h
        .act(
            &id,
            "custom",
            json!({ "command_line": "npx -y @sentry/mcp-server@4.8.0 --verbose" }),
        )
        .await;
    let edited: McpSetup = serde_json::from_value(body).unwrap();
    assert_eq!(
        edited.approved_target, None,
        "an edited command is allowed again"
    );
    assert_eq!(edited.test, None);
    let inputs = |setup: &McpSetup| {
        let chosen = super::selected(setup).unwrap();
        chosen
            .inputs
            .iter()
            .map(|i| i.name.clone())
            .collect::<Vec<_>>()
    };
    assert!(inputs(&edited).contains(&"SENTRY_AUTH_TOKEN".to_string()));
    let (_, body) = h
        .act(
            &id,
            "custom",
            json!({ "command_line": "npx -y other-server" }),
        )
        .await;
    assert!(inputs(&serde_json::from_value(body).unwrap()).is_empty());

    let (status, body) = h
        .act(
            &id,
            "custom",
            json!({ "command_line": "npx server | tee log" }),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = h
        .act(
            &id,
            "custom",
            json!({ "command_line": format!("npx server --api-key {SENTINEL}") }),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(!body.to_string().contains(SENTINEL));
}

#[tokio::test]
async fn an_unreachable_registry_still_shows_this_macs_servers() {
    let mut h = harness().await;
    h.setups.registry_url = "http://127.0.0.1:1".into();
    h.state.mcp_setups = h.setups.clone();
    h.fake.local.lock().unwrap().push(DiscoveredMcpServer {
        source: "claude".into(),
        source_label: "Claude Code".into(),
        config: serde_json::from_value(json!({ "id": "acme", "name": "acme", "transport": "http", "url": "https://acme.example.com/mcp" })).unwrap(),
        already_configured: false,
    });
    let setup = h
        .setups
        .open_card(
            &h.state,
            OpenRequest {
                query: "acme".into(),
                ..Default::default()
            },
        )
        .unwrap();
    let setup = h.wait(&setup.id, |s| s.step == SetupStep::Address).await;
    assert_eq!(
        setup.lookup_error.as_deref(),
        Some(catalog::REGISTRY_UNREACHABLE)
    );
    assert_eq!(target(&setup), "https://acme.example.com/mcp");
}

#[tokio::test]
async fn agent_sessions_are_refused_everywhere() {
    let h = harness().await;
    let setup = h.open("linear").await;
    let chat = h.state.db.create_orchestrator_chat("agy", "model").unwrap();
    let token = h.state.session_tokens.mint(&chat.id, "agy", "/tmp");

    // Without the auth middleware, so the handlers' own check is what answers.
    let router = super::routes::router()
        .layer(axum::Extension(AuthContext::AgentSession(token.clone())))
        .with_state(h.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bare = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });

    let actions = [
        "select",
        "custom",
        "approve",
        "connect/oauth",
        "connect/values",
        "test",
        "finish",
        "back",
        "access",
        "sign-out",
        "remove",
        "dismiss",
    ];
    for base in [&h.base, &bare] {
        let list = format!("{base}/api/mcp/setups");
        let response = h
            .client
            .get(&list)
            .bearer_auth(&token.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403);
        let urls = std::iter::once(list.clone())
            .chain(actions.iter().map(|a| format!("{list}/{}/{a}", setup.id)));
        for url in urls {
            let response = h
                .client
                .post(&url)
                .bearer_auth(&token.token)
                .json(&json!({ "query": "linear", "target": LINEAR_READ_ONLY }))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 403, "{url}");
        }
    }
    assert_eq!(h.setups.list(), vec![setup]);
}

#[tokio::test]
async fn open_cards_are_picked_up_after_a_restart() {
    let h = harness().await;
    h.requires(LINEAR_READ_ONLY, ConnectErrorKind::Refused);
    let keyed = h.open("linear").await;
    h.act(&keyed.id, "approve", json!({ "target": LINEAR_READ_ONLY }))
        .await;
    h.wait(&keyed.id, |s| s.auth == Some(AuthNeed::Key)).await;
    h.act(
        &keyed.id,
        "connect/values",
        json!({ "values": { "Authorization": SENTINEL } }),
    )
    .await;
    h.wait(&keyed.id, |s| s.step == SetupStep::Access).await;

    let gate = Arc::new(Semaphore::new(0));
    *h.fake.gate.lock().unwrap() = Some(gate);
    let testing = h.typed("acme", "https://acme.example.com/mcp").await;
    h.act(
        &testing.id,
        "approve",
        json!({ "target": "https://acme.example.com/mcp" }),
    )
    .await;

    let mut stored: Vec<McpSetup> = serde_json::from_str(&h.file("mcp_setups.json")).unwrap();
    let mut looking = stored[1].clone();
    looking.id = "mcps-looking".into();
    looking.query = "sentry".into();
    looking.step = SetupStep::Lookup;
    looking.candidates.clear();
    looking.selected = None;
    looking.approved_target = None;
    looking.test = None;
    stored.push(looking);
    let dir = h.dir.join("restarted");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("mcp_setups.json"),
        serde_json::to_vec(&stored).unwrap(),
    )
    .unwrap();

    let (state, _) = app_state(&dir, &h.registry_url);
    state.mcp_setups.start(&state);
    let cards = state.mcp_setups.list();
    assert_eq!((cards[0].step, &cards[0].test), (SetupStep::Connect, &None));
    assert_eq!((cards[1].step, &cards[1].test), (SetupStep::Connect, &None));
    for _ in 0..500 {
        if state.mcp_setups.get("mcps-looking").unwrap().step == SetupStep::Address {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the lookup was not run again");
}

fn save_oauth_server(state: &ServerState) {
    state
        .mcp
        .upsert(UpsertMcpServerReq {
            id: "linear".into(),
            name: "Linear".into(),
            transport: "http".into(),
            url: LINEAR_FULL.into(),
            enabled: true,
            oauth: true,
            agents: vec!["claude".into()],
            ..Default::default()
        })
        .unwrap();
}

/// What the relay causes when an agent calls a server whose saved sign-in stopped working.
async fn expire(h: &Harness) {
    let _ = h.fake.events.send(GrantEvent {
        slot: GrantSlot::Server("linear".into()),
        status: GrantStatus::Failed {
            message: "Sign in again.".into(),
        },
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
}

fn card_events(h: &mut Harness) -> usize {
    std::iter::from_fn(|| h.events.try_recv().ok())
        .filter(|e| matches!(e, OrchEvent::McpSetupUpdated { .. }))
        .count()
}

#[tokio::test]
async fn an_expired_sign_in_puts_up_one_card() {
    let mut h = harness().await;
    save_oauth_server(&h.state);
    expire(&h).await;
    assert_eq!(card_events(&mut h), 1);
    expire(&h).await;
    expire(&h).await;
    assert_eq!(
        card_events(&mut h),
        0,
        "retries don't republish an unchanged card"
    );
    let cards = h.setups.list();
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(
        (card.mode, card.step, card.sign_in_expired),
        (SetupMode::Edit, SetupStep::Connect, true)
    );
    assert_eq!(card.approved_target.as_deref(), Some(LINEAR_FULL));

    let id = card.id.clone();
    let (status, body) = h.act(&id, "connect/oauth", json!({})).await;
    assert_eq!(status, 200, "{body}");
    expire(&h).await;
    assert_eq!(h.setups.get(&id).unwrap().grant, GrantStatus::Waiting);

    let gate = Arc::new(Semaphore::new(0));
    *h.fake.gate.lock().unwrap() = Some(gate.clone());
    h.fake.sign_in(GrantSlot::Draft(id.clone()), LINEAR_FULL);
    h.wait(&id, |s| s.test == Some(SetupTest::Running)).await;
    card_events(&mut h);
    expire(&h).await;
    let card = h.setups.get(&id).unwrap();
    assert_eq!(
        (card.grant, card.test),
        (GrantStatus::SignedIn, Some(SetupTest::Running))
    );
    assert_eq!(card_events(&mut h), 0);
    gate.add_permits(1);
    let card = h.wait(&id, |s| s.step == SetupStep::Manage).await;
    assert!(passed(&card) && !card.sign_in_expired);
    assert!(h
        .fake
        .grants
        .lock()
        .unwrap()
        .contains_key(&GrantSlot::Server("linear".into())));
}

#[tokio::test]
async fn testing_renews_a_sign_in_the_server_ended_early() {
    let mut h = harness().await;
    save_oauth_server(&h.state);
    let server = GrantSlot::Server("linear".into());
    h.fake.sign_in(server.clone(), LINEAR_FULL);
    h.fake.ended_early.store(true, Ordering::SeqCst);
    let (_, body) = h
        .post("", json!({ "mode": "edit", "server_id": "linear" }))
        .await;
    let id = body["id"].as_str().unwrap().to_string();
    h.act(&id, "test", json!({})).await;
    h.wait(&id, passed).await;
    let sent: Vec<_> = h
        .fake
        .contacted()
        .into_iter()
        .map(|(_, headers)| headers["Authorization"].clone())
        .collect();
    assert_eq!(
        sent,
        [
            format!("Bearer {SENTINEL}"),
            format!("Bearer {SENTINEL}-renewed")
        ]
    );
    h.assert_no_key();
}

#[tokio::test]
async fn manages_a_saved_server() {
    let mut h = harness().await;
    save_oauth_server(&h.state);
    let (status, body) = h.post("", json!({ "query": "my Linear MCP" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (body["mode"].as_str(), body["step"].as_str()),
        (Some("edit"), Some("manage"))
    );
    let id = body["id"].as_str().unwrap().to_string();
    let (_, again) = h
        .post("", json!({ "query": "linear", "confirm_remove": true }))
        .await;
    assert_eq!(
        (again["id"].as_str(), again["confirm_remove"].as_bool()),
        (Some(id.as_str()), Some(true))
    );
    assert_eq!(h.setups.list().len(), 1);

    let (status, body) = h
        .act(&id, "access", json!({ "agents": [], "repos": [] }))
        .await;
    assert_eq!(
        (status, &body["server"]["agents"]),
        (200, &json!([])),
        "{body}"
    );
    let (status, _) = h.act(&id, "finish", json!({})).await;
    assert_eq!(status, 409);

    // Signed out, it says so and offers the sign-in again.
    assert_eq!(
        (body["server"]["auth"].as_str(), body["auth"].as_str()),
        (Some("none"), Some("sign_in"))
    );

    // A new address is allowed again, and drops the old sign-in once it works.
    h.fake.grants.lock().unwrap().insert(
        GrantSlot::Server("linear".into()),
        (LINEAR_FULL.into(), SENTINEL.into()),
    );
    h.act(&id, "back", json!({ "step": "address" })).await;
    h.act(
        &id,
        "custom",
        json!({ "url": "https://new.example.com/mcp" }),
    )
    .await;
    h.requires("https://new.example.com/mcp", ConnectErrorKind::Refused);
    h.act(
        &id,
        "approve",
        json!({ "target": "https://new.example.com/mcp" }),
    )
    .await;
    h.wait(&id, |s| s.auth == Some(AuthNeed::Key)).await;
    assert!(
        h.fake.contacted().last().unwrap().1.is_empty(),
        "the old sign-in isn't sent to a new address"
    );
    assert_eq!(h.state.mcp.get("linear").unwrap().url, LINEAR_FULL);
    h.act(
        &id,
        "connect/values",
        json!({ "values": { "Authorization": SENTINEL } }),
    )
    .await;
    let card = h
        .wait(&id, |s| s.step == SetupStep::Manage && passed(s))
        .await;
    let server = h.state.mcp.get("linear").unwrap();
    assert_eq!(
        (server.url.as_str(), server.oauth),
        ("https://new.example.com/mcp", false)
    );
    assert_eq!(card.server.unwrap().target, "https://new.example.com/mcp");
    assert!(h.fake.grants.lock().unwrap().is_empty());

    let (status, body) = h.act(&id, "sign-out", json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert!(h.fake.secrets.lock().unwrap().is_empty());

    let (status, body) = h.act(&id, "remove", json!({})).await;
    assert_eq!((status, &body), (200, &json!({ "removed": true })));
    assert!(h.state.mcp.list().is_empty() && h.setups.list().is_empty());
    h.assert_no_key();
}

async fn call_tool(h: &Harness, token: &str, role: &str, args: Value) -> Value {
    h.client
        .post(format!("{}/mcp/orchestrator?role={role}", h.base))
        .bearer_auth(token)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "mcp_setup_open", "arguments": args } }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn say(h: &Harness, chat_id: &str, content: &str) {
    h.state
        .db
        .create_message(chat_id, "user", content, None, Vec::new())
        .unwrap();
}

#[tokio::test]
async fn rogers_tool_opens_one_card_from_the_users_words() {
    let h = harness().await;
    let chat = h.state.db.create_orchestrator_chat("agy", "model").unwrap();
    let token = h.state.session_tokens.mint(&chat.id, "agy", "/tmp").token;
    let repo = h.dir.to_string_lossy().into_owned();
    let project = h
        .state
        .db
        .create_project(
            serde_json::from_value::<CreateProjectReq>(json!({ "name": "App", "path": repo }))
                .unwrap(),
        )
        .unwrap();
    say(
        &h,
        &chat.id,
        &format!("[Target project: App (project_id: {})]\n\nI want a Linear MCP at https://mcp.linear.app/mcp", project.id),
    );
    let is_error = |reply: &Value| reply["result"]["isError"] == true;

    for address in [
        "https://evil.example.com/mcp",
        "https://mcp.linear.app",
        "lin_api_abcdefgh12345",
    ] {
        let reply = call_tool(
            &h,
            &token,
            "orchestrator",
            json!({ "name": "Linear", "address": address }),
        )
        .await;
        assert!(is_error(&reply), "{address}: {reply}");
    }
    assert!(h.setups.list().is_empty());

    let reply = call_tool(
        &h,
        &token,
        "orchestrator",
        json!({ "name": "Linear", "address": LINEAR_FULL }),
    )
    .await;
    assert!(!is_error(&reply), "{reply}");
    assert!(reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("\"opened\": true"));
    let reply = call_tool(
        &h,
        &token,
        "orchestrator",
        json!({ "name": "linear MCP server" }),
    )
    .await;
    assert!(!is_error(&reply), "{reply}");
    let cards = h.setups.list();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        (cards[0].step, target(&cards[0])),
        (SetupStep::Address, LINEAR_FULL.to_string())
    );
    assert_eq!(
        cards[0].request_text.as_deref(),
        Some("I want a Linear MCP at https://mcp.linear.app/mcp")
    );
    assert_eq!(cards[0].suggested_repo.as_deref(), Some(repo.as_str()));
    assert!(cards[0].approved_target.is_none() && h.fake.contacted().is_empty());

    say(&h, &chat.id, "add acme, my key is ghp_abcdefghijklmnop");
    call_tool(&h, &token, "orchestrator", json!({ "name": "acme" })).await;
    assert_eq!(h.setups.list()[1].request_text, None);

    // A new address for a saved server waits to be allowed.
    save_oauth_server(&h.state);
    say(&h, &chat.id, "move linear to https://new.example.com/mcp");
    let args =
        json!({ "name": "Linear", "action": "change", "address": "https://new.example.com/mcp" });
    let reply = call_tool(&h, &token, "orchestrator", args).await;
    assert!(!is_error(&reply), "{reply}");
    let edit = h.setups.list().pop().unwrap();
    assert_eq!(
        (edit.mode, edit.step, edit.approved_target.clone()),
        (SetupMode::Edit, SetupStep::Address, None)
    );
    assert_eq!(target(&edit), "https://new.example.com/mcp");
    h.state.mcp.delete("linear").unwrap();

    let reply = call_tool(
        &h,
        &token,
        "orchestrator",
        json!({ "name": "notion", "action": "remove" }),
    )
    .await;
    assert!(is_error(&reply));
    save_oauth_server(&h.state);
    let reply = call_tool(
        &h,
        &token,
        "orchestrator",
        json!({ "name": "notion", "action": "change" }),
    )
    .await;
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Linear"),
        "{reply}"
    );

    let worker_token = h
        .state
        .session_tokens
        .mint("otask_mcp_setup_worker", "claude", "/tmp")
        .token;
    let reply = call_tool(&h, &worker_token, "task-worker", json!({ "name": "acme2" })).await;
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Unknown tool"),
        "{reply}"
    );
    let listed: HashSet<&str> = crate::mcp::server::orchestrator::task_worker_tools()
        .iter()
        .map(|t| t.name)
        .collect();
    assert!(!listed.contains("mcp_setup_open"));
    assert_eq!(h.setups.list().len(), 3);
}
