use crate::app::ServerState;
use crate::build_app;
use crate::db::Database;
use crate::auth::devices::{device_route_allowed, DeviceService, PairError};
use crate::events::ServerEvent;
use crate::runtime::agent_registry::AgentRegistry;
use axum::http::{Method, StatusCode};
use futures_util::StreamExt;
use roger_protocol::{
    DeviceView, DevicesResponse, PairingCodeResponse, DEVICE_COOKIE_NAME, DEVICE_TOKEN_PREFIX,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Error as WsError;

pub(crate) const MASTER: &str = "hub-secret-token";

pub(crate) struct Hub {
    pub(crate) addr: std::net::SocketAddr,
    dir: PathBuf,
    pub(crate) state: ServerState,
    pub(crate) client: reqwest::Client,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("roger-devices-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn start_with(
    token: &str,
    devices: Option<DeviceService>,
    web_dir: Option<PathBuf>,
) -> Hub {
    start_custom(token, |state| {
        if let Some(devices) = devices {
            state.devices = devices;
        }
        state.web_dir = web_dir;
    })
    .await
}

pub(crate) async fn start_custom(token: &str, customize: impl FnOnce(&mut ServerState)) -> Hub {
    let dir = temp_dir("hub");
    let db = Database::open(&dir).unwrap();
    let agents = AgentRegistry::open(&dir).unwrap();
    let mut state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
    customize(&mut state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    state.views.set_address(addr);
    let app = build_app(state.clone(), Arc::new(token.to_string()));
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Hub {
        addr,
        dir,
        state,
        client: reqwest::Client::new(),
        server,
    }
}

async fn start() -> Hub {
    start_with(MASTER, None, None).await
}

impl Hub {
    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub(crate) fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    async fn new_code(&self) -> String {
        let resp = self
            .client
            .post(self.url("/api/devices/pairings"))
            .bearer_auth(MASTER)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        resp.json::<PairingCodeResponse>().await.unwrap().code
    }

    async fn pair_raw(&self, code: &str) -> reqwest::Response {
        self.client
            .post(self.url("/m/pair"))
            .json(&json!({ "code": code, "device_name": "Leon's iPhone" }))
            .send()
            .await
            .unwrap()
    }

    pub(crate) async fn pair(&self) -> (String, String) {
        let code = self.new_code().await;
        let resp = self.pair_raw(&code).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let set_cookie = resp
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let device_id = resp.json::<Value>().await.unwrap()["device_id"]
            .as_str()
            .unwrap()
            .to_string();
        let cookie = set_cookie.split(';').next().unwrap().to_string();
        (device_id, cookie)
    }

    fn device_get(&self, path: &str, cookie: &str) -> reqwest::RequestBuilder {
        self.client.get(self.url(path)).header("cookie", cookie)
    }

    fn device_write(
        &self,
        method: reqwest::Method,
        path: &str,
        cookie: &str,
    ) -> reqwest::RequestBuilder {
        self.client
            .request(method, self.url(path))
            .header("cookie", cookie)
            .header("origin", self.origin())
    }

    async fn ws(
        &self,
        cookie: &str,
        origin: Option<&str>,
    ) -> Result<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
        WsError,
    > {
        let mut req = format!("ws://{}/api/ws", self.addr)
            .into_client_request()
            .unwrap();
        req.headers_mut().insert("cookie", cookie.parse().unwrap());
        if let Some(origin) = origin {
            req.headers_mut().insert("origin", origin.parse().unwrap());
        }
        tokio_tungstenite::connect_async(req).await.map(|(s, _)| s)
    }
}

pub(crate) fn status_of(err: WsError) -> StatusCode {
    match err {
        WsError::Http(resp) => resp.status(),
        other => panic!("expected an HTTP rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn pairing_gives_a_cookie_that_opens_me_and_the_socket() {
    let hub = start().await;
    let code = hub.new_code().await;
    assert_eq!(code.len(), 9);
    assert_eq!(code.as_bytes()[4], b'-');

    let resp = hub.pair_raw(&code.replace('-', "").to_lowercase()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let set_cookie = resp
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    for attr in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/", "Max-Age=31536000"] {
        assert!(set_cookie.contains(attr), "{set_cookie} lacks {attr}");
    }
    assert!(set_cookie.starts_with(&format!("{DEVICE_COOKIE_NAME}={DEVICE_TOKEN_PREFIX}")));
    let cookie = set_cookie.split(';').next().unwrap();

    let me = hub.device_get("/api/devices/me", cookie).send().await.unwrap();
    assert_eq!(me.status(), StatusCode::OK);
    let view: DeviceView = me.json().await.unwrap();
    assert_eq!(view.name, "Leon's iPhone");
    assert!(view.revoked_at.is_none());

    let mut socket = hub.ws(cookie, Some(&hub.origin())).await.unwrap();
    socket.close(None).await.unwrap();

    let anonymous = hub.client.get(hub.url("/api/devices/me")).send().await.unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let master = hub
        .client
        .get(hub.url("/api/devices/me"))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap();
    assert_eq!(master.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn socket_upgrade_with_a_foreign_origin_is_refused() {
    let hub = start_custom(MASTER, |state| {
        state.hub_identity.hub = true;
    })
    .await;
    let (_, cookie) = hub.pair().await;
    for origin in [Some("https://evil.example"), None] {
        let err = hub.ws(&cookie, origin).await.unwrap_err();
        assert_eq!(status_of(err), StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn device_writes_need_a_matching_origin() {
    let hub = start_custom(MASTER, |state| {
        state.hub_identity.hub = true;
    })
    .await;
    let (_, cookie) = hub.pair().await;
    let url = hub.url("/api/settings");
    let no_origin = hub
        .client
        .patch(&url)
        .header("cookie", &cookie)
        .json(&json!({ "theme": "dark" }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin.status(), StatusCode::FORBIDDEN);
    let foreign = hub
        .client
        .patch(&url)
        .header("cookie", &cookie)
        .header("origin", "https://evil.example")
        .json(&json!({ "theme": "dark" }))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
    let ok = hub
        .device_write(reqwest::Method::PATCH, "/api/settings", &cookie)
        .json(&json!({ "theme": "dark" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
}

#[tokio::test]
async fn configured_origins_are_accepted() {
    let devices = DeviceService::configured(
        Some("https://mac.tail1234.ts.net".to_string()),
        vec!["https://alias.example".to_string()],
        Duration::from_secs(300),
    );
    let hub = start_with(MASTER, Some(devices), None).await;
    let (_, cookie) = hub.pair().await;
    for (origin, expected) in [
        ("https://mac.tail1234.ts.net", true),
        ("https://alias.example", true),
        ("https://other.example", false),
    ] {
        let resp = hub
            .client
            .patch(hub.url("/api/settings"))
            .header("cookie", &cookie)
            .header("origin", origin)
            .json(&json!({ "theme": "dark" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status() == StatusCode::OK, expected, "{origin}");
    }
    let forwarded = hub
        .client
        .patch(hub.url("/api/settings"))
        .header("cookie", &cookie)
        .header("x-forwarded-host", "phone.example")
        .header("origin", "https://phone.example")
        .json(&json!({ "theme": "dark" }))
        .send()
        .await
        .unwrap();
    assert_eq!(forwarded.status(), StatusCode::OK);
}

#[tokio::test]
async fn install_url_uses_the_public_url() {
    let devices = DeviceService::configured(
        Some("https://mac.tail1234.ts.net/".to_string()),
        vec![],
        Duration::from_secs(300),
    );
    let hub = start_with(MASTER, Some(devices), None).await;
    let resp = hub
        .client
        .post(hub.url("/api/devices/pairings"))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap();
    let body: PairingCodeResponse = resp.json().await.unwrap();
    assert_eq!(
        body.install_url.as_deref(),
        Some("https://mac.tail1234.ts.net/m/")
    );
}

#[tokio::test]
async fn wrong_expired_and_reused_codes_are_refused() {
    let hub = start().await;
    assert_eq!(hub.pair_raw("ZZZZ-ZZZZ").await.status(), StatusCode::BAD_REQUEST);

    let code = hub.new_code().await;
    assert_eq!(hub.pair_raw(&code).await.status(), StatusCode::OK);
    assert_eq!(hub.pair_raw(&code).await.status(), StatusCode::BAD_REQUEST);

    let expiring = DeviceService::configured(None, vec![], Duration::ZERO);
    let hub = start_with(MASTER, Some(expiring), None).await;
    let code = hub.new_code().await;
    assert_eq!(hub.pair_raw(&code).await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn five_wrong_tries_burn_the_code() {
    let hub = start().await;
    let code = hub.new_code().await;
    for _ in 0..5 {
        assert_eq!(hub.pair_raw("AAAA-AAAA").await.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(hub.pair_raw(&code).await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn failed_pairing_is_rate_limited_globally() {
    let hub = start().await;
    let code = hub.new_code().await;
    for _ in 0..10 {
        hub.pair_raw("AAAA-AAAA").await;
    }
    assert_eq!(
        hub.pair_raw(&code).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn revoking_a_device_closes_its_socket_and_ends_its_access() {
    let hub = start().await;
    let (device_id, cookie) = hub.pair().await;
    let mut socket = hub.ws(&cookie, Some(&hub.origin())).await.unwrap();
    let mut events = hub.state.events.subscribe();

    let revoke = hub
        .client
        .delete(hub.url(&format!("/api/devices/{device_id}")))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap();
    assert_eq!(revoke.status(), StatusCode::NO_CONTENT);

    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match socket.next().await {
                None | Some(Err(_)) | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) => {
                    break
                }
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "socket stayed open after revoke");

    let me = hub.device_get("/api/devices/me", &cookie).send().await.unwrap();
    assert_eq!(me.status(), StatusCode::UNAUTHORIZED);

    let ServerEvent::DevicesUpdated(update) = events.recv().await.unwrap() else {
        panic!("expected devices:updated");
    };
    assert!(update.devices.iter().any(|d| d.id == device_id && d.revoked_at.is_some()));

    let missing = hub
        .client
        .delete(hub.url("/api/devices/dev_nope"))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pairing_publishes_devices_updated() {
    let hub = start().await;
    let mut events = hub.state.events.subscribe();
    let (device_id, _) = hub.pair().await;
    let ServerEvent::DevicesUpdated(update) = events.recv().await.unwrap() else {
        panic!("expected devices:updated");
    };
    assert_eq!(update.devices.len(), 1);
    assert_eq!(update.devices[0].id, device_id);
}

#[test]
fn devices_updated_serialises_to_the_wire_shape() {
    let event = ServerEvent::DevicesUpdated(DevicesResponse { devices: vec![] });
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({ "type": "devices:updated", "payload": { "devices": [] } })
    );
}

#[tokio::test]
async fn devices_are_denied_the_sensitive_routes() {
    let hub = start_custom(MASTER, |state| {
        state.hub_identity.hub = true;
    })
    .await;
    let (_, cookie) = hub.pair().await;
    for (method, path) in [
        (reqwest::Method::GET, "/api/vault/status"),
        (reqwest::Method::POST, "/api/vault/secrets"),
        (reqwest::Method::GET, "/api/projects/p1/secrets"),
        (reqwest::Method::GET, "/api/projects/p1/secrets/KEY"),
        (reqwest::Method::GET, "/api/workers"),
        (reqwest::Method::POST, "/api/workers/pair"),
        (reqwest::Method::GET, "/api/sync/status"),
        (reqwest::Method::POST, "/api/dev/prepare-reload"),
        (reqwest::Method::GET, "/api/devices"),
        (reqwest::Method::POST, "/api/devices/pairings"),
        (reqwest::Method::DELETE, "/api/devices/dev_x"),
        (reqwest::Method::PATCH, "/api/hub"),
        (reqwest::Method::GET, "/mcp/orchestrator"),
        (reqwest::Method::POST, "/mcp/external/x"),
        (reqwest::Method::GET, "/api/mcp"),
        (reqwest::Method::POST, "/api/mcp/import"),
        (reqwest::Method::POST, "/api/mcp/setups/s1/connect/values"),
        (reqwest::Method::POST, "/api/integrations/test"),
        (reqwest::Method::POST, "/api/integrations/browser/install"),
        (reqwest::Method::POST, "/api/terminal-cards/t1/handover-env"),
    ] {
        let resp = hub
            .device_write(method.clone(), path, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{method} {path}");
    }
    let hub_get = hub.device_get("/api/hub", &cookie).send().await.unwrap();
    assert_eq!(hub_get.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_paired_phone_may_start_a_thread() {
    let hub = start_custom(MASTER, |state| {
        state.hub_identity.hub = true;
    })
    .await;
    let (_, cookie) = hub.pair().await;
    let resp = hub
        .device_write(
            reqwest::Method::POST,
            "/api/chats/chat_missing/messages/stream",
            &cookie,
        )
        .json(&json!({ "content": "Add a share button" }))
        .send()
        .await
        .unwrap();
    assert_ne!(resp.status(), StatusCode::FORBIDDEN);
    assert_ne!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn route_deny_list_decisions() {
    let allowed = |m: Method, p: &str| device_route_allowed(&m, p);
    assert!(allowed(Method::GET, "/api/devices/me"));
    assert!(!allowed(Method::POST, "/api/devices/me"));
    assert!(!allowed(Method::GET, "/api/devices"));
    assert!(allowed(Method::GET, "/api/hub"));
    assert!(!allowed(Method::POST, "/api/hub"));
    assert!(allowed(Method::GET, "/api/projects"));
    assert!(allowed(Method::GET, "/api/projects/p1"));
    assert!(!allowed(Method::PUT, "/api/projects/p1/secrets/K"));
    assert!(allowed(Method::GET, "/api/workersish"));
    assert!(allowed(Method::POST, "/api/machines/mini/tools/cargo-nextest/install"));
    assert!(!allowed(Method::GET, "/api/mcp/setups"));
    assert!(allowed(Method::GET, "/api/integrations/linear/issues"));
    assert!(allowed(Method::GET, "/api/settings"));
    assert!(allowed(Method::GET, "/api/ws"));
    assert!(allowed(Method::GET, "/api/view"));
}

#[tokio::test]
async fn settings_are_redacted_for_devices() {
    let hub = start_custom(MASTER, |state| {
        state.hub_identity.hub = true;
    })
    .await;
    let (_, cookie) = hub.pair().await;
    let set = hub
        .client
        .patch(hub.url("/api/settings"))
        .bearer_auth(MASTER)
        .json(&json!({ "linear_api_key": "lin_api_secret" }))
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);

    let master: Value = hub
        .client
        .get(hub.url("/api/settings"))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(master["linear_api_key"], "lin_api_secret");

    let device: Value = hub
        .device_get("/api/settings", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(device["linear_api_key"], "");
    assert_eq!(device["slack_user_token"], "");
    assert_eq!(device["slack_bot_token"], "");

    for body in [
        json!({ "linear_api_key": "x" }),
        json!({ "slack_bot_token": "x" }),
        json!({ "slack_user_token": "x", "theme": "dark" }),
    ] {
        let resp = hub
            .device_write(reqwest::Method::PATCH, "/api/settings", &cookie)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{body}");
    }

    let patched: Value = hub
        .device_write(reqwest::Method::PATCH, "/api/settings", &cookie)
        .json(&json!({ "theme": "light" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["theme"], "light");
    assert_eq!(patched["linear_api_key"], "");
}

#[tokio::test]
async fn master_and_agent_tokens_behave_as_before() {
    let hub = start().await;
    let dir = hub.dir.to_string_lossy().to_string();
    let agent = hub.state.session_tokens.mint("chat-1", "claude", &dir).token;

    for path in ["/api/devices", "/api/hub", "/api/settings", "/api/vault/status"] {
        let resp = hub
            .client
            .get(hub.url(path))
            .bearer_auth(MASTER)
            .send()
            .await
            .unwrap();
        assert_ne!(resp.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_ne!(resp.status(), StatusCode::FORBIDDEN, "{path}");
    }
    let agent_health = hub
        .client
        .get(hub.url("/api/health"))
        .bearer_auth(&agent)
        .send()
        .await
        .unwrap();
    assert_eq!(agent_health.status(), StatusCode::OK);
    let agent_devices = hub
        .client
        .get(hub.url("/api/devices"))
        .bearer_auth(&agent)
        .send()
        .await
        .unwrap();
    assert_eq!(agent_devices.status(), StatusCode::FORBIDDEN);
    let agent_pairing = hub
        .client
        .post(hub.url("/api/devices/pairings"))
        .bearer_auth(&agent)
        .send()
        .await
        .unwrap();
    assert_eq!(agent_pairing.status(), StatusCode::FORBIDDEN);
    let wrong = hub
        .client
        .get(hub.url("/api/devices"))
        .bearer_auth("nope")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_device_cookie_authorises_nothing_without_a_master_token() {
    let hub = start_with("", None, None).await;
    let me = hub
        .client
        .get(hub.url("/api/devices/me"))
        .header("cookie", format!("{DEVICE_COOKIE_NAME}={DEVICE_TOKEN_PREFIX}abc"))
        .send()
        .await
        .unwrap();
    assert_eq!(me.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_forged_cookie_is_unauthorised() {
    let hub = start().await;
    let forged = format!("{DEVICE_COOKIE_NAME}={DEVICE_TOKEN_PREFIX}{}", "0".repeat(64));
    let resp = hub.device_get("/api/devices/me", &forged).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let tailscale = hub
        .client
        .get(hub.url("/api/devices/me"))
        .header("tailscale-user-login", "leon@example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(tailscale.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn last_seen_is_recorded_on_first_use() {
    let hub = start().await;
    let (device_id, cookie) = hub.pair().await;
    assert!(hub.state.db.get_device(&device_id).unwrap().unwrap().last_seen_at.is_none());
    hub.device_get("/api/devices/me", &cookie).send().await.unwrap();
    assert!(hub.state.db.get_device(&device_id).unwrap().unwrap().last_seen_at.is_some());
}

#[test]
fn code_store_rules() {
    let svc = DeviceService::configured(None, vec![], Duration::from_secs(300));
    let (code, _) = svc.issue_code();
    assert!(!code.contains(['0', 'O', '1', 'I', 'L']));
    assert_eq!(svc.redeem("AAAA-AAAA"), Err(PairError::Invalid));
    assert_eq!(svc.redeem(&code.to_lowercase()), Ok(()));
    assert_eq!(svc.redeem(&code), Err(PairError::Invalid));

    assert!(svc.should_touch("d1"));
    assert!(!svc.should_touch("d1"));
    assert!(svc.should_touch("d2"));
}

#[test]
fn devices_table_is_not_synced() {
    assert!(crate::sync::catalog::CATALOG
        .tables
        .iter()
        .all(|t| t.name != "devices"));
}

fn web_fixture() -> PathBuf {
    let dir = temp_dir("web");
    std::fs::write(dir.join("index.html"), "<html>roger</html>").unwrap();
    std::fs::write(dir.join("sw.js"), "self.skipWaiting()").unwrap();
    std::fs::write(dir.join("app.wasm"), [0, 97, 115, 109]).unwrap();
    std::fs::write(dir.join("manifest.webmanifest"), "{}").unwrap();
    std::fs::write(dir.join("app.js"), "1").unwrap();
    dir
}

#[tokio::test]
async fn m_serves_the_web_client_with_security_headers() {
    let web = web_fixture();
    let hub = start_with(MASTER, None, Some(web.clone())).await;
    let get = |path: &str| hub.client.get(hub.url(path)).send();

    let index = get("/m/").await.unwrap();
    assert_eq!(index.status(), StatusCode::OK);
    let headers = index.headers().clone();
    assert!(headers["content-security-policy"]
        .to_str()
        .unwrap()
        .starts_with("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'"));
    assert!(headers["content-security-policy"]
        .to_str()
        .unwrap()
        .ends_with("frame-ancestors 'none'"));
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(headers["cache-control"], "no-cache");
    assert_eq!(index.text().await.unwrap(), "<html>roger</html>");

    let wasm = get("/m/app.wasm").await.unwrap();
    assert_eq!(wasm.headers()["content-type"], "application/wasm");
    assert_eq!(wasm.headers()["x-content-type-options"], "nosniff");
    let manifest = get("/m/manifest.webmanifest").await.unwrap();
    assert_eq!(manifest.headers()["content-type"], "application/manifest+json");
    let sw = get("/m/sw.js").await.unwrap();
    assert_eq!(sw.headers()["cache-control"], "no-cache");

    let route = get("/m/cards/abc").await.unwrap();
    assert_eq!(route.status(), StatusCode::OK);
    assert_eq!(route.text().await.unwrap(), "<html>roger</html>");
    let missing_asset = get("/m/missing.js").await.unwrap();
    assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);

    let no_slash = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(hub.url("/m"))
        .send()
        .await
        .unwrap();
    assert!(no_slash.status().is_redirection());

    let traversal = get("/m/..%2f..%2fetc/passwd").await.unwrap();
    assert!(!traversal.status().is_success() || traversal.text().await.unwrap().contains("roger"));
    let _ = std::fs::remove_dir_all(web);
}

#[tokio::test]
async fn m_without_a_built_client_is_404() {
    let hub = start_with(MASTER, None, Some(PathBuf::from("/nonexistent/roger-web"))).await;
    let resp = hub.client.get(hub.url("/m/")).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(resp.text().await.unwrap(), "Roger web client not built");
}

#[tokio::test]
async fn a_paired_phone_sees_the_hub_workers_without_their_secrets() {
    use roger_backend_models::worker_types::{
        WorkerAgentCapability, WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus,
        WorkerTelemetry,
    };
    use tokio_tungstenite::tungstenite::Message;

    let hub = start_custom(MASTER, |state| {
        state.hub_identity.hub = true;
    })
    .await;
    let (_, cookie) = hub.pair().await;
    hub.state
        .db
        .insert_worker_node(&WorkerNodeRecord {
            id: "node_studio".into(),
            worker_id: None,
            moved_to_hub: None,
            name: "Studio".into(),
            tailscale_url: "http://100.64.0.9:47822".into(),
            token_secret_key: "worker_node_token_node_studio".into(),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: true,
            routing_priority: 100,
            max_slots_override: Some(4),
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                agents: vec![WorkerAgentCapability {
                    id: "claude".into(),
                    available: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            telemetry: WorkerTelemetry {
                active_slots: 1,
                cpu_pct: 42.0,
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: Some("2026-12-30T10:00:00Z".into()),
            last_error: Some("secret-ish detail".into()),
            created_at: "2026-12-30T09:00:00Z".into(),
            updated_at: "2026-12-30T09:00:00Z".into(),
        })
        .unwrap();

    let resp = hub.device_get("/api/hub/workers", &cookie).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["reachable"], json!(true));
    assert_eq!(body["hub_name"], json!(hub.state.hub_identity.name));
    let worker = body["workers"][0].as_object().unwrap();
    let mut keys: Vec<&str> = worker.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "active_slots",
            "enabled",
            "id",
            "last_seen_at",
            "max_slots",
            "name",
            "no_project_work",
            "providers",
            "status"
        ]
    );
    assert_eq!(worker["id"], json!("node_studio"));
    assert_eq!(worker["status"], json!("online"));
    assert_eq!(worker["active_slots"], json!(1));
    assert_eq!(worker["max_slots"], json!(4));
    assert_eq!(worker["providers"], json!(["claude"]));
    assert!(!body.to_string().contains("100.64.0.9"));

    let workers = hub.device_get("/api/workers", &cookie).send().await.unwrap();
    assert_eq!(workers.status(), StatusCode::FORBIDDEN);

    let mut socket = hub.ws(&cookie, Some(&hub.origin())).await.unwrap();
    hub.state
        .db
        .update_worker_node_runtime(
            "node_studio",
            WorkerNodeStatus::Offline,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
    hub.state.workers.publish_views(&hub.state);

    let roster = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let Some(Ok(Message::Text(text))) = socket.next().await else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            assert_ne!(frame["type"], json!("workers:updated"));
            if frame["type"] == json!("hub:workers_updated") {
                break frame["payload"].clone();
            }
        }
    })
    .await
    .expect("hub:workers_updated never reached the device socket");
    assert_eq!(roster["workers"][0]["status"], json!("offline"));
    assert!(!roster.to_string().contains("100.64.0.9"));
}
