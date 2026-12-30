use crate::app::ServerState;
use super::devices::{join_hub, pair_device};
use axum::{
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use std::path::{Path, PathBuf};
use tower::ServiceExt;
use tower_http::services::ServeDir;

pub(crate) const WEB_DIR_ENV: &str = "ROGER_WEB_DIR";

const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src 'self' blob: data:; worker-src 'self'; base-uri 'none'; frame-ancestors 'none'";

pub(crate) fn web_dir_candidates(env_dir: Option<&str>, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = env_dir.map(str::trim).filter(|d| !d.is_empty()) {
        out.push(PathBuf::from(dir));
    }
    if let Some(exe) = exe_dir {
        out.push(exe.join("web"));
        out.push(exe.join("..").join("web"));
        out.push(exe.join("..").join("Resources").join("web"));
    }
    out
}

pub(crate) fn web_dir_search_paths() -> Vec<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    web_dir_candidates(std::env::var(WEB_DIR_ENV).ok().as_deref(), exe_dir.as_deref())
}

pub(crate) fn resolve_web_dir() -> Option<PathBuf> {
    web_dir_search_paths()
        .into_iter()
        .find(|d| d.is_dir())
}

pub(crate) fn installed_client_dir(state: &ServerState) -> PathBuf {
    state.data_dir.join("phone-app")
}

/// why: a client shipped with this Roger matches its version, so it wins over one another Mac sent.
pub(crate) fn own_client_dir(state: &ServerState) -> Option<PathBuf> {
    match &state.web_dir {
        Some(dir) => dir.is_dir().then(|| dir.clone()),
        None => resolve_web_dir(),
    }
}

pub(crate) fn client_dir(state: &ServerState) -> Option<PathBuf> {
    own_client_dir(state).or_else(|| Some(installed_client_dir(state)).filter(|dir| dir.is_dir()))
}

fn extension_content_type(path: &str) -> Option<&'static str> {
    match path.rsplit('.').next()? {
        "wasm" => Some("application/wasm"),
        "webmanifest" => Some("application/manifest+json"),
        _ => None,
    }
}

fn has_extension(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| name.contains('.'))
}

fn not_built() -> Response {
    (StatusCode::NOT_FOUND, "Roger web client not built").into_response()
}

async fn serve_web(State(state): State<ServerState>, req: Request) -> Response {
    let Some(dir) = client_dir(&state) else {
        return not_built();
    };
    let rest = req
        .uri()
        .path()
        .strip_prefix("/m")
        .unwrap_or("")
        .to_string();
    let headers = req.headers().clone();
    drop(req);
    let serve = |path: String| {
        let dir = dir.clone();
        let headers = headers.clone();
        async move {
            let uri: axum::http::Uri = path.parse().expect("static path is a valid URI");
            let mut builder = Request::builder().uri(uri).method("GET");
            for name in [
                header::IF_NONE_MATCH,
                header::IF_MODIFIED_SINCE,
                header::RANGE,
                header::ACCEPT_ENCODING,
            ] {
                if let Some(value) = headers.get(&name) {
                    builder = builder.header(name, value);
                }
            }
            let sub = builder.body(axum::body::Body::empty()).expect("valid request");
            ServeDir::new(dir)
                .precompressed_br()
                .precompressed_gzip()
                .append_index_html_on_directories(true)
                .oneshot(sub)
                .await
                .into_response()
        }
    };
    let mut served_path = if rest.is_empty() || rest == "/" {
        "/index.html".to_string()
    } else {
        rest.clone()
    };
    let mut resp = serve(served_path.clone()).await;
    if resp.status() == StatusCode::NOT_FOUND && !has_extension(&rest) {
        served_path = "/index.html".to_string();
        resp = serve(served_path.clone()).await;
    }
    if let Some(ct) = extension_content_type(&served_path) {
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    }
    if served_path.ends_with("/index.html") || served_path.ends_with("/sw.js") {
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    resp
}

async fn web_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    resp
}

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/m", get(|| async { Redirect::permanent("/m/") }))
        .route("/m/pair", post(pair_device))
        .route("/m/join", post(join_hub))
        .route("/m/", get(serve_web))
        .route("/m/{*rest}", get(serve_web))
        .layer(middleware::from_fn(web_headers))
}
