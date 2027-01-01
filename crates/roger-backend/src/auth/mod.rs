use crate::db::Database;
use devices::DeviceService;
use crate::worker::bearer::{constant_time_eq, extract_bearer};
use crate::runtime::acp_manager::{SessionTokenInfo, SessionTokenStore};
use axum::{
    extract::Request,
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Json, Router,
};
use serde_json::json;
use std::env;
use std::net::IpAddr;
use std::sync::Arc;
use tower_http::cors::{AllowOrigin, CorsLayer};

pub(crate) mod devices;

pub(crate) use crate::coordination::access::compute_artifact_preview_token;
pub use crate::coordination::access::{AuthContext, PreviewSigner};

#[derive(Clone, Debug)]
pub(crate) struct MemberDevice {
    pub(crate) machine: String,
}

fn check_auth_token(
    expected: &str,
    auth_header: Option<&str>,
    query: Option<&str>,
) -> bool {
    if expected.is_empty() {
        return true;
    }
    let expected_bytes = expected.as_bytes();
    if let Some(bearer) = extract_bearer(auth_header) {
        if constant_time_eq(bearer.as_bytes(), expected_bytes) {
            return true;
        }
    }
    query_token(expected, query).is_some()
}

pub(crate) fn query_token<'a>(expected: &str, query: Option<&'a str>) -> Option<&'a str> {
    if expected.is_empty() {
        return None;
    }
    query?
        .split('&')
        .filter_map(|pair| pair.strip_prefix("token="))
        .find(|val| constant_time_eq(val.as_bytes(), expected.as_bytes()))
}

fn extract_orchestrator_artifact_preview_id(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/api/orchestrator/artifacts/")?;
    let id = rest.strip_suffix("/preview")?;
    is_single_path_segment(id).then_some(id)
}

fn check_artifact_preview_token(
    expected: &str,
    artifact_id: &str,
    query: Option<&str>,
) -> bool {
    if expected.is_empty() {
        return true;
    }
    let Some(q) = query else {
        return false;
    };
    let expected_sig = compute_artifact_preview_token(expected, artifact_id);
    for pair in q.split('&') {
        if let Some(val) = pair.strip_prefix("pt=") {
            if constant_time_eq(val.as_bytes(), expected_sig.as_bytes()) {
                return true;
            }
        }
    }
    false
}

fn is_single_path_segment(s: &str) -> bool {
    !s.is_empty() && !s.contains('/')
}

fn is_agent_session_allowed_route(_info: &SessionTokenInfo, method: &Method, path: &str) -> bool {
    // Agent scope (launcher chat, threads).
    if *method == Method::GET && path == "/api/health" {
        return true;
    }
    if path.starts_with("/mcp/") && matches!(*method, Method::GET | Method::POST | Method::DELETE) {
        return true;
    }
    if path == "/api/integrations/linear"
        || path.starts_with("/api/integrations/linear/")
        || path == "/api/integrations/slack"
        || path.starts_with("/api/integrations/slack/")
        || path == "/api/integrations/browser"
        || (path.starts_with("/api/integrations/browser/")
            && path != "/api/integrations/browser/install")
    {
        return true;
    }
    if *method == Method::GET && path == "/api/orchestrator" {
        return true;
    }
    if *method == Method::GET {
        if path.starts_with("/api/attachments/") {
            return true;
        }
        if matches!(
            path,
            "/api/agents"
                | "/api/integrations/models"
                | "/api/skills"
                | "/api/projects"
                | "/api/streams"
        ) {
            return true;
        }
        if let Some(rest) = path.strip_prefix("/api/projects/") {
            return is_single_path_segment(rest);
        }
        if let Some(rest) = path.strip_prefix("/api/chats/") {
            if let Some(id) = rest.strip_suffix("/messages") {
                return is_single_path_segment(id);
            }
        }
        return false;
    }

    false
}

#[derive(Clone)]
struct AuthMiddlewareState {
    expected_token: Arc<String>,
    session_tokens: SessionTokenStore,
    db: Database,
    devices: DeviceService,
}

fn device_request(auth_state: &AuthMiddlewareState, req: &Request) -> Result<String, Response> {
    let token = devices::cookie_token(req.headers()).ok_or_else(unauthorized)?;
    let record = devices::authenticate_cookie(&auth_state.db, &token).ok_or_else(unauthorized)?;
    let method = req.method();
    let path = req.uri().path();
    if !devices::device_route_allowed(method, path) {
        return Err(devices::forbidden(method, path));
    }
    if devices::device_needs_origin(method, path) {
        let origin = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        if !auth_state.devices.origin_allowed(origin, req.headers()) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Forbidden: request origin is not allowed" })),
            )
                .into_response());
        }
    }
    if auth_state.devices.should_touch(&record.id) {
        let _ = auth_state
            .db
            .touch_device(&record.id, chrono::Utc::now().timestamp());
    }
    Ok(record.id)
}

fn member_request(auth_state: &AuthMiddlewareState, bearer: &str, path: &str) -> Option<Result<MemberDevice, Response>> {
    if !bearer.starts_with(roger_protocol::DEVICE_TOKEN_PREFIX) {
        return None;
    }
    let record = devices::authenticate_cookie(&auth_state.db, bearer)?;
    let machine = match (record.scope.as_str(), record.machine_id) {
        ("member", Some(machine)) => machine,
        _ => return None,
    };
    if devices::member_route_denied(path) {
        return Some(Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Forbidden: a paired Mac can't change the hub connection." })),
        )
            .into_response()));
    }
    if auth_state.devices.should_touch(&record.id) {
        let _ = auth_state
            .db
            .touch_device(&record.id, chrono::Utc::now().timestamp());
    }
    Some(Ok(MemberDevice { machine }))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "Unauthorized" })),
    )
        .into_response()
}

async fn auth_middleware(
    axum::extract::State(auth_state): axum::extract::State<AuthMiddlewareState>,
    mut req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }

    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let auth_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let is_protected_path = path.starts_with("/api/") || path.starts_with("/mcp/");

    // why: ALWAYS check scoped agent session tokens FIRST — even when ROGER_AUTH_TOKEN is empty —
    // so CLI/MCP invocations from ACP agents are strictly identified as AgentSession and least-privileged.
    if let Some(bearer) = extract_bearer(auth_header.as_deref()) {
        if let Some(info) = auth_state.session_tokens.lookup(bearer) {
            if !is_protected_path || is_agent_session_allowed_route(&info, &method, &path) {
                req.extensions_mut().insert(AuthContext::AgentSession(info));
                return next.run(req).await;
            }
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!("Forbidden: agent session tokens cannot access {method} {path}")
                })),
            )
                .into_response();
        }
        if path.starts_with("/mcp/") && auth_state.expected_token.is_empty() {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Invalid session token" })),
            )
                .into_response();
        }
    }

    if path == "/api/health" || !is_protected_path {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }

    if auth_state.expected_token.is_empty() {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }

    let query = req.uri().query();
    if check_auth_token(&auth_state.expected_token, auth_header.as_deref(), query) {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }
    if method == Method::GET {
        if let Some(artifact_id) = extract_orchestrator_artifact_preview_id(&path) {
            if check_artifact_preview_token(&auth_state.expected_token, artifact_id, query) {
                req.extensions_mut().insert(AuthContext::UiClient);
                return next.run(req).await;
            }
        }
    }
    if let Some(member) = extract_bearer(auth_header.as_deref())
        .and_then(|bearer| member_request(&auth_state, bearer, &path))
    {
        return match member {
            Ok(member) => {
                req.extensions_mut().insert(AuthContext::UiClient);
                req.extensions_mut().insert(member);
                next.run(req).await
            }
            Err(resp) => resp,
        };
    }
    if devices::cookie_token(req.headers()).is_some() {
        return match device_request(&auth_state, &req) {
            Ok(id) => {
                req.extensions_mut().insert(AuthContext::Device(id));
                next.run(req).await
            }
            Err(resp) => resp,
        };
    }
    unauthorized()
}

pub(crate) fn validate_bind_auth(bind_ip: IpAddr, auth_token: &str) -> Result<(), String> {
    if !bind_ip.is_loopback() && auth_token.trim().is_empty() {
        return Err(format!(
            "Refusing to bind to non-loopback address {bind_ip} without ROGER_AUTH_TOKEN set. \
             Set ROGER_AUTH_TOKEN to a strong bearer secret before exposing the backend on a network interface."
        ));
    }
    Ok(())
}

fn is_cors_origin_allowed(
    origin: &str,
    port: u16,
    allow_remote: bool,
    extra_origins: &[String],
) -> bool {
    if allow_remote {
        return true;
    }
    let o = origin.trim();
    if o.is_empty() {
        return false;
    }
    let port_127 = format!("http://127.0.0.1:{port}");
    let port_localhost = format!("http://localhost:{port}");
    if o == "null"
        || o == "http://127.0.0.1:4000"
        || o == "http://localhost:4000"
        || o == port_127
        || o == port_localhost
        || o.starts_with("file://")
        || o.starts_with("app://")
    {
        return true;
    }
    extra_origins
        .iter()
        .any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(o))
}

fn build_cors_layer(port: u16) -> CorsLayer {
    let allow_remote = env::var("ROGER_ALLOW_REMOTE_ORIGINS")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    let extra_origins: Vec<String> = env::var("ROGER_CORS_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let wildcard = allow_remote || extra_origins.iter().any(|o| o == "*");

    let allow_origin = if wildcard {
        AllowOrigin::any()
    } else {
        AllowOrigin::predicate(move |origin: &HeaderValue, _| {
            origin
                .to_str()
                .map(|o| is_cors_origin_allowed(o, port, false, &extra_origins))
                .unwrap_or(false)
        })
    };

    CorsLayer::new()
        .allow_origin(allow_origin)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::ACCEPT,
            HeaderName::from_static("x-require-approval"),
        ])
}

pub(crate) fn wrap_router(
    router: Router,
    auth_token: Arc<String>,
    session_tokens: SessionTokenStore,
    port: u16,
    db: Database,
    devices: DeviceService,
) -> Router {
    let signer = PreviewSigner(auth_token.clone());
    let auth_state = AuthMiddlewareState {
        expected_token: auth_token,
        session_tokens,
        db,
        devices,
    };
    router
        .layer(axum::Extension(signer))
        .layer(middleware::from_fn_with_state(auth_state, auth_middleware))
        .layer(build_cors_layer(port))
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[test]
    fn test_check_auth_token() {
        assert!(check_auth_token("", None, None));
        assert!(!check_auth_token("secret123", None, None));
        assert!(!check_auth_token("secret123", Some("Bearer wrong"), None));
        assert!(check_auth_token("secret123", Some("Bearer secret123"), None));
        assert!(check_auth_token("secret123", Some("bearer secret123"), None));
        assert!(check_auth_token(
            "secret123",
            None,
            Some("foo=1&token=secret123&bar=2")
        ));
        assert!(!check_auth_token("secret123", None, Some("token=wrong")));
    }

    fn sample_token(chat_id: &str, agent_id: &str) -> SessionTokenInfo {
        SessionTokenInfo {
            token: "clks_test".into(),
            chat_id: chat_id.into(),
            provider_id: agent_id.into(),
            workspace_dir: "/tmp".into(),
        }
    }

    #[test]
    fn test_agent_session_allowed_routes() {
        let agent = sample_token("chat-123", "claude");

        // Allowed agent-scope GET routes
        for path in [
            "/api/health",
            "/api/integrations/linear/issues",
            "/api/integrations/models",
            "/api/attachments/shot-1.png",
            "/api/agents",
            "/api/skills",
            "/api/projects",
            "/api/projects/proj-1",
            "/api/chats/c1/messages",
            "/api/streams",
            "/api/orchestrator",
        ] {
            assert!(
                is_agent_session_allowed_route(&agent, &Method::GET, path),
                "expected agent GET {path} allowed"
            );
        }

        // Allowed agent-scope POST routes
        for path in [
            "/api/integrations/slack/messages",
            "/api/integrations/browser/capture",
        ] {
            assert!(
                is_agent_session_allowed_route(&agent, &Method::POST, path),
                "expected agent POST {path} allowed"
            );
        }

        assert!(
            !is_agent_session_allowed_route(&agent, &Method::POST, "/api/orchestrator/reset"),
            "expected agent POST /api/orchestrator/reset DENIED"
        );

        // Denied agent-scope routes
        for (method, path) in [
            (Method::GET, "/api/settings"),
            (Method::PATCH, "/api/settings"),
            (Method::GET, "/api/ws"),
            (Method::GET, "/api/view"),
            (Method::GET, "/api/permissions"),
            (Method::POST, "/api/permissions/p1/respond"),
            (Method::GET, "/api/approvals"),
            (Method::POST, "/api/approvals/123/respond"),
            (Method::POST, "/api/integrations/browser/install"),
            (Method::POST, "/api/dev/error-reports"),
            (Method::POST, "/api/agents"),
            (Method::PATCH, "/api/agents/agy"),
            (Method::DELETE, "/api/agents/agy"),
            (Method::POST, "/api/projects"),
            (Method::PATCH, "/api/projects/p1"),
            (Method::DELETE, "/api/projects/p1"),
            (Method::POST, "/api/chats/c1/messages"),
            (Method::POST, "/api/chats/c1/messages/stream"),
            (Method::POST, "/api/chats/c1/stop"),
            (Method::POST, "/api/attachments"),
            (Method::POST, "/api/attachments/raw"),
            (Method::DELETE, "/api/attachments/shot-1.png"),
            (Method::GET, "/api/orchestrator/slack-threads"),
            (Method::POST, "/api/orchestrator/slack-threads"),
            (Method::DELETE, "/api/orchestrator/slack-threads/sthr_1"),
            (Method::GET, "/api/orchestrator/slack-threads/sthr_1/messages"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/messages"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/refresh"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/read"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/added"),
            (Method::GET, "/api/orchestrator/tasks/otask_1/run-targets"),
            (Method::GET, "/api/orchestrator/tasks/otask_1/run-test"),
            (Method::POST, "/api/orchestrator/tasks/otask_1/run-test"),
            (Method::DELETE, "/api/orchestrator/tasks/otask_1/run-test"),
            (Method::DELETE, "/api/orchestrator/tasks/otask_1/run-test/trun_1"),
        ] {
            assert!(
                !is_agent_session_allowed_route(&agent, &method, path),
                "expected agent {method} {path} DENIED"
            );
        }
    }

    #[test]
    fn test_validate_bind_auth() {
        assert!(validate_bind_auth(IpAddr::from([127, 0, 0, 1]), "").is_ok());
        assert!(validate_bind_auth("::1".parse().unwrap(), "").is_ok());
        assert!(validate_bind_auth(IpAddr::from([0, 0, 0, 0]), "").is_err());
        assert!(validate_bind_auth(IpAddr::from([100, 64, 0, 10]), "   ").is_err());
        assert!(validate_bind_auth(IpAddr::from([0, 0, 0, 0]), "secret-token").is_ok());
        assert!(validate_bind_auth(IpAddr::from([100, 64, 0, 10]), "secret-token").is_ok());
    }

    #[test]
    fn test_cors_origin_matching() {
        assert!(is_cors_origin_allowed("http://localhost:4000", 47821, false, &[]));
        assert!(is_cors_origin_allowed("http://127.0.0.1:4000", 47821, false, &[]));
        assert!(is_cors_origin_allowed("http://127.0.0.1:47821", 47821, false, &[]));
        assert!(is_cors_origin_allowed("file://", 47821, false, &[]));
        assert!(is_cors_origin_allowed("app://roger", 47821, false, &[]));
        assert!(is_cors_origin_allowed("null", 47821, false, &[]));
        assert!(!is_cors_origin_allowed("http://localhost:5173", 47821, false, &[]));
        assert!(!is_cors_origin_allowed("https://evil.example", 47821, false, &[]));
        assert!(is_cors_origin_allowed(
            "https://my-vm.tailnet.ts.net",
            47821,
            true,
            &[]
        ));
        assert!(is_cors_origin_allowed(
            "http://100.64.0.12:4000",
            47821,
            false,
            &["http://100.64.0.12:4000".to_string()]
        ));
        assert!(is_cors_origin_allowed(
            "https://anything.example",
            47821,
            false,
            &["*".to_string()]
        ));
    }

    #[test]
    fn test_artifact_preview_token_scoping_and_vector() {
        let sig = compute_artifact_preview_token("test-secret", "oart_abc-123");
        assert_eq!(
            sig,
            "5d7310c79b21ab73e9149b41c6812d57ce958eac2e7b32cd61cf27bc29a9b748"
        );
        assert!(check_artifact_preview_token(
            "test-secret",
            "oart_abc-123",
            Some(&format!("pt={sig}"))
        ));
        assert!(!check_artifact_preview_token(
            "test-secret",
            "oart_other",
            Some(&format!("pt={sig}"))
        ));
        assert!(!check_artifact_preview_token(
            "test-secret",
            "oart_abc-123",
            Some("pt=0000")
        ));
        assert!(!check_artifact_preview_token(
            "test-secret",
            "oart_abc-123",
            None
        ));
        assert_eq!(
            extract_orchestrator_artifact_preview_id("/api/orchestrator/artifacts/oart_abc-123/preview"),
            Some("oart_abc-123")
        );
        assert_eq!(
            extract_orchestrator_artifact_preview_id("/api/orchestrator/artifacts/a/b/preview"),
            None
        );
        assert_eq!(
            extract_orchestrator_artifact_preview_id("/api/orchestrator"),
            None
        );
    }

    #[test]
    fn test_member_route_policy_allows_worker_management_and_denies_hub_setup() {
        for allowed in [
            "/api/hub",
            "/api/hub/workers",
            "/api/workers",
            "/api/workers/pair",
            "/api/workers/adopt",
            "/api/workers/evaluate-routing",
            "/api/workers/sync-all",
            "/api/workers/node_1",
            "/api/workers/node_1/drain",
            "/api/workers/node_1/test",
            "/api/workers/node_1/update",
            "/api/workers/node_1/update-when-idle",
            "/api/workers/node_1/force-update",
            "/api/workers/node_1/sync-config",
            "/api/workers/node_1/projects-root",
            "/api/workers/node_1/repos/repo_1/path",
            "/api/workers/pair-cards",
            "/api/workers/pair-cards/pc_1/probe",
            "/api/workers/pair-cards/pc_1/pair",
            "/api/workers/pair-cards/pc_1/dismiss",
            "/api/workers/github-tokens",
            "/api/workers/github-tokens/octocat",
        ] {
            assert!(
                !devices::member_route_denied(allowed),
                "expected member route {allowed} allowed"
            );
        }

        for denied in [
            "/api/sync/hub",
            "/api/sync/hub/join",
            "/api/hub/transfer",
            "/api/hub/transfer/check",
            "/api/hub/setup",
        ] {
            assert!(
                devices::member_route_denied(denied),
                "expected member route {denied} denied"
            );
        }
    }
}
