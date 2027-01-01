use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::types::{OrchTask, OrchTaskStatus};
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use roger_coordination::state::AppState;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub(super) fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git must run");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub(super) fn commit_file(dir: &Path, name: &str, content: &str) {
    std::fs::write(dir.join(name), content).unwrap();
    git(dir, &["add", name]);
    git(dir, &["commit", "-m", name]);
}

pub(super) struct Fixture {
    pub(super) base: String,
    pub(super) client: reqwest::Client,
    pub(super) state: AppState,
    pub(super) tmp: PathBuf,
    pub(super) repo: PathBuf,
    pub(super) project_id: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

/// A test stuck behind a session lock must fail instead of blocking the run.
pub(super) async fn within_deadline(test: impl std::future::Future<Output = ()>) {
    tokio::time::timeout(Duration::from_secs(60), Box::pin(test))
        .await
        .expect("lifecycle test hung");
}

pub(super) async fn fixture() -> Fixture {
    let tmp = std::env::temp_dir().join(format!("roger-lifecycle-{}", Uuid::new_v4()));
    let repo = tmp.join("repo");
    let data = tmp.join("data");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "user.email", "test@roger.local"]);
    git(&repo, &["config", "user.name", "Roger Test"]);
    commit_file(&repo, "shared.txt", "base line\n");

    let db = Database::open(&data).unwrap();
    // Without a registered mock agent a turn falls back to a real engine.
    let agents = AgentRegistry::open_in_temp().unwrap();
    assert!(agents.get("mock").is_some());
    let state = AppState::new_with_data_dir(db, agents, data, 0);
    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    state.db.save_settings(&settings).unwrap();
    let project_id = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "LifecycleRepo".into(),
            description: String::new(),
            path: Some(repo.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap()
        .id;
    let app = crate::test_app::build_app(state.clone(), std::sync::Arc::new(String::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Fixture {
        base: format!("http://{addr}"),
        client: reqwest::Client::new(),
        state,
        tmp,
        repo,
        project_id,
    }
}

impl Fixture {
    pub(super) fn bare_thread(&self, title: &str, work_type: Option<&str>) -> OrchTask {
        store::create_task(
            &self.state.db,
            CreateOrchTaskParams {
                title: title.into(),
                goal: title.into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                work_type: work_type.map(str::to_string),
                ..Default::default()
            },
        )
        .unwrap()
    }

    pub(super) async fn thread(&self, title: &str, work_type: Option<&str>) -> (OrchTask, PathBuf) {
        let wt = crate::workspace::git_diff::create_git_worktree(
            &self.repo,
            &self.state.db.worktrees_dir,
            "LifecycleRepo",
            Some("main"),
            Some(title),
        )
        .await
        .unwrap();
        let task = store::create_task(
            &self.state.db,
            CreateOrchTaskParams {
                title: title.into(),
                goal: title.into(),
                project_id: Some(self.project_id.clone()),
                branch: Some(wt.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                work_type: work_type.map(str::to_string),
                ..Default::default()
            },
        )
        .unwrap();
        (task, wt.path)
    }

    pub(super) fn get(&self, id: &str) -> OrchTask {
        store::get_task(&self.state.db, id).unwrap().unwrap()
    }

    pub(super) fn patch(&self, id: &str, patch: UpdateOrchTaskParams) {
        store::update_task(&self.state.db, id, patch).unwrap();
    }

    pub(super) fn set_status(&self, id: &str, status: OrchTaskStatus) {
        self.patch(
            id,
            UpdateOrchTaskParams {
                status: Some(status),
                ..Default::default()
            },
        );
    }

    pub(super) async fn wait_for(&self, id: &str, what: &str, done: impl Fn(&OrchTask) -> bool) -> OrchTask {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let task = self.get(id);
                if done(&task) && !self.state.orchestrator.is_task_active(id).await {
                    return task;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}: {:?}", self.get(id)))
    }

    /// Starts a real mock-agent turn and waits until it is streaming.
    pub(super) async fn open_turn(&self, id: &str, prompt: &str) {
        super::runner::spawn_task_turn(self.state.clone(), id.to_string(), prompt.to_string())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            while !self
                .state
                .orchestrator
                .get_live_transcript(id)
                .await
                .is_some_and(|t| t.accumulated.contains("Partial output"))
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("mock turn should be open");
    }

    pub(super) async fn post(&self, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut req = self.client.post(format!("{}{path}", self.base));
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        (status, resp.json().await.unwrap_or(Value::Null))
    }

    pub(super) async fn merge(&self, id: &str, body: Option<Value>) -> (u16, Value) {
        self.post(&format!("/api/orchestrator/tasks/{id}/merge"), body)
            .await
    }

    pub(super) async fn accept(&self, id: &str, body: Option<Value>) -> (u16, Value) {
        self.post(&format!("/api/orchestrator/tasks/{id}/accept"), body)
            .await
    }
}
