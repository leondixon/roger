//! Testing, ready to ship, shipping: how a finished thread reaches the base branch.

use super::restart_resume::claim_interrupted_threads;
use super::routes::{
    reconcile_interrupted_merges, reconcile_interrupted_tasks, reconcile_stale_runtime_tasks,
};
use super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::types::{AfterResolve, ConflictResolution, OrchEvent, OrchTask, OrchTaskStatus};
use crate::db::Database;
use crate::coordination::state::AppState;
use crate::runtime::agent_registry::AgentRegistry;
use crate::workspace::git_diff::{MergeBlockerCode, MergeBlockerInfo};
use serde_json::{json, Value};
use std::collections::HashSet;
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
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap()
        .id;
    let app = crate::server::build_app(state.clone(), std::sync::Arc::new(String::new()));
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

    pub(super) async fn task_complete(&self, id: &str) -> Value {
        let resp: Value = self
            .client
            .post(format!("{}/mcp/orchestrator?role=task-worker", self.base))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "task_complete", "arguments": { "task_id": id, "summary": "Done" } }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str::<Value>(text).unwrap()["task"].clone()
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

    pub(super) fn on_main(&self, name: &str) -> bool {
        self.repo.join(name).exists()
    }
}

#[tokio::test]
async fn hand_over_tests_then_waits_or_ships_the_queued_merge() {
    within_deadline(async {
        let f = fixture().await;
        let (queued, queued_wt) = f.thread("queued during testing", None).await;
        commit_file(&queued_wt, "queued.txt", "queued\n");
        let (waiting, waiting_wt) = f.thread("waits for the user", None).await;
        commit_file(&waiting_wt, "waiting.txt", "waiting\n");

        let release_queued = f.tmp.join("release-queued");
        let release_waiting = f.tmp.join("release-waiting");
        f.open_turn(
            &queued.id,
            &format!("holdturn={}", release_queued.display()),
        )
        .await;
        f.open_turn(
            &waiting.id,
            &format!("holdturn={}", release_waiting.display()),
        )
        .await;

        let mut events = f.state.orchestrator.subscribe();
        assert_eq!(f.task_complete(&queued.id).await["status"], "testing");
        assert_eq!(f.task_complete(&waiting.id).await["status"], "testing");
        let order: Vec<String> = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|e| e.task_id() == Some(queued.id.as_str()))
            .filter_map(|e| match e {
                OrchEvent::TaskUpdated { task } => Some(task.status.as_str().to_string()),
                OrchEvent::TaskCompleted { .. } => Some("completed_event".to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["testing", "completed_event"]);

        let (status, body) = f.merge(&queued.id, None).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["task"]["status"], "testing");
        assert_eq!(body["task"]["merge_queued"], true);
        assert!(!f.on_main("queued.txt"));

        std::fs::write(&release_queued, "").unwrap();
        std::fs::write(&release_waiting, "").unwrap();

        let shipped = f
            .wait_for(&queued.id, "the queued merge", |t| {
                t.status == OrchTaskStatus::Completed && t.merged_at.is_some()
            })
            .await;
        assert!(!shipped.merge_queued);
        assert!(f.on_main("queued.txt"));

        let ready = f
            .wait_for(&waiting.id, "ready to ship", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        assert!(ready.current_activity.is_none());
        assert!(!f.on_main("waiting.txt"));

        let _ = f.state.acp_manager.evict_chat_sessions(&waiting.id).await;
    })
    .await;
}

#[tokio::test]
async fn ship_now_ends_the_checks_unless_they_left_files_or_the_thread_is_busy() {
    within_deadline(async {
        let f = fixture().await;
        let (dirty, dirty_wt) = f.thread("leaves files behind", None).await;
        commit_file(&dirty_wt, "dirty.txt", "committed\n");
        let (clean, clean_wt) = f.thread("clean checks", None).await;
        commit_file(&clean_wt, "clean.txt", "committed\n");
        f.open_turn(&dirty.id, "waitcancel dirty").await;
        f.open_turn(&clean.id, "waitcancel clean").await;
        let ship = Some(json!({ "ship_now": true }));

        let (status, _) = f.merge(&dirty.id, ship.clone()).await;
        assert_eq!(status, 409);
        assert!(f.state.orchestrator.is_task_busy(&dirty.id).await);
        assert_eq!(f.get(&dirty.id).status, OrchTaskStatus::Running);

        f.task_complete(&dirty.id).await;
        f.task_complete(&clean.id).await;
        std::fs::write(dirty_wt.join("leftover.txt"), "written by the checks\n").unwrap();
        let head = git(&f.repo, &["rev-parse", "main"]);

        let (status, body) = f.merge(&dirty.id, ship.clone()).await;
        assert_eq!(status, 409, "{body}");
        assert!(body["error"]
            .as_str()
            .unwrap()
            .contains("uncommitted files"));
        let stopped = f.get(&dirty.id);
        assert_eq!(stopped.status, OrchTaskStatus::ReadyToShip);
        assert!(!stopped.merge_queued);
        assert!(stopped.current_activity.is_some());
        assert!(!f.state.orchestrator.is_task_active(&dirty.id).await);
        assert_eq!(git(&f.repo, &["rev-parse", "main"]), head);

        let (status, body) = f.merge(&clean.id, ship).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["task"]["status"], "completed");
        assert!(f.on_main("clean.txt"));
        assert!(!f.state.orchestrator.is_task_active(&clean.id).await);
    })
    .await;
}

#[tokio::test]
async fn accept_during_testing_never_strands_or_needlessly_stops_the_checks() {
    within_deadline(async {
        let f = fixture().await;
        let (changed, changed_wt) = f.thread("accept with changes", None).await;
        commit_file(&changed_wt, "kept.txt", "kept\n");
        let (clean, clean_wt) = f.thread("accept without changes", None).await;
        std::fs::write(clean_wt.join("scratch.txt"), "removed by the checks\n").unwrap();
        f.open_turn(&changed.id, "waitcancel changed").await;
        f.open_turn(&clean.id, "waitcancel clean").await;
        f.task_complete(&changed.id).await;
        f.task_complete(&clean.id).await;
        std::fs::remove_file(clean_wt.join("scratch.txt")).unwrap();

        let (status, body) = f.accept(&changed.id, None).await;
        assert_eq!(status, 409);
        assert_eq!(
            body["error"],
            "Worktree has repository changes — review Diff or Merge instead"
        );
        assert!(f.state.orchestrator.is_task_active(&changed.id).await);
        assert_eq!(f.get(&changed.id).status, OrchTaskStatus::Testing);

        let (status, body) = f
            .accept(&changed.id, Some(json!({ "close_unmerged": true })))
            .await;
        assert_eq!(status, 200, "{body}");
        let closed = f.get(&changed.id);
        assert_eq!(closed.status, OrchTaskStatus::Completed);
        assert!(closed.acknowledged_at.is_some());
        assert!(closed.worktree_path.is_some());
        assert!(changed_wt.join("kept.txt").exists());
        git(
            &f.repo,
            &["rev-parse", "--verify", closed.branch.as_deref().unwrap()],
        );
        assert!(!f.state.orchestrator.is_task_active(&changed.id).await);

        let (status, body) = f.accept(&clean.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(f.get(&clean.id).status, OrchTaskStatus::Completed);
        assert!(!clean_wt.exists());
        assert!(!f.state.orchestrator.is_task_active(&clean.id).await);

        let (idle, idle_wt) = f.thread("testing without a turn", None).await;
        commit_file(&idle_wt, "idle.txt", "idle\n");
        f.set_status(&idle.id, OrchTaskStatus::Testing);
        let (status, _) = f.accept(&idle.id, None).await;
        assert_eq!(status, 409);
        assert_eq!(f.get(&idle.id).status, OrchTaskStatus::ReadyToShip);
    })
    .await;
}

#[tokio::test]
async fn unshipped_merges_return_to_ready_to_ship_or_the_previous_status() {
    within_deadline(async {
        let f = fixture().await;
        let (ready, ready_wt) = f.thread("conflicts when ready", None).await;
        commit_file(&ready_wt, "shared.txt", "from ready\n");
        let (paused, paused_wt) = f.thread("conflicts when paused", None).await;
        commit_file(&paused_wt, "shared.txt", "from paused\n");
        commit_file(&f.repo, "shared.txt", "from main\n");
        f.set_status(&ready.id, OrchTaskStatus::Completed);
        f.set_status(&paused.id, OrchTaskStatus::Paused);

        for (id, expected) in [
            (&ready.id, OrchTaskStatus::ReadyToShip),
            (&paused.id, OrchTaskStatus::Paused),
        ] {
            let (status, body) = f.merge(id, None).await;
            assert_eq!(status, 409, "{body}");
            let after = f.get(id);
            assert_eq!(after.status, expected);
            assert!(!after.merge_queued && !after.merge_in_progress);
        }

        // Queued behind another merge in the repository: shipping until it runs or is cancelled.
        let repo_key = std::fs::canonicalize(&f.repo)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let lock = f.state.orchestrator.repo_merge_lock_for(&repo_key).await;
        let held = lock.lock_owned().await;
        let (status, body) = f.merge(&paused.id, None).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["task"]["status"], "shipping");
        let cancelled = f
            .client
            .delete(format!(
                "{}/api/orchestrator/tasks/{}/merge",
                f.base, paused.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(cancelled.status().as_u16(), 200);
        assert_eq!(f.get(&paused.id).status, OrchTaskStatus::Paused);

        let (status, _) = f.merge(&ready.id, None).await;
        assert_eq!(status, 202);
        assert_eq!(f.get(&ready.id).status, OrchTaskStatus::Shipping);
        drop(held);
        let blocked = f
            .wait_for(&ready.id, "the blocked queued merge", |t| {
                t.status != OrchTaskStatus::Shipping
            })
            .await;
        assert_eq!(blocked.status, OrchTaskStatus::ReadyToShip);
        assert!(!blocked.merge_queued);
    })
    .await;
}

#[tokio::test]
async fn startup_and_watchdog_settle_cut_off_and_legacy_threads() {
    within_deadline(async {
        let f = fixture().await;
        let message = super::settle::CHECKS_INTERRUPTED_MESSAGE;

        let row = |title: &'static str, status: OrchTaskStatus, changes: bool| {
            let f = &f;
            async move {
                let (task, wt) = f.thread(title, None).await;
                if changes {
                    commit_file(&wt, &format!("{}.txt", title.replace(' ', "-")), title);
                }
                f.set_status(&task.id, status);
                task.id
            }
        };
        let queue = |id: &str, in_progress: bool| {
            f.patch(
                id,
                UpdateOrchTaskParams {
                    merge_queued: Some(true),
                    merge_in_progress: Some(in_progress),
                    ..Default::default()
                },
            );
        };

        let testing = row("testing changed", OrchTaskStatus::Testing, true).await;
        queue(&testing, false);
        let testing_clean = row("testing clean", OrchTaskStatus::Testing, false).await;
        let shipping = row("shipping", OrchTaskStatus::Shipping, true).await;
        queue(&shipping, true);
        let legacy = row("legacy changed", OrchTaskStatus::Completed, true).await;
        queue(&legacy, false);
        let legacy_clean = row("legacy clean", OrchTaskStatus::Completed, false).await;
        queue(&legacy_clean, false);
        let accepted = row("accepted", OrchTaskStatus::Completed, true).await;
        f.patch(
            &accepted,
            UpdateOrchTaskParams {
                acknowledged_at: Some(Some(store::now_rfc3339())),
                ..Default::default()
            },
        );
        let pushing = f.bare_thread("retry push", None).id;
        f.set_status(&pushing, OrchTaskStatus::Shipping);
        f.patch(
            &pushing,
            UpdateOrchTaskParams {
                merged_at: Some(Some(store::now_rfc3339())),
                merge_in_progress: Some(true),
                ..Default::default()
            },
        );

        let skip: HashSet<String> = [testing.clone()].into();
        reconcile_interrupted_merges(f.state.clone()).await;
        reconcile_interrupted_tasks(&f.state, &skip).await;
        f.wait_for(&shipping, "the resumed merge", |t| {
            t.status == OrchTaskStatus::Completed && t.merged_at.is_some()
        })
        .await;
        assert!(f.on_main("shipping.txt"));

        let check = |f: &Fixture| {
            for id in [&testing, &legacy] {
                let t = f.get(id);
                assert_eq!(t.status, OrchTaskStatus::ReadyToShip, "{}", t.title);
                assert_eq!(t.current_activity.as_deref(), Some(message), "{}", t.title);
                assert!(!t.merge_queued);
            }
            for id in [&testing_clean, &legacy_clean, &accepted] {
                let t = f.get(id);
                assert_eq!(t.status, OrchTaskStatus::Completed, "{}", t.title);
                assert!(!t.merge_queued, "{}", t.title);
            }
            let pushed = f.get(&pushing);
            assert_eq!(pushed.status, OrchTaskStatus::Completed);
            assert!(!pushed.merge_in_progress);
            assert!(pushed.merge_push_error.is_some());
        };
        check(&f);
        reconcile_interrupted_merges(f.state.clone()).await;
        assert_eq!(reconcile_interrupted_tasks(&f.state, &skip).await, 0);
        check(&f);

        let stuck_testing = row("stuck testing", OrchTaskStatus::Testing, true).await;
        let stuck_shipping = row("stuck shipping", OrchTaskStatus::Shipping, true).await;
        queue(&stuck_shipping, false);
        assert_eq!(
            reconcile_stale_runtime_tasks(&f.state, Duration::from_secs(60)).await,
            0,
            "recent rows may still be settling"
        );
        assert_eq!(
            reconcile_stale_runtime_tasks(&f.state, Duration::ZERO).await,
            2
        );
        assert_eq!(f.get(&stuck_testing).status, OrchTaskStatus::ReadyToShip);
        f.wait_for(&stuck_shipping, "the watchdog merge", |t| {
            t.status == OrchTaskStatus::Completed && t.merged_at.is_some()
        })
        .await;
    })
    .await;
}

#[tokio::test]
async fn threads_with_nothing_to_merge_complete() {
    within_deadline(async {
        let f = fixture().await;

        let (research, _) = f.thread("research only", Some("codebase_research")).await;
        f.open_turn(&research.id, "waitcancel research").await;
        assert_eq!(f.task_complete(&research.id).await["status"], "completed");
        assert!(f.state.orchestrator.is_task_active(&research.id).await);
        let (status, body) = f.accept(&research.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.get(&research.id).acknowledged_at.is_some());
        assert!(!f.state.orchestrator.is_task_active(&research.id).await);

        let bare = f.bare_thread("no worktree", None);
        let release = f.tmp.join("release-bare");
        f.open_turn(&bare.id, &format!("holdturn={}", release.display()))
            .await;
        assert_eq!(f.task_complete(&bare.id).await["status"], "testing");
        std::fs::write(&release, "").unwrap();
        f.wait_for(&bare.id, "completion", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;

        let (clean, _) = f.thread("clean without a turn", None).await;
        assert_eq!(f.task_complete(&clean.id).await["status"], "completed");

        let (changed, wt) = f.thread("changed without a turn", None).await;
        std::fs::write(wt.join("new.txt"), "new\n").unwrap();
        assert_eq!(
            f.task_complete(&changed.id).await["status"],
            "ready_to_ship"
        );
    })
    .await;
}

#[tokio::test]
async fn threads_that_change_code_say_so_without_a_worktree() {
    within_deadline(async {
        let f = fixture().await;
        assert!(f.bare_thread("build", Some("bounded_feature")).changed_code);
        assert!(f.bare_thread("fix", Some("Stateful_Bug")).changed_code);
        for wt in [None, Some("codebase_research"), Some("ops_status"), Some("feature_spec")] {
            assert!(!f.bare_thread("unproven", wt).changed_code, "{wt:?}");
        }

        let edited = f.bare_thread("edited", Some("codebase_research"));
        store::mark_files_changed(&f.state.db, &edited.id).unwrap();
        assert!(f.get(&edited.id).changed_code);

        let planned = f.bare_thread("planned", Some("feature_spec"));
        let resolve_plan = |action: &'static str| {
            let plan = store::create_decision(
                &f.state.db,
                CreateOrchDecisionParams {
                    task_id: planned.id.clone(),
                    kind: Some("plan".into()),
                    title: "Plan".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            store::resolve_decision(&f.state.db, &plan.id, "resolved", None).unwrap();
            store::set_decision_outcome(&f.state.db, &plan.id, action).unwrap();
            f.get(&planned.id)
        };
        assert!(!resolve_plan("revise").changed_code);
        let approved = resolve_plan("approve");
        assert!(approved.changed_code);
        assert!(approved.worktree_path.is_none());
    })
    .await;
}

#[tokio::test]
async fn work_stage_follows_the_latest_plan_then_the_task_class() {
    within_deadline(async {
        let f = fixture().await;
        let stage = |id: &str| f.get(id).work_stage;

        assert_eq!(f.bare_thread("none", None).work_stage, "building");
        assert_eq!(f.bare_thread("build", Some("bounded_feature")).work_stage, "building");
        assert_eq!(f.bare_thread("ops", Some("ops_status")).work_stage, "research");
        assert_eq!(f.bare_thread("spec", Some("Feature_Spec")).work_stage, "planning");
        let audit = f.bare_thread("audit", Some("Codebase_Research"));
        assert_eq!(audit.work_stage, "research");
        assert!(store::mark_files_changed(&f.state.db, &audit.id).unwrap());
        assert_eq!(stage(&audit.id), "building");

        let planned = f.bare_thread("planned", Some("codebase_research"));
        let plan = || {
            store::create_decision(
                &f.state.db,
                CreateOrchDecisionParams {
                    task_id: planned.id.clone(),
                    kind: Some("plan".into()),
                    title: "Plan".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let resolve = |id: String, action: &'static str| {
            let state = f.state.clone();
            async move {
                super::routes::resolve_decision_with_attachments(
                    &state,
                    &id,
                    "Feedback",
                    None,
                    Some(action),
                    false,
                    Vec::new(),
                    None,
                    None,
                )
                .await
                .unwrap()
            }
        };

        let first = plan();
        assert_eq!(stage(&planned.id), "planning");
        let revised = resolve(first.id.clone(), "revise").await;
        assert_eq!(revised.outcome.as_deref(), Some("revise"));
        assert_eq!(stage(&planned.id), "planning");
        let second = plan();
        assert_eq!(
            resolve(second.id.clone(), "approve")
                .await
                .outcome
                .as_deref(),
            Some("approve")
        );
        assert_eq!(stage(&planned.id), "building");
        let reopened = store::reopen_decision(&f.state.db, &second.id)
            .unwrap()
            .unwrap();
        assert!(reopened.outcome.is_none());
        store::resolve_decision(&f.state.db, &second.id, "dismissed", None).unwrap();
        assert_eq!(stage(&planned.id), "research");

        // Plans resolved before `outcome` existed are backfilled from the thread's messages.
        store::resolve_decision(&f.state.db, &second.id, "resolved", Some("ok")).unwrap();
        store::add_task_message(
            &f.state.db,
            &planned.id,
            "user",
            &format!(
                "Plan revision requested for \"Plan\" (decision_id: `{}`)",
                first.id
            ),
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        f.state
            .db
            .with_conn(|conn| {
                conn.execute("ALTER TABLE orch_decisions DROP COLUMN outcome", [])
                    .map_err(|e| e.to_string())?;
                store::init_orchestrator_tables(conn)
            })
            .unwrap();
        let outcome = |id: &str| {
            store::get_decision(&f.state.db, id)
                .unwrap()
                .unwrap()
                .outcome
        };
        assert_eq!(outcome(&first.id).as_deref(), Some("revise"));
        assert_eq!(outcome(&second.id).as_deref(), Some("approve"));
    })
    .await;
}

#[tokio::test]
async fn closing_a_plan_completes_the_thread_and_closing_a_decision_cancels_it() {
    within_deadline(async {
        let f = fixture().await;
        for (kind, expected) in [
            ("plan", OrchTaskStatus::Completed),
            ("decision", OrchTaskStatus::Cancelled),
        ] {
            let task = f.bare_thread(kind, None);
            let decision = store::create_decision(
                &f.state.db,
                CreateOrchDecisionParams {
                    task_id: task.id.clone(),
                    kind: Some(kind.into()),
                    title: kind.into(),
                    question: "Continue?".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            f.set_status(&task.id, OrchTaskStatus::NeedsDecision);
            let mut events = f.state.orchestrator.subscribe();

            let (status, _) = f
                .post(
                    &format!("/api/orchestrator/decisions/{}/dismiss", decision.id),
                    None,
                )
                .await;
            assert_eq!(status, 200);
            let after = f.get(&task.id);
            assert_eq!(after.status, expected, "{kind}");
            assert_eq!(after.acknowledged_at.is_some(), kind == "plan");
            let cancelled_event = std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| matches!(e, OrchEvent::TaskCancelled { .. }));
            assert_eq!(cancelled_event, kind == "decision");
        }
    })
    .await;
}

#[tokio::test]
async fn stopping_the_checks_drops_the_queued_merge_and_waits_for_the_user() {
    within_deadline(async {
        let f = fixture().await;
        let (task, worktree) = f.thread("stopped during testing", None).await;
        commit_file(&worktree, "stopped.txt", "stopped\n");
        f.open_turn(&task.id, "waitcancel stopped").await;
        assert_eq!(f.task_complete(&task.id).await["status"], "testing");
        assert_eq!(f.merge(&task.id, None).await.0, 202);

        let (status, body) = f
            .post(&format!("/api/orchestrator/tasks/{}/stop", task.id), None)
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "ready_to_ship");
        assert_eq!(body["merge_queued"], false);

        let settled = f
            .wait_for(&task.id, "the stopped turn to end", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        assert!(settled.merged_at.is_none());
        assert!(!f.on_main("stopped.txt"));

        let _ = f.state.acp_manager.evict_chat_sessions(&task.id).await;
    })
    .await;
}

fn blocker_code(task: &OrchTask) -> Option<MergeBlockerCode> {
    task.merge_blocker.as_ref().map(|b| b.code.clone())
}

fn resolve_then(after: &str) -> Option<Value> {
    Some(json!({ "strategy": "rebase_in_thread", "after_resolve": after }))
}

/// Rebases onto `onto` and settles the conflict in `shared.txt`, as the worker would.
fn rebase_and_resolve(worktree: &Path, onto: &str) {
    assert!(!git_ok(worktree, &["rebase", onto]), "the rebase should conflict");
    std::fs::write(worktree.join("shared.txt"), "both\n").unwrap();
    git(worktree, &["add", "shared.txt"]);
    git(worktree, &["-c", "core.editor=true", "rebase", "--continue"]);
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git must run")
        .status
        .success()
}

struct Conflicted {
    id: String,
    worktree: PathBuf,
    release: PathBuf,
}

impl Conflicted {
    fn release(&self) {
        std::fs::write(&self.release, "").unwrap();
    }
}

impl Fixture {
    /// A finished thread whose `shared.txt` conflicts with main. Its turns stay open until released.
    async fn conflicted(&self, title: &str) -> Conflicted {
        let release = self.tmp.join(format!("release-{}", Uuid::new_v4()));
        let (task, worktree) = self.thread(title, None).await;
        self.hold_turns_until(&task.id, &release);
        commit_file(&worktree, "shared.txt", "branch\n");
        commit_file(&worktree, "added.txt", "added\n");
        commit_file(&self.repo, "shared.txt", &format!("main for {title}\n"));
        self.patch(
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::ReadyToShip),
                latest_summary: Some("Original outcome".into()),
                ..Default::default()
            },
        );
        Conflicted {
            id: task.id,
            worktree,
            release,
        }
    }

    fn hold_turns_until(&self, id: &str, release: &Path) {
        self.state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE orch_tasks SET goal = ?2 WHERE id = ?1",
                    rusqlite::params![id, format!("holdturn={} ", release.display())],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
    }

    async fn resolve(&self, thread: &Conflicted, after: &str) -> Value {
        let (status, body) = self.merge(&thread.id, resolve_then(after)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["rebased_in_thread"], true);
        self.wait_until_open(&thread.id).await;
        body["task"].clone()
    }

    async fn wait_until_open(&self, id: &str) {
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

    async fn check(&self, id: &str, recheck: bool) -> OrchTask {
        let (status, body) = self
            .post(
                &format!("/api/orchestrator/tasks/{id}/merge-check"),
                Some(json!({ "recheck": recheck })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_value(body["task"].clone()).unwrap()
    }

    fn main_file(&self, name: &str) -> String {
        git(&self.repo, &["show", &format!("main:{name}")])
    }

    fn resolution_prompts(&self, id: &str) -> usize {
        store::list_task_messages(&self.state.db, id)
            .unwrap()
            .iter()
            .filter(|m| m.role == "user" && m.content.contains("Conflicting files:"))
            .count()
    }
}

#[tokio::test]
async fn merging_finds_the_repository_when_the_project_folder_or_project_is_gone() {
    within_deadline(async {
        let f = fixture().await;
        let mut settings = f.state.db.get_settings().unwrap();
        settings.antigravity_working_dir = String::new();
        f.state.db.save_settings(&settings).unwrap();
        let (moved, moved_worktree) = f.thread("moved folder", None).await;
        let (removed, removed_worktree) = f.thread("removed project", None).await;
        commit_file(&moved_worktree, "moved.txt", "moved\n");
        commit_file(&removed_worktree, "removed.txt", "removed\n");
        f.set_status(&moved.id, OrchTaskStatus::ReadyToShip);
        f.set_status(&removed.id, OrchTaskStatus::ReadyToShip);

        f.state
            .db
            .update_project(
                &f.project_id,
                crate::models::UpdateProjectReq {
                    path: Some(f.tmp.join("old-name").to_string_lossy().to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        let (status, body) = f.merge(&moved.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.on_main("moved.txt"));

        settings.antigravity_working_dir = f.tmp.to_string_lossy().to_string();
        f.state.db.save_settings(&settings).unwrap();
        assert!(f.state.db.delete_project(&f.project_id).unwrap());
        let (status, body) = f.merge(&removed.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.on_main("removed.txt"));
    })
    .await;
}

#[tokio::test]
async fn a_conflicting_merge_is_stored_announced_and_leaves_the_primary_checkout_alone() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.conflicted("direct conflict").await;
        std::fs::write(f.repo.join("mine.txt"), "uncommitted\n").unwrap();
        let head = git(&f.repo, &["rev-parse", "HEAD"]);
        let mut events = f.state.orchestrator.subscribe();

        let (status, body) = f.merge(&thread.id, None).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["blocker"]["code"], "merge_conflict");

        let task = f.get(&thread.id);
        assert_eq!(task.status, OrchTaskStatus::ReadyToShip);
        let blocker = task.merge_blocker.clone().expect("stored blocker");
        assert_eq!(blocker.code, MergeBlockerCode::MergeConflict);
        assert_eq!(blocker.total_files, 1);
        assert_eq!(blocker.files[0].path, "shared.txt");

        let events: Vec<OrchEvent> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        let stored_at = events.iter().position(
            |e| matches!(e, OrchEvent::TaskUpdated { task } if task.merge_blocker.is_some()),
        );
        let blocked: Vec<usize> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, OrchEvent::TaskMergeBlocked { .. }))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(blocked.len(), 1);
        assert!(stored_at.unwrap() < blocked[0]);

        assert_eq!(git(&f.repo, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&f.repo, &["status", "--porcelain"]), "?? mine.txt");
        assert_eq!(git(&f.repo, &["stash", "list"]), "");
    })
    .await;
}

#[tokio::test]
async fn a_conflict_found_after_fetching_switches_the_primary_checkout_back() {
    within_deadline(async {
        let f = fixture().await;
        let (task, worktree) = f.thread("late conflict", None).await;
        commit_file(&worktree, "shared.txt", "branch\n");
        f.set_status(&task.id, OrchTaskStatus::ReadyToShip);

        let origin = f.tmp.join("origin.git");
        let other = f.tmp.join("other");
        git(&f.tmp, &["clone", "-q", "--bare", "repo", "origin.git"]);
        git(&f.repo, &["remote", "add", "origin", &origin.to_string_lossy()]);
        git(&f.repo, &["fetch", "-q", "origin"]);
        git(&f.tmp, &["clone", "-q", "origin.git", "other"]);
        git(&other, &["config", "user.email", "other@roger.local"]);
        git(&other, &["config", "user.name", "Other"]);
        commit_file(&other, "shared.txt", "remote\n");
        git(&other, &["push", "-q", "origin", "main"]);
        git(&f.repo, &["checkout", "-q", "-b", "feature"]);

        // The last known origin has no conflict yet, so only fetching reveals it.
        assert_eq!(f.check(&task.id, false).await.merge_blocker, None);
        let (status, body) = f.merge(&task.id, None).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["blocker"]["code"], "merge_conflict");
        assert_eq!(git(&f.repo, &["branch", "--show-current"]), "feature");
        assert_eq!(git(&f.repo, &["status", "--porcelain"]), "");
    })
    .await;
}

#[tokio::test]
async fn resolve_and_merge_ships_without_a_second_click() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.conflicted("resolve and merge").await;
        assert_eq!(f.merge(&thread.id, None).await.0, 409);

        let started = f.resolve(&thread, "merge").await;
        assert_eq!(started["status"], "running");
        assert_eq!(started["merge_blocker"], Value::Null);
        assert_eq!(started["conflict_resolution"]["mode"], "merge");
        assert_eq!(started["conflict_resolution"]["files"], json!(["shared.txt"]));

        rebase_and_resolve(&thread.worktree, "main");
        assert_eq!(f.task_complete(&thread.id).await["status"], "testing");
        assert!(f.main_file("shared.txt").starts_with("main for"));
        thread.release();

        let shipped = f
            .wait_for(&thread.id, "the automatic merge", |t| t.merged_at.is_some())
            .await;
        assert_eq!(f.main_file("shared.txt"), "both");
        assert_eq!(shipped.conflict_resolution, None);
        assert_eq!(shipped.merge_blocker, None);
        assert_eq!(
            shipped.latest_summary,
            "Original outcome\n\n**Conflicts resolved:** Done"
        );
    })
    .await;
}

#[tokio::test]
async fn an_answered_question_or_a_restart_still_ends_in_the_merge() {
    within_deadline(async {
        let f = fixture().await;
        let asked = f.conflicted("asks a question").await;
        let restarted = f.conflicted("restarted").await;

        f.resolve(&asked, "merge").await;
        let decision = store::create_decision(
            &f.state.db,
            CreateOrchDecisionParams {
                task_id: asked.id.clone(),
                title: "Which side?".into(),
                question: "Which side wins?".into(),
                ..Default::default()
            },
        )
        .unwrap();
        f.set_status(&asked.id, OrchTaskStatus::NeedsDecision);
        asked.release();
        let waiting = f
            .wait_for(&asked.id, "the question", |t| {
                t.status == OrchTaskStatus::NeedsDecision
            })
            .await;
        assert!(waiting.conflict_resolution.is_some());

        let release = f.tmp.join("release-answered");
        f.hold_turns_until(&asked.id, &release);
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/decisions/{}/resolve", decision.id),
                Some(json!({ "answer": "Both" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        rebase_and_resolve(&asked.worktree, "main");
        f.task_complete(&asked.id).await;
        std::fs::write(&release, "").unwrap();
        f.wait_for(&asked.id, "the merge after the answer", |t| {
            t.merged_at.is_some()
        })
        .await;

        // As a backend restart leaves it: the turn is gone, the thread still says running.
        f.patch(
            &restarted.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                conflict_resolution: Some(Some(ConflictResolution {
                    mode: AfterResolve::Merge,
                    base_branch: "main".into(),
                    files: vec!["shared.txt".into()],
                    attempts: 1,
                    handed_over: false,
                    original_summary: "Original outcome".into(),
                })),
                ..Default::default()
            },
        );
        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
        assert_eq!(claimed.ids, vec![restarted.id.clone()]);
        claimed.start(&f.state).await;
        rebase_and_resolve(&restarted.worktree, "main");
        f.task_complete(&restarted.id).await;
        restarted.release();
        f.wait_for(&restarted.id, "the merge after the restart", |t| {
            t.merged_at.is_some()
        })
        .await;
    })
    .await;
}

#[tokio::test]
async fn an_unfinished_resolution_never_merges() {
    within_deadline(async {
        type Work = fn(&Path);
        let cases: [(&str, bool, Work, &str); 4] = [
            ("silent stop", false, |wt| rebase_and_resolve(wt, "main"), "stopped before"),
            (
                "rebase left open",
                true,
                |wt| assert!(!git_ok(wt, &["rebase", "main"])),
                "unfinished git rebase",
            ),
            (
                "markers committed",
                true,
                |wt| {
                    assert!(!git_ok(wt, &["merge", "main"]));
                    git(wt, &["commit", "-am", "markers"]);
                },
                "Conflict markers are still in shared.txt",
            ),
            (
                "files left over",
                true,
                |wt| {
                    rebase_and_resolve(wt, "main");
                    std::fs::write(wt.join("leftover.txt"), "x").unwrap();
                },
                "not committed",
            ),
        ];
        let f = fixture().await;
        for (title, completes, work, reason) in cases {
            let thread = f.conflicted(title).await;
            f.resolve(&thread, "merge").await;
            work(&thread.worktree);
            if completes {
                f.task_complete(&thread.id).await;
            }
            let main = git(&f.repo, &["rev-parse", "main"]);
            thread.release();
            let back = f
                .wait_for(&thread.id, title, |t| {
                    t.status == OrchTaskStatus::ReadyToShip && t.merge_blocker.is_some()
                })
                .await;
            assert_eq!(
                blocker_code(&back),
                Some(MergeBlockerCode::ResolutionIncomplete)
            );
            let summary = back.merge_blocker.unwrap().summary;
            assert!(summary.contains(reason), "{title}: {summary}");
            assert_eq!(back.conflict_resolution, None);
            assert!(back.latest_summary.starts_with("Original outcome"));
            assert_eq!(git(&f.repo, &["rev-parse", "main"]), main, "{title}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_worktree_stopped_mid_rebase_is_refused_by_a_plain_merge() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.conflicted("mid rebase").await;
        assert!(!git_ok(&thread.worktree, &["rebase", "main"]));
        let (status, body) = f.merge(&thread.id, None).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["blocker"]["code"], "resolution_incomplete");
        assert!(thread.worktree.is_dir());
        assert!(f.main_file("shared.txt").starts_with("main for"));
    })
    .await;
}

#[tokio::test]
async fn new_conflicts_are_resolved_once_more_then_return_to_the_user() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.conflicted("main keeps moving").await;
        f.resolve(&thread, "merge").await;
        rebase_and_resolve(&thread.worktree, "main");
        f.task_complete(&thread.id).await;
        commit_file(&f.repo, "shared.txt", "main again\n");
        let second = f.tmp.join("release-second");
        f.hold_turns_until(&thread.id, &second);
        thread.release();

        tokio::time::timeout(Duration::from_secs(20), async {
            while f.resolution_prompts(&thread.id) < 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("a second resolution should start by itself");
        f.wait_until_open(&thread.id).await;
        let retrying = f.get(&thread.id);
        assert_eq!(retrying.status, OrchTaskStatus::Running);
        assert_eq!(retrying.merge_blocker, None);
        assert_eq!(retrying.conflict_resolution.unwrap().attempts, 2);

        f.task_complete(&thread.id).await;
        std::fs::write(&second, "").unwrap();
        let back = f
            .wait_for(&thread.id, "the card", |t| t.merge_blocker.is_some())
            .await;
        assert_eq!(back.status, OrchTaskStatus::ReadyToShip);
        assert_eq!(blocker_code(&back), Some(MergeBlockerCode::MergeConflict));
        assert_eq!(back.conflict_resolution, None);
        assert_eq!(f.resolution_prompts(&thread.id), 2);
        assert_eq!(f.main_file("shared.txt"), "main again");
    })
    .await;
}

#[tokio::test]
async fn resolving_for_review_returns_the_card_unmerged() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.conflicted("for review").await;
        f.resolve(&thread, "review").await;
        rebase_and_resolve(&thread.worktree, "main");
        f.task_complete(&thread.id).await;
        thread.release();
        let back = f
            .wait_for(&thread.id, "the review", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        assert_eq!(back.conflict_resolution, None);
        assert_eq!(back.merge_blocker, None);
        assert_eq!(
            back.latest_summary,
            "Original outcome\n\n**Conflicts resolved:** Done"
        );
        assert!(f.main_file("shared.txt").starts_with("main for"));
        assert_eq!(f.merge(&thread.id, None).await.0, 200);
        assert_eq!(f.main_file("shared.txt"), "both");
    })
    .await;
}

#[tokio::test]
async fn cancelling_stopping_or_new_instructions_drop_the_automatic_merge() {
    within_deadline(async {
        let f = fixture().await;
        let cancelled = f.conflicted("cancelled").await;
        f.resolve(&cancelled, "merge").await;
        rebase_and_resolve(&cancelled.worktree, "main");
        let (status, body) = f.merge(&cancelled.id, Some(json!({ "cancel": true }))).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["task"]["conflict_resolution"]["mode"], "review");
        f.task_complete(&cancelled.id).await;
        cancelled.release();
        f.wait_for(&cancelled.id, "the cancelled merge", |t| {
            t.status == OrchTaskStatus::ReadyToShip
        })
        .await;

        let stopped = f.conflicted("stopped").await;
        f.resolve(&stopped, "merge").await;
        rebase_and_resolve(&stopped.worktree, "main");
        f.task_complete(&stopped.id).await;
        let (status, body) = f
            .post(&format!("/api/orchestrator/tasks/{}/stop", stopped.id), None)
            .await;
        assert_eq!(status, 200, "{body}");
        f.wait_for(&stopped.id, "the stopped merge", |t| {
            t.status == OrchTaskStatus::ReadyToShip
        })
        .await;

        let steered = f.conflicted("steered").await;
        f.resolve(&steered, "merge").await;
        f.task_complete(&steered.id).await;
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", steered.id),
                Some(json!({ "content": "Do something else" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["conflict_resolution"], Value::Null);
        steered.release();
        f.wait_for(&steered.id, "the follow-up", |t| {
            t.status == OrchTaskStatus::ReadyToShip
        })
        .await;

        assert!(!f.on_main("added.txt"));
    })
    .await;
}

#[tokio::test]
async fn merge_check_follows_the_branch_and_only_reports_changes() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.conflicted("checked").await;
        let before = f.get(&thread.id);
        let mut events = f.state.orchestrator.subscribe();

        let found = f.check(&thread.id, false).await;
        assert_eq!(blocker_code(&found), Some(MergeBlockerCode::MergeConflict));
        assert_eq!(found.updated_at, before.updated_at);
        assert!(matches!(events.try_recv(), Ok(OrchEvent::TaskUpdated { .. })));
        f.check(&thread.id, false).await;
        assert!(events.try_recv().is_err());

        let incomplete: MergeBlockerInfo = crate::workspace::git_diff::resolution_incomplete_blocker(
            "main",
            "branch",
            &["shared.txt".to_string()],
            "Stopped".into(),
        );
        store::set_merge_blocker(&f.state.db, &thread.id, Some(&incomplete)).unwrap();
        assert_eq!(f.check(&thread.id, false).await.merge_blocker, Some(incomplete));
        assert_eq!(
            blocker_code(&f.check(&thread.id, true).await),
            Some(MergeBlockerCode::MergeConflict)
        );

        rebase_and_resolve(&thread.worktree, "main");
        assert_eq!(f.check(&thread.id, true).await.merge_blocker, None);
    })
    .await;
}

#[tokio::test]
async fn follow_up_after_a_failed_push_gets_the_output_and_a_fresh_worktree() {
    use std::os::unix::fs::PermissionsExt;

    within_deadline(async {
        let f = fixture().await;
        let bare = f.tmp.join("origin.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--bare", "-b", "main"]);
        git(&f.repo, &["remote", "add", "origin", &bare.to_string_lossy()]);
        git(&f.repo, &["push", "-u", "origin", "main"]);
        let hook = bare.join("hooks").join("pre-receive");
        std::fs::write(&hook, "#!/bin/sh\necho \"secret detected\" >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (task, old_worktree) = f.thread("rejected push", None).await;
        commit_file(&old_worktree, "added.txt", "work\n");
        f.set_status(&task.id, OrchTaskStatus::Completed);
        f.post(&format!("/api/orchestrator/tasks/{}/merge", task.id), None)
            .await;
        assert!(f.get(&task.id).merge_push_error.is_some());
        assert!(!old_worktree.exists());

        // Opting the repo out later must not send the follow-up to the primary checkout.
        f.state
            .db
            .update_project(
                &f.project_id,
                crate::models::UpdateProjectReq {
                    name: None,
                    description: None,
                    path: None,
                    color: None,
                    default_branch: None,
                    default_use_worktree: Some(false),
                    auto_push_on_merge: None,
                    linear_team_keys: None,
                    linear_project_ids: None,
                    ticket_prefix: None,
                    run_commands: None,
                    default_node_id: None,
                    ..Default::default()
                },
            )
            .unwrap();
        let main_head = git(&f.repo, &["rev-parse", "main"]);

        f.post(
            &format!("/api/orchestrator/tasks/{}/send", task.id),
            Some(json!({ "content": "drop the secret" })),
        )
        .await;

        let resumed = f.get(&task.id);
        assert!(resumed.merge_push_error.is_none());
        let worktree = PathBuf::from(resumed.worktree_path.expect("fresh worktree"));
        assert_ne!(worktree, old_worktree);
        assert_ne!(worktree, f.repo);
        assert_eq!(git(&worktree, &["rev-parse", "HEAD"]), main_head);
        let prompt = store::list_task_messages(&f.state.db, &task.id)
            .unwrap()
            .into_iter()
            .find(|m| m.role == "user")
            .expect("follow-up is stored")
            .content;
        assert!(prompt.starts_with("drop the secret"), "{prompt}");
        assert!(prompt.contains("secret detected"), "{prompt}");
    })
    .await;
}

#[tokio::test]
async fn follow_up_is_refused_rather_than_run_in_the_primary_checkout() {
    within_deadline(async {
        let f = fixture().await;
        let (task, worktree) = f.thread("no base", None).await;
        std::fs::remove_dir_all(&worktree).unwrap();
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                base_branch: Some(Some("gone".into())),
                worktree_path: Some(None),
                ..Default::default()
            },
        );

        let refused = super::runner::spawn_task_turn(f.state.clone(), task.id.clone(), "go".into())
            .await
            .unwrap_err();

        assert!(refused.contains("outside a worktree"), "{refused}");
        assert!(!f.state.orchestrator.is_task_active(&task.id).await);
        assert!(store::list_task_messages(&f.state.db, &task.id).unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn startup_reconciliation_does_not_bump_updated_at_on_old_completed_tasks() {
    within_deadline(async {
        let f = fixture().await;
        let backdate = |id: &str, ts: &str| {
            f.state
                .db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE orch_tasks SET created_at = ?1, updated_at = ?1 WHERE id = ?2",
                        rusqlite::params![ts, id],
                    )
                    .map_err(|e| e.to_string())
                })
                .unwrap();
        };

        let old_main_bare = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Old main bare".into(),
                goal: "Old main bare".into(),
                project_id: Some(f.project_id.clone()),
                branch: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        f.set_status(&old_main_bare.id, OrchTaskStatus::Completed);
        backdate(&old_main_bare.id, "2026-01-10T10:00:00Z");

        let old_main_checkout = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Old main checkout".into(),
                goal: "Old main checkout".into(),
                project_id: Some(f.project_id.clone()),
                branch: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: Some(f.repo.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        f.set_status(&old_main_checkout.id, OrchTaskStatus::Completed);
        backdate(&old_main_checkout.id, "2026-01-11T10:00:00Z");

        let old_main_missing_wt = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Old main missing wt".into(),
                goal: "Old main missing wt".into(),
                project_id: Some(f.project_id.clone()),
                branch: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: Some(f.tmp.join("deleted-wt").to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        f.set_status(&old_main_missing_wt.id, OrchTaskStatus::Completed);
        backdate(&old_main_missing_wt.id, "2026-01-12T10:00:00Z");

        let (legacy_clean, _) = f.thread("Old legacy clean queued", None).await;
        f.patch(
            &legacy_clean.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                merge_queued: Some(true),
                ..Default::default()
            },
        );
        backdate(&legacy_clean.id, "2026-01-13T10:00:00Z");

        let (zombie, zombie_wt) = f.thread("Old merged zombie", None).await;
        commit_file(&zombie_wt, "zombie.txt", "zombie\n");
        let zombie_branch = zombie.branch.clone().unwrap();
        git(
            &f.repo,
            &[
                "merge",
                "--no-ff",
                "-m",
                &format!("Merge 'Old merged zombie' ({zombie_branch})"),
                &zombie_branch,
            ],
        );
        f.set_status(&zombie.id, OrchTaskStatus::Completed);
        backdate(&zombie.id, "2026-01-14T10:00:00Z");

        std::fs::write(f.repo.join("dirty-untracked.txt"), "local edit\n").unwrap();

        let recent = f.bare_thread("Recent active thread", None);
        f.set_status(&recent.id, OrchTaskStatus::Paused);

        let skip = HashSet::new();
        for _ in 0..2 {
            reconcile_interrupted_merges(f.state.clone()).await;
            reconcile_interrupted_tasks(&f.state, &skip).await;
        }

        let got_bare = f.get(&old_main_bare.id);
        assert_eq!(got_bare.status, OrchTaskStatus::Completed);
        assert_eq!(got_bare.updated_at, "2026-01-10T10:00:00Z");

        let got_checkout = f.get(&old_main_checkout.id);
        assert_eq!(got_checkout.status, OrchTaskStatus::Completed);
        assert_eq!(got_checkout.updated_at, "2026-01-11T10:00:00Z");

        let got_missing = f.get(&old_main_missing_wt.id);
        assert_eq!(got_missing.status, OrchTaskStatus::Completed);
        assert_eq!(got_missing.updated_at, "2026-01-12T10:00:00Z");

        let got_legacy_clean = f.get(&legacy_clean.id);
        assert_eq!(got_legacy_clean.status, OrchTaskStatus::Completed);
        assert!(!got_legacy_clean.merge_queued);
        assert_eq!(got_legacy_clean.updated_at, "2026-01-13T10:00:00Z");

        let got_zombie = f.get(&zombie.id);
        assert_eq!(got_zombie.status, OrchTaskStatus::Completed);
        assert!(got_zombie.merged_at.is_some());
        assert!(got_zombie.worktree_path.is_none());
        assert_eq!(got_zombie.updated_at, "2026-01-14T10:00:00Z");

        let ordered = store::list_tasks(&f.state.db, None, None, None).unwrap();
        assert_eq!(ordered[0].id, recent.id);
    })
    .await;
}

#[tokio::test]
async fn branch_without_worktree_reconciles_on_restart_and_reattaches_on_resume() {
    within_deadline(async {
        let f = fixture().await;
        let (task, wt) = f.thread("Plan: MCP harness", Some("feature_spec")).await;
        commit_file(&wt, "mcp_harness.rs", "pub fn live() {}\n");
        let branch = task.branch.clone().unwrap();
        let expected_sha = git(&wt, &["rev-parse", "HEAD"]);

        git(
            &f.repo,
            &["worktree", "remove", "--force", &wt.to_string_lossy()],
        );
        assert!(!wt.exists());

        store::reset_files_changed(&f.state.db, &task.id).unwrap();
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                worktree_path: Some(None),
                ..Default::default()
            },
        );
        assert!(!f.get(&task.id).changed_code);

        let skip = HashSet::new();
        reconcile_interrupted_merges(f.state.clone()).await;
        reconcile_interrupted_tasks(&f.state, &skip).await;

        let reconciled = f.get(&task.id);
        assert_eq!(reconciled.status, OrchTaskStatus::ReadyToShip);
        assert!(reconciled.changed_code);
        assert_eq!(reconciled.branch.as_deref(), Some(branch.as_str()));

        let promoted = super::runner::ensure_task_worktree(&f.state, &reconciled)
            .await
            .unwrap()
            .expect("should reattach worktree for unmerged branch");
        assert_eq!(promoted.branch.as_deref(), Some(branch.as_str()));
        let reattached = PathBuf::from(promoted.worktree_path.expect("reattached path"));
        assert!(reattached.is_dir());
        assert_eq!(git(&reattached, &["rev-parse", "HEAD"]), expected_sha);
        assert_eq!(
            std::fs::read_to_string(reattached.join("mcp_harness.rs")).unwrap(),
            "pub fn live() {}\n"
        );
    })
    .await;
}

#[tokio::test]
async fn accept_succeeds_when_deleted_base_branch_was_merged_into_main() {
    within_deadline(async {
        let f = fixture().await;
        let deleted_base = "roger/plan-multi-difficulty-work-types-otask83a";
        git(&f.repo, &["checkout", "-b", deleted_base]);
        commit_file(&f.repo, "parent.txt", "from parent branch\n");
        let parent_sha = git(&f.repo, &["rev-parse", "HEAD"]);
        git(&f.repo, &["checkout", "main"]);

        let (task, wt) = f.thread("Child thread on deleted base", None).await;
        git(&wt, &["reset", "--hard", &parent_sha]);
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                base_branch: Some(Some(deleted_base.to_string())),
                ..Default::default()
            },
        );

        git(&f.repo, &["merge", "--no-ff", deleted_base, "-m", "merge parent"]);
        git(&f.repo, &["branch", "-D", deleted_base]);

        let (status, body) = f.accept(&task.id, None).await;
        assert_eq!(status, 200, "accept should succeed: {body}");
        assert_eq!(body["cleaned_worktree"], json!(true));
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::Completed);
        assert!(!wt.exists());
    })
    .await;
}

#[tokio::test]
async fn accept_succeeds_when_deleted_base_branch_was_squash_merged_into_main() {
    within_deadline(async {
        let f = fixture().await;
        let deleted_base = "roger/plan-squash-parent";
        git(&f.repo, &["checkout", "-b", deleted_base]);
        commit_file(&f.repo, "squashed.txt", "squashed change\n");
        let parent_sha = git(&f.repo, &["rev-parse", "HEAD"]);
        git(&f.repo, &["checkout", "main"]);

        let (task, wt) = f.thread("Child thread on squashed base", None).await;
        git(&wt, &["reset", "--hard", &parent_sha]);
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                base_branch: Some(Some(deleted_base.to_string())),
                ..Default::default()
            },
        );

        git(&f.repo, &["merge", "--squash", deleted_base]);
        git(&f.repo, &["commit", "-m", "squash parent into main"]);
        git(&f.repo, &["branch", "-D", deleted_base]);

        let (status, body) = f.accept(&task.id, None).await;
        assert_eq!(status, 200, "accept should succeed after squash merge: {body}");
        assert_eq!(body["cleaned_worktree"], json!(true));
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::Completed);
        assert!(!wt.exists());
    })
    .await;
}

#[tokio::test]
async fn accept_reports_actionable_conflict_when_deleted_base_branch_leaves_unmerged_changes() {
    within_deadline(async {
        let f = fixture().await;
        let deleted_base = "roger/plan-deleted-unmerged-parent";
        git(&f.repo, &["checkout", "-b", deleted_base]);
        commit_file(&f.repo, "parent.txt", "parent work\n");
        let parent_sha = git(&f.repo, &["rev-parse", "HEAD"]);
        git(&f.repo, &["checkout", "main"]);

        let (task, wt) = f.thread("Child thread with extra commits", None).await;
        git(&wt, &["reset", "--hard", &parent_sha]);
        commit_file(&wt, "child.txt", "unmerged child work\n");
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                base_branch: Some(Some(deleted_base.to_string())),
                ..Default::default()
            },
        );

        git(&f.repo, &["branch", "-D", deleted_base]);

        let (status, body) = f.accept(&task.id, None).await;
        assert_eq!(status, 409, "accept should refuse unmerged changes: {body}");
        let error = body["error"].as_str().unwrap_or("");
        assert!(
            error.contains(deleted_base) && error.contains("main") && error.contains("Close without merging"),
            "unexpected error message: {error}"
        );

        let (close_status, close_body) =
            f.accept(&task.id, Some(json!({ "close_unmerged": true }))).await;
        assert_eq!(close_status, 200, "close_unmerged should succeed: {close_body}");
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::Completed);
    })
    .await;
}
