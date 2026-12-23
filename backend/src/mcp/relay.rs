//! Forwards agents' requests to remote MCP servers, adding the keys or sign-in Roger holds, so no
//! agent process ever sees them. Also serves the page a browser sign-in returns to.

use crate::http::{AppState, AuthContext};
use crate::mcp::oauth::{CallbackQuery, GrantSlot};
use crate::mcp::registry::{
    expand_env_placeholders, host_label, is_secure_url, McpServerConfig, RelayRefusal,
};
use crate::runtime::acp_manager::SessionTokenInfo;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;

const MAX_REQUEST_BYTES: usize = 25 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const SIGN_IN_NEEDED_CODE: i32 = -32001;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/mcp/external/{id}",
            post(relay)
                .get(relay)
                .delete(relay)
                .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
        .route("/oauth/mcp/callback", get(sign_in_callback))
}

struct Upstream {
    server: McpServerConfig,
    url: String,
    headers: HeaderMap,
}

async fn relay(
    State(state): State<AppState>,
    Path(id): Path<String>,
    method: Method,
    auth: Option<Extension<AuthContext>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(Extension(AuthContext::AgentSession(session))) = auth else {
        return refuse(
            StatusCode::FORBIDDEN,
            "Only agent sessions can use the MCP relay",
        );
    };
    let upstream = {
        let state = state.clone();
        let method = method.clone();
        let body = body.clone();
        tokio::task::spawn_blocking(move || resolve(&state, &id, &session, &method, &body)).await
    };
    match upstream {
        Ok(Ok(upstream)) => forward(&state, upstream, method, &headers, body).await,
        Ok(Err(response)) => response,
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// Every check runs on every request: removing or limiting a server takes effect at once.
#[allow(clippy::result_large_err)]
fn resolve(
    state: &AppState,
    id: &str,
    session: &SessionTokenInfo,
    method: &Method,
    body: &[u8],
) -> Result<Upstream, Response> {
    let server = state
        .mcp
        .relay_target(
            id,
            &session.provider_id,
            std::path::Path::new(&session.workspace_dir),
        )
        .map_err(|refusal| match refusal {
            RelayRefusal::NotFound | RelayRefusal::NotHttp => {
                refuse(StatusCode::NOT_FOUND, "No such MCP server")
            }
            RelayRefusal::Disabled => refuse(StatusCode::FORBIDDEN, "This MCP server is off"),
            RelayRefusal::NotAllowed => refuse(
                StatusCode::FORBIDDEN,
                "This MCP server isn't available to this agent here",
            ),
        })?;
    if !server.repos.is_empty() {
        let chat = state
            .db
            .get_chat(&session.chat_id)
            .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, &e))?;
        if chat.is_some_and(|c| c.is_orchestrator) {
            return Err(refuse(
                StatusCode::FORBIDDEN,
                "This MCP server is limited to certain repos",
            ));
        }
    }

    let url = expand_env_placeholders(&server.url);
    if (server.oauth || !server.secret_headers.is_empty()) && !is_secure_url(&url) {
        let message = format!("Roger only sends {}'s key over https.", server.name);
        return Err(unavailable(method, body, &message));
    }
    let resolved = state
        .mcp
        .resolved_headers(&server)
        .map_err(|e| unavailable(method, body, &e))?;
    let mut headers = HeaderMap::new();
    for (name, value) in resolved {
        let parsed = HeaderName::from_bytes(name.as_bytes())
            .ok()
            .zip(HeaderValue::from_str(&value).ok());
        let Some((name, mut value)) = parsed else {
            let message = format!("{} has a saved header Roger can't send.", server.name);
            return Err(unavailable(method, body, &message));
        };
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    Ok(Upstream {
        server,
        url,
        headers,
    })
}

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            // No overall timeout: event streams stay open for as long as the session does.
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .expect("build the MCP relay's HTTP client")
    })
}

fn is_forwarded_request_header(name: &HeaderName) -> bool {
    matches!(name.as_str(), "content-type" | "accept" | "last-event-id")
        || name.as_str().starts_with("mcp-")
}

async fn forward(
    state: &AppState,
    upstream: Upstream,
    method: Method,
    request_headers: &HeaderMap,
    body: Bytes,
) -> Response {
    let Upstream {
        server,
        url,
        headers: saved,
    } = upstream;
    let host = host_label(&url);
    let slot = GrantSlot::Server(server.id.clone());
    let mut headers = HeaderMap::new();
    for (name, value) in request_headers {
        if is_forwarded_request_header(name) {
            headers.append(name, value.clone());
        }
    }
    headers.extend(saved);

    let send = |headers: HeaderMap| {
        http_client()
            .request(method.clone(), &url)
            .headers(headers)
            .body(body.clone())
            .send()
    };
    let needs_sign_in = || {
        state.mcp_oauth.report_sign_in_needed(
            &slot,
            format!("Your sign-in to {host} has ended. Sign in again."),
        );
        let message = format!(
            "{} needs you to sign in again. Roger has opened a card for it.",
            server.name
        );
        unavailable(&method, &body, &message)
    };

    let mut attempt = 0;
    let response = loop {
        let mut headers = headers.clone();
        if server.oauth {
            match state.mcp_oauth.access_token(&slot, &url, attempt > 0).await {
                Ok(Some(token)) => {
                    let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {token}")) else {
                        return needs_sign_in();
                    };
                    value.set_sensitive(true);
                    headers.insert(header::AUTHORIZATION, value);
                }
                Ok(None) => return needs_sign_in(),
                Err(e) => return unavailable(&method, &body, &e),
            }
        }
        let response = match send(headers).await {
            Ok(response) => response,
            Err(_) => return unavailable(&method, &body, &format!("Roger couldn't reach {host}.")),
        };
        // A 401 passed on would make the agent start a sign-in of its own.
        if response.status() != reqwest::StatusCode::UNAUTHORIZED {
            break response;
        }
        if !server.oauth {
            let message = format!(
                "{} didn't accept Roger's key. Check it in Roger's settings.",
                server.name
            );
            return unavailable(&method, &body, &message);
        }
        if attempt > 0 {
            return needs_sign_in();
        }
        attempt += 1;
    };

    if response.status().is_redirection() {
        let message = format!("{host} tried to redirect the request, which Roger doesn't follow.");
        return unavailable(&method, &body, &message);
    }
    let status = response.status();
    let mut passed = HeaderMap::new();
    for (name, value) in response.headers() {
        if *name == header::CONTENT_TYPE
            || *name == header::CACHE_CONTROL
            || name.as_str().starts_with("mcp-")
        {
            passed.append(name, value.clone());
        }
    }
    let stream = response.bytes_stream();
    let mut out = Response::new(Body::from_stream(stream));
    *out.status_mut() = status;
    *out.headers_mut() = passed;
    out
}

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// Says why a server can't be used in a way the agent shows rather than acts on: an HTTP 401
/// would make it start a sign-in of its own.
fn unavailable(method: &Method, body: &[u8], message: &str) -> Response {
    if *method != Method::POST {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let error = |request: &Value| {
        let id = request.get("id").filter(|id| !id.is_null())?;
        request.get("method")?;
        Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": SIGN_IN_NEEDED_CODE, "message": message }
        }))
    };
    let reply = match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(batch)) => {
            let errors: Vec<Value> = batch.iter().filter_map(error).collect();
            (!errors.is_empty()).then_some(Value::Array(errors))
        }
        Ok(request) => error(&request),
        Err(_) => None,
    };
    match reply {
        Some(reply) => Json(reply).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn sign_in_callback(
    State(state): State<AppState>,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let (status, message) = match state.mcp_oauth.finish(query).await {
        Ok(slot) => {
            // Live sessions that started without the server pick it up on their next turn.
            if matches!(slot, GrantSlot::Server(_)) {
                state.mcp.bump_version();
            }
            let host = state
                .mcp_oauth
                .signed_in_host(&slot)
                .await
                .unwrap_or_else(|| "the server".to_string());
            (
                StatusCode::OK,
                format!("You're signed in to {host}. You can go back to Roger."),
            )
        }
        Err(message) => (StatusCode::BAD_REQUEST, message),
    };
    let page = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Roger</title>\
         <style>body{{font:16px -apple-system,system-ui,sans-serif;margin:20vh auto;max-width:30rem;padding:0 1rem;text-align:center}}</style>\
         </head><body><p>{}</p></body></html>",
        escape_html(&message)
    );
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
        ],
        Html(page),
    )
        .into_response()
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::mcp::oauth::fake::Provider;
    use crate::mcp::oauth::GrantStatus;
    use crate::mcp::registry::{ServerSecrets, UpsertMcpServerReq};
    use crate::runtime::agent_registry::AgentRegistry;
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    const UI_TOKEN: &str = "ui-secret";

    struct Roger {
        base: String,
        state: AppState,
        agent: String,
        client: reqwest::Client,
    }

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        base
    }

    async fn roger() -> Roger {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Database::open_in_memory().unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let state = AppState::new(db, agents, addr.port());
        let app = crate::build_app(state.clone(), Arc::new(UI_TOKEN.to_string()));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let agent = state.session_tokens.mint("chat-1", "claude", "/tmp").token;
        Roger {
            base: format!("http://{addr}"),
            state,
            agent,
            client: reqwest::Client::new(),
        }
    }

    impl Roger {
        fn add(&self, id: &str, url: &str, key: Option<&str>) {
            let headers = key
                .map(|k| HashMap::from([("Authorization".to_string(), k.to_string())]))
                .unwrap_or_default();
            self.state
                .mcp
                .save_server(
                    request(id, url),
                    ServerSecrets {
                        headers,
                        env: HashMap::new(),
                    },
                )
                .unwrap();
        }

        fn post(&self, id: &str, token: &str, body: Value) -> reqwest::RequestBuilder {
            self.client
                .post(format!("{}/mcp/external/{id}", self.base))
                .bearer_auth(token)
                .json(&body)
        }

        async fn status(&self, id: &str, token: &str) -> u16 {
            let response = self.post(id, token, list_tools()).send().await.unwrap();
            response.status().as_u16()
        }
    }

    fn request(id: &str, url: &str) -> UpsertMcpServerReq {
        UpsertMcpServerReq {
            id: id.into(),
            transport: "http".into(),
            url: url.into(),
            enabled: true,
            ..Default::default()
        }
    }

    fn list_tools() -> Value {
        json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list" })
    }

    #[tokio::test]
    async fn adds_the_saved_key_and_passes_only_mcp_headers_each_way() {
        let seen = Arc::new(Mutex::new(Vec::<(HeaderMap, usize)>::new()));
        let upstream = {
            let seen = seen.clone();
            serve(
                Router::new()
                    .route(
                        "/mcp",
                        axum::routing::any(move |headers: HeaderMap, body: Bytes| {
                            seen.lock().unwrap().push((headers, body.len()));
                            async {
                                (
                                    [
                                        ("mcp-session-id", "session-9"),
                                        ("www-authenticate", "Bearer"),
                                        ("set-cookie", "a=b"),
                                        ("x-internal", "1"),
                                    ],
                                    Json(json!({ "ok": true })),
                                )
                            }
                        }),
                    )
                    .layer(DefaultBodyLimit::disable()),
            )
            .await
        };
        let roger = roger().await;
        roger.add(
            "api",
            &format!("{upstream}/mcp"),
            Some("Bearer sk-upstream"),
        );

        let large =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "x", "params": "a".repeat(3_000_000) });
        let response = roger
            .post("api", &roger.agent, large)
            .header("mcp-protocol-version", "2025-06-18")
            .header("cookie", "session=private")
            .header("x-private", "1")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let headers = response.headers().clone();
        assert_eq!(headers["mcp-session-id"], "session-9");
        for stripped in ["www-authenticate", "set-cookie", "x-internal"] {
            assert!(!headers.contains_key(stripped), "{stripped}");
        }
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({ "ok": true })
        );

        let (sent, length) = seen.lock().unwrap().pop().unwrap();
        assert!(length > 3_000_000);
        assert_eq!(sent["authorization"], "Bearer sk-upstream");
        assert_eq!(sent["mcp-protocol-version"], "2025-06-18");
        assert_eq!(sent["content-type"], "application/json");
        assert!(!sent.contains_key("cookie") && !sent.contains_key("x-private"));
        assert!(!format!("{sent:?}").contains(&roger.agent));
    }

    #[tokio::test]
    async fn refuses_anyone_not_allowed_on_every_request() {
        let upstream = serve(Router::new().route("/mcp", post(|| async { "{}" }))).await;
        let roger = roger().await;
        let url = format!("{upstream}/mcp");
        roger.add("api", &url, None);
        assert_eq!(roger.status("api", &roger.agent).await, 200);
        assert_eq!(roger.status("api", UI_TOKEN).await, 403);
        assert_eq!(roger.status("nope", &roger.agent).await, 404);

        let set = |agents: &[&str], repos: &[&str]| {
            let owned = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
            roger
                .state
                .mcp
                .set_access("api", owned(agents), owned(repos))
                .unwrap();
        };
        set(&["agy"], &[]);
        assert_eq!(roger.status("api", &roger.agent).await, 403);
        let other_agent = roger
            .state
            .session_tokens
            .mint_for_provider("chat-2", "worker-1", "agy", "/tmp")
            .token;
        assert_eq!(roger.status("api", &other_agent).await, 200);

        set(&[], &["/nowhere/else"]);
        assert_eq!(roger.status("api", &roger.agent).await, 403);
        set(&[], &["/tmp"]);
        assert_eq!(roger.status("api", &roger.agent).await, 200);
        let orchestrator = roger
            .state
            .db
            .create_orchestrator_chat("claude", "")
            .unwrap();
        let orchestrator = roger
            .state
            .session_tokens
            .mint(&orchestrator.id, "claude", "/tmp")
            .token;
        assert_eq!(roger.status("api", &orchestrator).await, 403);

        set(&[], &[]);
        let mut off = request("api", &url);
        off.enabled = false;
        roger.state.mcp.upsert(off).unwrap();
        assert_eq!(roger.status("api", &roger.agent).await, 403);
    }

    #[tokio::test]
    async fn streams_events_as_they_arrive() {
        let upstream = serve(Router::new().route(
            "/mcp",
            get(|| async {
                let first = futures_util::stream::once(async {
                    Ok::<_, std::io::Error>(Bytes::from_static(b"data: one\n\n"))
                });
                let body = Body::from_stream(first.chain(futures_util::stream::pending()));
                ([(header::CONTENT_TYPE, "text/event-stream")], body)
            }),
        ))
        .await;
        let roger = roger().await;
        roger.add("api", &format!("{upstream}/mcp"), None);
        let response = roger
            .client
            .get(format!("{}/mcp/external/api", roger.base))
            .bearer_auth(&roger.agent)
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let mut chunks = response.bytes_stream();
        let first = tokio::time::timeout(Duration::from_secs(5), chunks.next())
            .await
            .expect("the first event arrives while the upstream is still open")
            .unwrap()
            .unwrap();
        assert_eq!(&first[..], b"data: one\n\n");
    }

    #[tokio::test]
    async fn signs_in_refreshes_on_401_and_asks_again_in_a_way_agents_only_show() {
        let provider = Provider::spawn().await;
        let roger = roger().await;
        let mut server = request("api", &provider.url());
        server.oauth = true;
        roger
            .state
            .mcp
            .save_server(server, ServerSecrets::default())
            .unwrap();
        let slot = GrantSlot::Server("api".into());
        let mut events = roger.state.mcp_oauth.subscribe();

        let call = || roger.post("api", &roger.agent, list_tools()).send();
        let body: Value = call().await.unwrap().json().await.unwrap();
        assert_eq!(body["error"]["code"], SIGN_IN_NEEDED_CODE);
        assert!(matches!(
            events.try_recv().unwrap().status,
            GrantStatus::Failed { .. }
        ));

        let auth_url = roger
            .state
            .mcp_oauth
            .begin(slot.clone(), &provider.url())
            .await
            .unwrap();
        let state_key = provider.approve(&auth_url);
        // The browser carries no Roger token.
        let page = roger
            .client
            .get(format!(
                "{}/oauth/mcp/callback?code=good-code&state={state_key}",
                roger.base
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(page.status(), 200);
        assert_eq!(page.headers()["cache-control"], "no-store");
        assert_eq!(page.headers()["referrer-policy"], "no-referrer");
        assert!(page.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .starts_with("default-src 'none'"));
        assert!(page
            .text()
            .await
            .unwrap()
            .contains("You&#39;re signed in to 127.0.0.1. You can go back to Roger."));

        let body: Value = call().await.unwrap().json().await.unwrap();
        assert_eq!(body["result"]["token"], "Bearer access-1");

        // The upstream no longer takes the token: one refresh, then the same request again.
        {
            let secrets = roger.state.mcp.secrets();
            let stored = secrets.get("mcp/api/oauth").unwrap().unwrap();
            let stale = stored.replace("access-1", "access-0");
            secrets.set("mcp/api/oauth", &stale).unwrap();
        }
        let body: Value = call().await.unwrap().json().await.unwrap();
        assert_eq!(body["result"]["token"], "Bearer access-2");
        assert_eq!(provider.state.lock().unwrap().refreshes, 1);

        provider.state.lock().unwrap().reject_every_token = true;
        while events.try_recv().is_ok() {}
        let response = call().await.unwrap();
        assert_eq!(response.status(), 200);
        assert!(!response.headers().contains_key("www-authenticate"));
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["id"], 7);
        assert_eq!(body["error"]["code"], SIGN_IN_NEEDED_CODE);
        assert_eq!(
            body["error"]["message"],
            "api needs you to sign in again. Roger has opened a card for it."
        );
        assert!(matches!(
            events.try_recv().unwrap().status,
            GrantStatus::Failed { .. }
        ));

        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let response = roger
            .post("api", &roger.agent, notification)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 202);
        let response = roger
            .client
            .get(format!("{}/mcp/external/api", roger.base))
            .bearer_auth(&roger.agent)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 405);
    }

    #[tokio::test]
    async fn never_follows_redirects_and_reports_unreachable_servers() {
        let followed = Arc::new(Mutex::new(false));
        let upstream = {
            let followed = followed.clone();
            serve(
                Router::new()
                    .route(
                        "/mcp",
                        post(|| async {
                            (
                                StatusCode::TEMPORARY_REDIRECT,
                                [(header::LOCATION, "/elsewhere")],
                            )
                        }),
                    )
                    .route(
                        "/elsewhere",
                        post(move || {
                            *followed.lock().unwrap() = true;
                            async { "{}" }
                        }),
                    ),
            )
            .await
        };
        let roger = roger().await;
        roger.add("moved", &format!("{upstream}/mcp"), Some("Bearer k"));
        roger.add("gone", "http://127.0.0.1:1/mcp", None);
        for (id, message) in [
            (
                "moved",
                "127.0.0.1 tried to redirect the request, which Roger doesn't follow.",
            ),
            ("gone", "Roger couldn't reach 127.0.0.1."),
        ] {
            let response = roger
                .post(id, &roger.agent, list_tools())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            let body: Value = response.json().await.unwrap();
            assert_eq!(body["error"]["message"], message);
        }
        assert!(!*followed.lock().unwrap());

        let page = roger
            .client
            .get(format!("{}/oauth/mcp/callback?state=bogus", roger.base))
            .send()
            .await
            .unwrap();
        assert_eq!(page.status(), 400);
        assert_eq!(
            escape_html("<a b='1'>&\""),
            "&lt;a b=&#39;1&#39;&gt;&amp;&quot;"
        );
    }
}
