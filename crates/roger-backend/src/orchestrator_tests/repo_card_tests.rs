use super::repo_card::WorkspaceRepoCards;
use super::store::{self, CreateOrchTaskParams};
use super::types::OrchEvent;
use crate::coordination::state::{AppState, AuthContext};
use crate::db::Database;
use crate::models::{CreateProjectReq, Project};
use crate::runtime::acp_manager::SessionTokenInfo;
use crate::runtime::agent_registry::AgentRegistry;
use crate::test_app::ENV_LOCK;
use axum::http::StatusCode;
use axum::{Extension, Router};
use roger_protocol::{RepoCardStatus, WorkspaceRepoCard};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tokio::net::TcpListener;
use uuid::Uuid;

const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
if [ -f "$here/signed-out" ]; then
  echo "To get started with GitHub CLI, please run:  gh auth login" >&2
  exit 4
fi
if [ "$2" = "repos/acme/missing" ] || [ -f "$here/revoked" ]; then
  echo "gh: Not Found (HTTP 404)" >&2
  exit 1
fi
echo '{"private":true}'
"#;

struct Fixture {
    ui: String,
    agent: String,
    client: reqwest::Client,
    state: AppState,
    task_id: String,
    tmp: PathBuf,
    _env: tokio::sync::MutexGuard<'static, ()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::env::remove_var("ROGER_GH_BIN");
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

impl Fixture {
    async fn new() -> Self {
        let env = ENV_LOCK.lock().await;
        let tmp = std::env::temp_dir().join(format!("roger-repo-card-{}", Uuid::new_v4()));
        let data = tmp.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let gh = tmp.join("gh");
        std::fs::write(&gh, FAKE_GH).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("ROGER_GH_BIN", &gh);

        let db = Database::open(&data).unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.projects_root = tmp.join("projects").to_string_lossy().into_owned();
        db.save_settings(&settings).unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let state = AppState::new_with_data_dir(db, agents, data, 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Tidy workspaces".into(),
                goal: "Tidy".into(),
                agent_id: "claude".into(),
                model: "sonnet".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let auth = AuthContext::AgentSession(SessionTokenInfo {
            token: "clks_agent".into(),
            chat_id: task.id.clone(),
            provider_id: "claude".into(),
            workspace_dir: "/tmp".into(),
        });
        let ui = serve(crate::test_app::build_router(state.clone())).await;
        let agent = serve(crate::test_app::build_router(state.clone()).layer(Extension(auth))).await;
        Self {
            ui,
            agent,
            client: reqwest::Client::new(),
            state,
            task_id: task.id,
            tmp,
            _env: env,
        }
    }

    fn workspace(&self, name: &str, github: &str) -> Project {
        self.state
            .db
            .create_project(CreateProjectReq {
                name: name.into(),
                github: Some(github.into()),
                ..Default::default()
            })
            .unwrap()
    }

    fn projects(&self) -> Vec<Project> {
        self.state.db.list_projects().unwrap()
    }

    fn repos_of(&self, project_id: &str) -> Vec<String> {
        self.state
            .db
            .get_project(project_id)
            .unwrap()
            .unwrap()
            .repos
            .into_iter()
            .filter_map(|r| r.github_repo)
            .collect()
    }

    async fn tool(&self, args: Value) -> (bool, String) {
        let reply: Value = self
            .client
            .post(format!("{}/mcp/integrations", self.agent))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "workspace_repo_card", "arguments": args }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        (
            reply["result"]["isError"].as_bool().unwrap_or(false),
            reply["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string(),
        )
    }

    async fn open(&self, args: Value) -> WorkspaceRepoCard {
        let (is_error, text) = self.tool(args).await;
        assert!(!is_error, "{text}");
        let out: Value = serde_json::from_str(&text).unwrap();
        let card = self.card(out["card_id"].as_str().unwrap()).await;
        assert_eq!(out["error"].as_str(), card.error.as_deref());
        card
    }

    async fn cards(&self) -> Vec<WorkspaceRepoCard> {
        self.client
            .get(format!("{}/api/workspace-repo-cards", self.ui))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn card(&self, id: &str) -> WorkspaceRepoCard {
        self.cards().await.into_iter().find(|c| c.id == id).unwrap()
    }

    async fn post(&self, base: &str, id: &str, verb: &str, body: Value) -> (StatusCode, Value) {
        let resp = self
            .client
            .post(format!("{base}/api/workspace-repo-cards/{id}/{verb}"))
            .json(&body)
            .send()
            .await
            .unwrap();
        (resp.status(), resp.json().await.unwrap())
    }

    async fn confirm(&self, id: &str, body: Value) -> (StatusCode, Value) {
        self.post(&self.ui, id, "confirm", body).await
    }

    async fn confirm_fails(&self, id: &str, body: Value, status: StatusCode, message: &str) {
        let (got, reply) = self.confirm(id, body).await;
        assert_eq!(got, status, "{reply}");
        assert_eq!(reply["error"], message);
        let card = self.card(id).await;
        assert_eq!(card.state, RepoCardStatus::Pending);
        assert_eq!(card.error.as_deref(), Some(message));
    }
}

#[tokio::test]
async fn add_waits_for_the_user_and_refuses_the_agent() {
    let fx = Fixture::new().await;
    let platform = fx.workspace("Platform", "acme/core");
    let mut events = fx.state.orchestrator.subscribe();

    let card = fx
        .open(json!({ "action": "add", "repo": "https://github.com/acme/api.git", "workspace": "  platform " }))
        .await;
    assert_eq!(card.repo, "acme/api");
    assert_eq!(card.project_id.as_deref(), Some(platform.id.as_str()));
    assert_eq!(card.workspace_name, "Platform");
    assert_eq!(card.choices.len(), 1);
    assert_eq!(card.private, Some(true));
    assert_eq!(
        card.clone_destination,
        Some(
            fx.tmp
                .join("projects")
                .join("api")
                .to_string_lossy()
                .into_owned()
        )
    );
    assert_eq!(card.source_task_id.as_deref(), Some(fx.task_id.as_str()));
    assert_eq!(card.source_title.as_deref(), Some("Tidy workspaces"));
    assert_eq!(card.error, None);
    assert!(matches!(
        events.try_recv(),
        Ok(OrchEvent::WorkspaceRepoCardUpdated { update }) if update.card_id == card.id && update.card.is_some()
    ));
    let again = fx
        .open(json!({ "action": "add", "repo": "github.com/acme/api" }))
        .await;
    assert_eq!(again.id, card.id);
    assert_eq!(again.project_id, card.project_id);
    assert_eq!(fx.repos_of(&platform.id), ["acme/core"]);

    for verb in ["confirm", "dismiss"] {
        let (status, _) = fx.post(&fx.agent, &card.id, verb, json!({})).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let listed = fx
        .client
        .get(format!("{}/api/workspace-repo-cards", fx.agent))
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), StatusCode::FORBIDDEN);
    assert_eq!(fx.repos_of(&platform.id), ["acme/core"]);

    let (status, done) = fx.confirm(&card.id, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["state"], "done");
    assert_eq!(fx.repos_of(&platform.id), ["acme/core", "acme/api"]);
    assert_eq!(fx.card(&card.id).await.state, RepoCardStatus::Done);

    let (status, twice) = fx.confirm(&card.id, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{twice}");
    assert_eq!(fx.repos_of(&platform.id).len(), 2);
}

#[tokio::test]
async fn create_then_remove_keeps_the_clone() {
    let fx = Fixture::new().await;
    let clone = fx.tmp.join("clone");
    std::fs::create_dir_all(clone.join(".git")).unwrap();
    let platform = fx.workspace("Platform", "acme/core");
    let saved = clone.to_string_lossy().into_owned();
    let added = fx
        .client
        .post(format!("{}/api/projects/{}/repos", fx.ui, platform.id))
        .json(&json!({ "github": "acme/web", "path": saved }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);

    let card = fx
        .open(json!({ "action": "create", "repo": "acme/web", "workspace": "Storefront" }))
        .await;
    assert_eq!(card.error, None);
    assert!(card.choices.is_empty());
    assert_eq!(card.clone_destination.as_deref(), Some(saved.as_str()));
    let (status, done) = fx.confirm(&card.id, json!({ "name": " Shop " })).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["workspace_name"], "Shop");
    let shop = fx
        .projects()
        .into_iter()
        .find(|p| p.name == "Shop")
        .unwrap();
    assert_eq!(shop.path, saved);
    assert_eq!(fx.repos_of(&shop.id), ["acme/web"]);

    let card = fx
        .open(json!({ "action": "remove", "repo": "acme/web" }))
        .await;
    assert_eq!(card.project_id, None);
    assert_eq!(card.clone_destination, None);
    assert_eq!(card.private, None);
    assert_eq!(card.choices.len(), 2);
    fx.confirm_fails(
        &card.id,
        json!({}),
        StatusCode::BAD_REQUEST,
        "Pick a workspace first.",
    )
    .await;
    fx.confirm_fails(
        &card.id,
        json!({ "project_id": shop.id }),
        StatusCode::BAD_REQUEST,
        "Cannot remove the main repository from a workspace",
    )
    .await;
    let (status, done) = fx
        .confirm(&card.id, json!({ "project_id": platform.id }))
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(fx.repos_of(&platform.id), ["acme/core"]);
    assert_eq!(fx.repos_of(&shop.id), ["acme/web"]);
    assert!(clone.join(".git").is_dir());
}

#[tokio::test]
async fn dismiss_changes_nothing() {
    let fx = Fixture::new().await;
    fx.workspace("Platform", "acme/core");
    let before = fx.projects().len();
    let card = fx
        .open(json!({ "action": "create", "repo": "acme/web", "workspace": "Storefront" }))
        .await;
    let mut events = fx.state.orchestrator.subscribe();

    let (status, _) = fx.post(&fx.ui, &card.id, "dismiss", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(matches!(
        events.try_recv(),
        Ok(OrchEvent::WorkspaceRepoCardUpdated { update }) if update.card.is_none()
    ));
    assert!(fx.cards().await.is_empty());
    assert_eq!(fx.projects().len(), before);
    let (status, _) = fx.confirm(&card.id, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn problems_show_on_the_card_and_again_on_confirm() {
    let fx = Fixture::new().await;
    let platform = fx.workspace("Platform", "acme/core");

    let cases = [
        (
            json!({ "action": "add", "repo": "acme/missing", "workspace": "Platform" }),
            "Roger can't find acme/missing on GitHub, or your GitHub account has no access to it.",
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "action": "add", "repo": "acme/core", "workspace": platform.id }),
            "acme/core is already in the workspace \"Platform\".",
            StatusCode::CONFLICT,
        ),
        (
            json!({ "action": "create", "repo": "acme/web", "workspace": " PLATFORM " }),
            "A workspace named \"PLATFORM\" already exists.",
            StatusCode::CONFLICT,
        ),
        (
            json!({ "action": "create", "repo": "acme/core", "workspace": "Fresh" }),
            "acme/core is already in Roger as the workspace \"Platform\".",
            StatusCode::CONFLICT,
        ),
        (
            json!({ "action": "remove", "repo": "acme/api", "workspace": "Platform" }),
            "acme/api isn't in the workspace \"Platform\".",
            StatusCode::NOT_FOUND,
        ),
    ];
    for (args, message, status) in cases {
        let card = fx.open(args).await;
        assert_eq!(card.error.as_deref(), Some(message));
        fx.confirm_fails(&card.id, json!({}), status, message).await;
        fx.post(&fx.ui, &card.id, "dismiss", json!({})).await;
    }

    let card = fx
        .open(json!({ "action": "add", "repo": "acme/api", "workspace": "Nope" }))
        .await;
    assert_eq!(
        card.error.as_deref(),
        Some("There's no workspace called \"Nope\".")
    );
    assert_eq!(card.project_id, None);
    let card = fx
        .open(json!({ "action": "remove", "repo": "acme/api" }))
        .await;
    assert_eq!(
        card.error.as_deref(),
        Some("No workspace contains acme/api.")
    );

    let (is_error, text) = fx
        .tool(json!({ "action": "add", "repo": "not a repo" }))
        .await;
    assert!(is_error);
    assert_eq!(text, "Invalid GitHub repository 'not a repo'");
    let (is_error, _) = fx
        .tool(json!({ "action": "create", "repo": "acme/web" }))
        .await;
    assert!(is_error);
    assert_eq!(fx.projects().len(), 1);
    assert_eq!(fx.repos_of(&platform.id), ["acme/core"]);
}

#[tokio::test]
async fn github_access_is_checked_again_on_confirm() {
    let fx = Fixture::new().await;
    let platform = fx.workspace("Platform", "acme/core");
    let card = fx
        .open(json!({ "action": "add", "repo": "acme/api", "workspace": "Platform" }))
        .await;

    std::fs::write(fx.tmp.join("revoked"), "").unwrap();
    fx.confirm_fails(
        &card.id,
        json!({}),
        StatusCode::BAD_REQUEST,
        "Roger can't find acme/api on GitHub, or your GitHub account has no access to it.",
    )
    .await;

    std::fs::write(fx.tmp.join("signed-out"), "").unwrap();
    fx.confirm_fails(
        &card.id,
        json!({}),
        StatusCode::BAD_REQUEST,
        "GitHub CLI (gh) is signed out, so Roger can't check acme/api. Run `gh auth login`, then try again.",
    )
    .await;

    std::env::set_var("ROGER_GH_BIN", fx.tmp.join("no-gh"));
    let card = fx
        .open(json!({ "action": "add", "repo": "acme/api" }))
        .await;
    assert_eq!(
        card.error.as_deref(),
        Some("GitHub CLI (gh) is not installed, so Roger can't check acme/api.")
    );
    assert_eq!(fx.repos_of(&platform.id), ["acme/core"]);
}

#[tokio::test]
async fn a_card_left_applying_is_pending_after_restart() {
    let fx = Fixture::new().await;
    let card = fx
        .open(json!({ "action": "create", "repo": "acme/web", "workspace": "Storefront" }))
        .await;
    let file = fx.state.data_dir.join("workspace_repo_cards.json");
    let stuck = std::fs::read_to_string(&file)
        .unwrap()
        .replace("\"pending\"", "\"applying\"");
    std::fs::write(&file, stuck).unwrap();

    let reopened = WorkspaceRepoCards::open(&fx.state.data_dir);
    let cards = reopened.list(&fx.state).unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id, card.id);
    assert_eq!(cards[0].state, RepoCardStatus::Pending);
}
