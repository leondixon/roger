use crate::app::{AppState, ServerState};
use crate::http::err_resp;
use crate::worker::github_tokens;
use crate::workspace::gh::{gh_binary, looks_signed_out, stderr_or_stdout};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::Utc;
use roger_protocol::{
    GithubDiscoveryState, GithubRepoEntry, GithubReposResponse, MachineRole,
    UpsertWorkerGithubTokenReq, WorkerGithubTokenStatus, WorkerGithubTokenView,
    WorkerGithubTokensResponse,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;

const GITHUB_REPOS_CACHE_TTL: Duration = Duration::from_secs(300);
const GITHUB_REPOS_API_PATH: &str =
    "/user/repos?affiliation=owner,collaborator,organization_member&sort=pushed&direction=desc&per_page=100";
const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";

struct CachedGithubRepos {
    gh_bin: String,
    fetched_at: Instant,
    account: Option<String>,
    repos: Vec<GithubRepoEntry>,
}

static GITHUB_REPOS_CACHE: OnceLock<Mutex<Option<CachedGithubRepos>>> = OnceLock::new();

fn repos_cache() -> &'static Mutex<Option<CachedGithubRepos>> {
    GITHUB_REPOS_CACHE.get_or_init(|| Mutex::new(None))
}

pub(super) fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/github/repos", get(list_github_repos))
        .route(
            "/api/workers/github-tokens",
            get(list_worker_github_tokens).post(upsert_worker_github_token),
        )
        .route(
            "/api/workers/github-tokens/{owner}",
            delete(delete_worker_github_token),
        )
}

#[derive(Debug, Deserialize, Default)]
struct GithubReposQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    refresh: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhApiRepo {
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    default_branch: Option<String>,
    #[serde(default)]
    pushed_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhApiUser {
    #[serde(default)]
    login: Option<String>,
}

fn github_api_base() -> String {
    std::env::var("ROGER_GITHUB_API_BASE")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_API_BASE.to_string())
}

fn parse_refresh_flag(raw: Option<&str>) -> bool {
    raw.map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

async fn fetch_github_repos_uncached(gh_bin: &str) -> GithubReposResponse {
    let version = match Command::new(gh_bin).arg("--version").output().await {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return GithubReposResponse {
                state: GithubDiscoveryState::NotInstalled,
                account: None,
                error: Some("GitHub CLI (gh) is not installed.".to_string()),
                repos: Vec::new(),
            };
        }
        Err(e) => {
            return GithubReposResponse {
                state: GithubDiscoveryState::Failed,
                account: None,
                error: Some(format!("Failed to execute gh: {e}")),
                repos: Vec::new(),
            };
        }
    };
    if !version.status.success() {
        let msg = stderr_or_stdout(&version);
        return GithubReposResponse {
            state: GithubDiscoveryState::Failed,
            account: None,
            error: Some(if msg.is_empty() {
                "GitHub CLI check failed.".to_string()
            } else {
                msg
            }),
            repos: Vec::new(),
        };
    }

    let auth_status = match Command::new(gh_bin).args(["auth", "status"]).output().await {
        Ok(out) => out,
        Err(e) => {
            return GithubReposResponse {
                state: GithubDiscoveryState::Failed,
                account: None,
                error: Some(format!("Failed to check gh auth status: {e}")),
                repos: Vec::new(),
            };
        }
    };
    if !auth_status.status.success() {
        let msg = stderr_or_stdout(&auth_status);
        return GithubReposResponse {
            state: GithubDiscoveryState::SignedOut,
            account: None,
            error: Some(if msg.is_empty() {
                "Sign in with `gh auth login` to browse GitHub repositories.".to_string()
            } else {
                msg
            }),
            repos: Vec::new(),
        };
    }

    let account = match Command::new(gh_bin)
        .args(["api", "user", "--jq", ".login"])
        .output()
        .await
    {
        Ok(out) if out.status.success() => {
            let login = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (!login.is_empty()).then_some(login)
        }
        Ok(out) => {
            let msg = stderr_or_stdout(&out);
            let state = if looks_signed_out(&msg) {
                GithubDiscoveryState::SignedOut
            } else {
                GithubDiscoveryState::Failed
            };
            return GithubReposResponse {
                state,
                account: None,
                error: Some(if msg.is_empty() {
                    "Failed to resolve GitHub account.".to_string()
                } else {
                    msg
                }),
                repos: Vec::new(),
            };
        }
        Err(e) => {
            return GithubReposResponse {
                state: GithubDiscoveryState::Failed,
                account: None,
                error: Some(format!("Failed to query GitHub user: {e}")),
                repos: Vec::new(),
            };
        }
    };

    let repos_out = match Command::new(gh_bin)
        .args(["api", GITHUB_REPOS_API_PATH])
        .output()
        .await
    {
        Ok(out) => out,
        Err(e) => {
            return GithubReposResponse {
                state: GithubDiscoveryState::Failed,
                account,
                error: Some(format!("Failed to query GitHub repositories: {e}")),
                repos: Vec::new(),
            };
        }
    };
    if !repos_out.status.success() {
        let msg = stderr_or_stdout(&repos_out);
        let state = if looks_signed_out(&msg) {
            GithubDiscoveryState::SignedOut
        } else {
            GithubDiscoveryState::Failed
        };
        return GithubReposResponse {
            state,
            account,
            error: Some(if msg.is_empty() {
                "Failed to fetch GitHub repositories.".to_string()
            } else {
                msg
            }),
            repos: Vec::new(),
        };
    }

    let parsed: Vec<GhApiRepo> = match serde_json::from_slice(&repos_out.stdout) {
        Ok(list) => list,
        Err(e) => {
            return GithubReposResponse {
                state: GithubDiscoveryState::Failed,
                account,
                error: Some(format!("Failed to parse GitHub repositories response: {e}")),
                repos: Vec::new(),
            };
        }
    };

    let mut repos: Vec<GithubRepoEntry> = parsed
        .into_iter()
        .filter(|r| !r.full_name.trim().is_empty())
        .map(|r| GithubRepoEntry {
            name_with_owner: r.full_name.trim().to_string(),
            private: r.private,
            default_branch: r
                .default_branch
                .map(|b| b.trim().to_string())
                .filter(|b| !b.is_empty()),
            pushed_at: r
                .pushed_at
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty()),
            project_id: None,
        })
        .collect();

    repos.sort_by(|a, b| {
        b.pushed_at
            .as_deref()
            .unwrap_or("")
            .cmp(a.pushed_at.as_deref().unwrap_or(""))
            .then_with(|| {
                a.name_with_owner
                    .to_ascii_lowercase()
                    .cmp(&b.name_with_owner.to_ascii_lowercase())
            })
    });

    GithubReposResponse {
        state: GithubDiscoveryState::Ready,
        account,
        error: None,
        repos,
    }
}

async fn list_github_repos(
    State(state): State<AppState>,
    Query(query): Query<GithubReposQuery>,
) -> Response {
    let gh_bin = gh_binary();
    let refresh = parse_refresh_flag(query.refresh.as_deref());

    let mut response = {
        let mut guard = repos_cache().lock().await;
        if !refresh {
            if let Some(cached) = guard.as_ref() {
                if cached.gh_bin == gh_bin
                    && cached.fetched_at.elapsed() < GITHUB_REPOS_CACHE_TTL
                {
                    GithubReposResponse {
                        state: GithubDiscoveryState::Ready,
                        account: cached.account.clone(),
                        error: None,
                        repos: cached.repos.clone(),
                    }
                } else {
                    drop(guard);
                    let fresh = fetch_github_repos_uncached(&gh_bin).await;
                    if fresh.state == GithubDiscoveryState::Ready {
                        let mut write_guard = repos_cache().lock().await;
                        *write_guard = Some(CachedGithubRepos {
                            gh_bin,
                            fetched_at: Instant::now(),
                            account: fresh.account.clone(),
                            repos: fresh.repos.clone(),
                        });
                    }
                    fresh
                }
            } else {
                drop(guard);
                let fresh = fetch_github_repos_uncached(&gh_bin).await;
                if fresh.state == GithubDiscoveryState::Ready {
                    let mut write_guard = repos_cache().lock().await;
                    *write_guard = Some(CachedGithubRepos {
                        gh_bin,
                        fetched_at: Instant::now(),
                        account: fresh.account.clone(),
                        repos: fresh.repos.clone(),
                    });
                }
                fresh
            }
        } else {
            *guard = None;
            drop(guard);
            let fresh = fetch_github_repos_uncached(&gh_bin).await;
            if fresh.state == GithubDiscoveryState::Ready {
                let mut write_guard = repos_cache().lock().await;
                *write_guard = Some(CachedGithubRepos {
                    gh_bin,
                    fetched_at: Instant::now(),
                    account: fresh.account.clone(),
                    repos: fresh.repos.clone(),
                });
            }
            fresh
        }
    };

    if let Some(q) = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let needle = q.to_ascii_lowercase();
        response
            .repos
            .retain(|entry| entry.name_with_owner.to_ascii_lowercase().contains(&needle));
    }

    for entry in &mut response.repos {
        entry.project_id = state
            .db
            .find_single_repo_project_by_github(&entry.name_with_owner)
            .ok()
            .flatten()
            .map(|p| p.id);
    }

    Json(response).into_response()
}

fn spawn_worker_config_sync(state: AppState) {
    tokio::spawn(async move {
        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        for node in nodes {
            if !node.enabled || node.moved_to_hub.is_some() || !node.auto_sync_configs {
                continue;
            }
            if !github_tokens::is_safe_worker_credential_url(&node.tailscale_url) {
                continue;
            }
            let _ = state
                .workers
                .sync_config_to_node(&state, &node.id, true)
                .await;
        }
    });
}

fn workspace_repos_for_owner(state: &AppState, owner: &str) -> Vec<String> {
    let target_owner = github_tokens::normalize_owner(owner);
    let mut unique: BTreeMap<String, String> = BTreeMap::new();
    let projects = state.db.list_projects().unwrap_or_default();
    for project in projects {
        for repo in project.repos {
            let Some(gh_repo) = repo.github_repo.as_deref().map(str::trim) else {
                continue;
            };
            let Some((repo_owner, repo_name)) = gh_repo.split_once('/') else {
                continue;
            };
            if repo_name.trim().is_empty() {
                continue;
            }
            if github_tokens::normalize_owner(repo_owner) == target_owner {
                unique
                    .entry(gh_repo.to_ascii_lowercase())
                    .or_insert_with(|| gh_repo.to_string());
            }
        }
    }
    unique.into_values().collect()
}

async fn gate_worker_github_tokens(
    state: &ServerState,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> Option<Response> {
    match state.machine_role() {
        MachineRole::Hub => None,
        MachineRole::Member => Some(crate::sync::forward_to_hub(state, method, path, body).await),
        MachineRole::Worker | MachineRole::NotSetUp | MachineRole::Unknown => {
            let msg = crate::http::workers::ownership_error_for(state)
                .unwrap_or_else(|| "Set this machine up as a hub first.".to_string());
            Some(err_resp(StatusCode::CONFLICT, msg))
        }
    }
}

async fn list_worker_github_tokens(State(state): State<ServerState>) -> Response {
    if let Some(resp) = gate_worker_github_tokens(
        &state,
        reqwest::Method::GET,
        "/api/workers/github-tokens",
        None,
    )
    .await
    {
        return resp;
    }
    match github_tokens::list_token_views(&state.db) {
        Ok(tokens) => Json(WorkerGithubTokensResponse { tokens }).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn upsert_worker_github_token(
    State(state): State<ServerState>,
    Json(req): Json<UpsertWorkerGithubTokenReq>,
) -> Response {
    let body = serde_json::to_value(&req).ok();
    if let Some(resp) = gate_worker_github_tokens(
        &state,
        reqwest::Method::POST,
        "/api/workers/github-tokens",
        body,
    )
    .await
    {
        return resp;
    }
    let token = req.token.trim();
    if token.is_empty() {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "GitHub token is required".to_string(),
        );
    }

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return err_resp(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to construct HTTP client: {e}"),
            );
        }
    };

    let api_base = github_api_base();
    let user_url = format!("{api_base}/user");
    let user_resp = match client
        .get(&user_url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "roger-backend")
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(_) => {
            return err_resp(
                StatusCode::BAD_GATEWAY,
                "Failed to reach GitHub API to validate token".to_string(),
            );
        }
    };

    let raw_expires = user_resp
        .headers()
        .get("github-authentication-token-expiration")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if !user_resp.status().is_success() {
        let status = user_resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "GitHub token is invalid or lacks permission".to_string(),
            );
        }
        return err_resp(
            StatusCode::BAD_GATEWAY,
            format!("GitHub API validation returned HTTP {}", status.as_u16()),
        );
    }

    let gh_user: GhApiUser = match user_resp.json().await {
        Ok(parsed) => parsed,
        Err(_) => {
            return err_resp(
                StatusCode::BAD_GATEWAY,
                "GitHub API returned an unreadable user payload".to_string(),
            );
        }
    };

    let owner = req
        .owner
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            gh_user
                .login
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let Some(owner) = owner else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Could not determine GitHub owner for token".to_string(),
        );
    };

    let expires_at = raw_expires.map(|raw| {
        github_tokens::parse_github_expiry(&raw)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or(raw)
    });

    let status = if github_tokens::is_expiry_in_past(expires_at.as_deref()) {
        WorkerGithubTokenStatus::Expired
    } else {
        WorkerGithubTokenStatus::Valid
    };

    let mut inaccessible_repos = Vec::new();
    for gh_repo in workspace_repos_for_owner(&state, &owner) {
        let repo_url = format!("{api_base}/repos/{gh_repo}");
        let accessible = match client
            .get(&repo_url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "roger-backend")
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        };
        if !accessible {
            inaccessible_repos.push(gh_repo);
        }
    }

    let view = WorkerGithubTokenView {
        owner,
        expires_at,
        updated_at: Utc::now().to_rfc3339(),
        inaccessible_repos,
        status,
    };

    let tokens = match github_tokens::save_token(&state.db, state.mcp.secrets(), view, token) {
        Ok(tokens) => tokens,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    spawn_worker_config_sync(state.app.clone());

    Json(WorkerGithubTokensResponse { tokens }).into_response()
}

async fn delete_worker_github_token(
    State(state): State<ServerState>,
    Path(owner): Path<String>,
) -> Response {
    if let Some(resp) = gate_worker_github_tokens(
        &state,
        reqwest::Method::DELETE,
        &format!("/api/workers/github-tokens/{owner}"),
        None,
    )
    .await
    {
        return resp;
    }
    let trimmed = owner.trim();
    if trimmed.is_empty() {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "GitHub owner is required".to_string(),
        );
    }
    let tokens = match github_tokens::remove_token(&state.db, state.mcp.secrets(), trimmed) {
        Ok(tokens) => tokens,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    spawn_worker_config_sync(state.app.clone());

    Json(WorkerGithubTokensResponse { tokens }).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::models::CreateProjectReq;
    use crate::runtime::agent_registry::AgentRegistry;
    use axum::body::Body;
    use axum::http::{HeaderMap, HeaderValue, Request};
    use std::fs;
    use std::path::PathBuf;
    use tower::ServiceExt;

    use crate::test_app::ENV_LOCK;


    fn make_test_state() -> (AppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-http-gh-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        (state, dir)
    }

    #[cfg(unix)]
    fn write_executable_script(dir: &std::path::Path, name: &str, contents: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, contents).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn github_repos_handles_not_installed_and_signed_out() {
        let _guard = ENV_LOCK.lock().await;
        let (state, dir) = make_test_state();
        let app = crate::http::build_router(state);

        let missing = dir.join("definitely-missing-gh");
        std::env::set_var("ROGER_GH_BIN", &missing);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/repos?refresh=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: GithubReposResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.state, GithubDiscoveryState::NotInstalled);
        assert!(parsed.repos.is_empty());

        let signed_out_script = write_executable_script(
            &dir,
            "fake-gh-signed-out.sh",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"gh version 2.60.0\"\n  exit 0\nfi\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then\n  echo \"You are not logged into any GitHub hosts.\" >&2\n  exit 1\nfi\nexit 1\n",
        );
        std::env::set_var("ROGER_GH_BIN", &signed_out_script);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/github/repos?refresh=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: GithubReposResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.state, GithubDiscoveryState::SignedOut);
        assert!(parsed.repos.is_empty());

        std::env::remove_var("ROGER_GH_BIN");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn github_repos_fetches_caches_filters_and_populates_project_id() {
        let _guard = ENV_LOCK.lock().await;
        let (state, dir) = make_test_state();

        let project = state
            .db
            .create_project(CreateProjectReq {
                name: "alpha".to_string(),
                github: Some("octocat/alpha".to_string()),
                ..Default::default()
            })
            .unwrap();

        let counter_file = dir.join("gh-calls.log");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"gh version 2.60.0\"\n  exit 0\nfi\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then\n  echo \"Logged in to github.com as octocat\"\n  exit 0\nfi\nif [ \"$1\" = \"api\" ] && [ \"$2\" = \"user\" ]; then\n  echo \"octocat\"\n  exit 0\nfi\nif [ \"$1\" = \"api\" ]; then\n  echo \"call\" >> \"{}\"\n  cat <<'JSON'\n[\n  {{\"full_name\":\"acme/beta\",\"private\":true,\"default_branch\":\"main\",\"pushed_at\":\"2026-12-28T10:00:00Z\"}},\n  {{\"full_name\":\"octocat/alpha\",\"private\":false,\"default_branch\":\"develop\",\"pushed_at\":\"2026-12-27T10:00:00Z\"}}\n]\nJSON\n  exit 0\nfi\nexit 1\n",
            counter_file.display()
        );
        let gh_script = write_executable_script(&dir, "fake-gh-ready.sh", &script);
        std::env::set_var("ROGER_GH_BIN", &gh_script);

        let app = crate::http::build_router(state);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/repos?q=&refresh=")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: GithubReposResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.state, GithubDiscoveryState::Ready);
        assert_eq!(parsed.account.as_deref(), Some("octocat"));
        assert_eq!(parsed.repos.len(), 2);
        assert_eq!(parsed.repos[0].name_with_owner, "acme/beta");
        assert!(parsed.repos[0].private);
        assert_eq!(parsed.repos[0].project_id, None);
        assert_eq!(parsed.repos[1].name_with_owner, "octocat/alpha");
        assert_eq!(parsed.repos[1].default_branch.as_deref(), Some("develop"));
        assert_eq!(
            parsed.repos[1].project_id.as_deref(),
            Some(project.id.as_str())
        );
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            1
        );

        let resp_cached = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/repos?q=ACME")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_cached.status(), StatusCode::OK);
        let body_cached = axum::body::to_bytes(resp_cached.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed_cached: GithubReposResponse = serde_json::from_slice(&body_cached).unwrap();
        assert_eq!(parsed_cached.repos.len(), 1);
        assert_eq!(parsed_cached.repos[0].name_with_owner, "acme/beta");
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            1
        );

        let resp_refresh = app
            .oneshot(
                Request::builder()
                    .uri("/api/github/repos?refresh=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_refresh.status(), StatusCode::OK);
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            2
        );

        std::env::remove_var("ROGER_GH_BIN");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn worker_github_tokens_validate_save_list_and_delete() {
        let _guard = ENV_LOCK.lock().await;
        let (state, dir) = make_test_state();

        state
            .db
            .create_project(CreateProjectReq {
                name: "ok-repo".to_string(),
                github: Some("acme/ok-repo".to_string()),
                ..Default::default()
            })
            .unwrap();
        state
            .db
            .create_project(CreateProjectReq {
                name: "secret-repo".to_string(),
                github: Some("acme/secret-repo".to_string()),
                ..Default::default()
            })
            .unwrap();

        let valid_token = "ghp_valid_secret_token_987654321";

        let stub_router = Router::new()
            .route(
                "/user",
                get({
                    let valid_token = valid_token.to_string();
                    move |headers: HeaderMap| {
                        let valid_token = valid_token.clone();
                        async move {
                            let auth = headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("");
                            if auth != format!("Bearer {valid_token}") {
                                return (
                                    StatusCode::UNAUTHORIZED,
                                    Json(serde_json::json!({ "message": "Bad credentials" })),
                                )
                                    .into_response();
                            }
                            let mut resp = (
                                StatusCode::OK,
                                Json(serde_json::json!({ "login": "acme-bot" })),
                            )
                                .into_response();
                            resp.headers_mut().insert(
                                "github-authentication-token-expiration",
                                HeaderValue::from_static("2099-06-01 12:00:00 UTC"),
                            );
                            resp
                        }
                    }
                }),
            )
            .route(
                "/repos/{owner}/{repo}",
                get(
                    |Path((owner, repo)): Path<(String, String)>| async move {
                        if owner.eq_ignore_ascii_case("acme")
                            && repo.eq_ignore_ascii_case("ok-repo")
                        {
                            StatusCode::OK.into_response()
                        } else {
                            StatusCode::NOT_FOUND.into_response()
                        }
                    },
                ),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, stub_router).await;
        });

        std::env::set_var("ROGER_GITHUB_API_BASE", format!("http://{addr}"));
        let mut hub_state: ServerState = state.clone().into();
        hub_state.hub_identity.hub = true;
        hub_state.bind_ports();
        let app = crate::http::build_router(hub_state);

        let bad_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/workers/github-tokens")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&UpsertWorkerGithubTokenReq {
                            owner: Some("acme".to_string()),
                            token: "ghp_wrong_token".to_string(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
        let bad_body = String::from_utf8(
            axum::body::to_bytes(bad_resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(!bad_body.contains("ghp_wrong_token"));

        let save_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/workers/github-tokens")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&UpsertWorkerGithubTokenReq {
                            owner: Some("acme".to_string()),
                            token: valid_token.to_string(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(save_resp.status(), StatusCode::OK);
        let save_bytes = axum::body::to_bytes(save_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let save_text = String::from_utf8(save_bytes.to_vec()).unwrap();
        assert!(!save_text.contains(valid_token));
        let save_parsed: WorkerGithubTokensResponse = serde_json::from_slice(&save_bytes).unwrap();
        assert_eq!(save_parsed.tokens.len(), 1);
        assert_eq!(save_parsed.tokens[0].owner, "acme");
        assert_eq!(save_parsed.tokens[0].status, WorkerGithubTokenStatus::Valid);
        assert_eq!(
            save_parsed.tokens[0].expires_at.as_deref(),
            Some("2099-06-01T12:00:00+00:00")
        );
        assert_eq!(
            save_parsed.tokens[0].inaccessible_repos,
            vec!["acme/secret-repo".to_string()]
        );

        let db_meta = state
            .db
            .with_conn(|conn| {
                Database::setting_value(conn, github_tokens::WORKER_GITHUB_TOKENS_META_KEY)
            })
            .unwrap()
            .unwrap();
        assert!(!db_meta.contains(valid_token));

        let creds = github_tokens::collect_worker_git_credentials(&state.data_dir).unwrap();
        assert_eq!(creds.get("acme").map(String::as_str), Some(valid_token));

        let auto_owner_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/workers/github-tokens")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&UpsertWorkerGithubTokenReq {
                            owner: None,
                            token: valid_token.to_string(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_owner_resp.status(), StatusCode::OK);
        let auto_parsed: WorkerGithubTokensResponse = serde_json::from_slice(
            &axum::body::to_bytes(auto_owner_resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(auto_parsed.tokens.len(), 2);
        assert!(auto_parsed.tokens.iter().any(|t| t.owner == "acme-bot"));

        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/workers/github-tokens")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_bytes = axum::body::to_bytes(list_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(!String::from_utf8(list_bytes.to_vec())
            .unwrap()
            .contains(valid_token));

        let del_resp = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/workers/github-tokens/acme")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);
        let del_parsed: WorkerGithubTokensResponse = serde_json::from_slice(
            &axum::body::to_bytes(del_resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(del_parsed.tokens.len(), 1);
        assert_eq!(del_parsed.tokens[0].owner, "acme-bot");
        let creds_after = github_tokens::collect_worker_git_credentials(&state.data_dir).unwrap();
        assert!(!creds_after.contains_key("acme"));
        assert_eq!(
            creds_after.get("acme-bot").map(String::as_str),
            Some(valid_token)
        );

        server_handle.abort();
        std::env::remove_var("ROGER_GITHUB_API_BASE");
        let _ = fs::remove_dir_all(&dir);
    }
}
