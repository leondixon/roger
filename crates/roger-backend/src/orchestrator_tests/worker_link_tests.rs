use crate::app::ServerState;
use crate::coordination::orchestrator::restart_resume::claim_interrupted_threads;
use crate::coordination::orchestrator::store::{self, RemoteRunState, UpdateOrchTaskParams};
use crate::coordination::orchestrator::types::{OrchTask, OrchTaskStatus};
use crate::coordination::orchestrator::runner;
use crate::db::Database;
use crate::integrations::external::ExternalIntegrations;
use crate::models::{ApprovalDecisionReq, CreateProjectReq, UpsertAgentReq};
use crate::runtime::agent_registry::AgentRegistry;
use crate::worker::protocol::{WorkerNodeStatus, WorkerPairReq};
use crate::worker::server::{spawn_worker_with_state_for_test, WorkerServerState};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::watch;

const AGENT: &str = "link-agent";
const TOKEN: &str = "rgw_link_test";

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

async fn until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !check() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// why: a cut must look like a lost network to both real ends.
struct Link {
    url: String,
    up: watch::Sender<bool>,
}

impl Link {
    async fn to(worker: std::net::SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (up, state) = watch::channel(true);
        tokio::spawn(async move {
            while let Ok((mut near, _)) = listener.accept().await {
                let mut state = state.clone();
                tokio::spawn(async move {
                    if !*state.borrow() {
                        return;
                    }
                    let mut far = TcpStream::connect(worker).await.unwrap();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                        _ = state.wait_for(|up| !up) => {}
                    }
                    // why: an agent started just then can inherit a socket, so dropping it cuts nothing.
                    let _ = near.shutdown().await;
                    let _ = far.shutdown().await;
                });
            }
        });
        Self { url, up }
    }
}

/// why: its own runtime, so a test can kill the hub part way like a crash does.
struct Hub {
    runtime: Option<Runtime>,
    state: ServerState,
}

impl Hub {
    fn open(dir: &Path, external: &ExternalIntegrations) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let guard = runtime.enter();
        let db = Database::open(dir).unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.linear_api_key = "lin_test_key".into();
        db.save_settings(&settings).unwrap();
        let agents = AgentRegistry::open(dir).unwrap();
        let mut state = ServerState::new_with_data_dir(db, agents, dir.to_path_buf(), 0);
        state.hub_identity.hub = true;
        state.external = external.clone();
        state.bind_ports();
        drop(guard);
        Self {
            runtime: Some(runtime),
            state,
        }
    }

    async fn run<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static) -> T {
        self.runtime.as_ref().unwrap().spawn(work).await.unwrap()
    }

    fn crash(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.crash();
    }
}

struct Rig {
    base: PathBuf,
    link: Link,
    hub: Hub,
    worker: WorkerServerState,
    worker_task: tokio::task::JoinHandle<()>,
    external: ExternalIntegrations,
    node_id: String,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.worker_task.abort();
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Rig {
    async fn new() -> Self {
        let base = std::env::temp_dir().join(format!("roger-link-{}", uuid::Uuid::new_v4()));
        for dir in ["hub", "worker", "control"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let base = base.canonicalize().unwrap();
        let agent = base.join("agent.py");
        write_script(&agent, include_str!("worker_link_agent.py"));

        let (addr, worker, worker_task) =
            spawn_worker_with_state_for_test(base.join("worker"), TOKEN.into(), false)
                .await
                .unwrap();
        worker
            .agents
            .upsert(UpsertAgentReq {
                id: AGENT.into(),
                name: "Link agent".into(),
                description: String::new(),
                transport: "acp".into(),
                command: agent.to_string_lossy().into(),
                args: vec![],
                env: HashMap::from([(
                    "CONTROL_DIR".to_string(),
                    base.join("control").to_string_lossy().to_string(),
                )]),
                default_model: "default".into(),
                enabled: true,
            })
            .unwrap();

        let link = Link::to(addr).await;
        let (external, _) = crate::integrations::external::test_stub::spawn_external_api_stub().await;
        let hub = Hub::open(&base.join("hub"), &external);
        let (state, url) = (hub.state.app.clone(), link.url.clone());
        let node = hub
            .run(async move {
                let req = WorkerPairReq {
                    name: "Mini".into(),
                    tailscale_url: url,
                    pairing_token: TOKEN.into(),
                    auto_sync_configs: false,
                    routing_priority: None,
                    max_slots_override: None,
                    projects_root: None,
                    no_project_work: None,
                };
                state.workers.pair_node(&state, req).await.unwrap()
            })
            .await;
        let rig = Self {
            base,
            link,
            hub,
            worker,
            worker_task,
            external,
            node_id: node.id.clone(),
        };
        rig.until_online(Some(&node.created_at)).await;
        rig
    }

    /// why: pairing already marks the worker online, before the connection is open.
    async fn until_online(&self, seen_before: Option<&str>) {
        let (state, id) = (self.hub.state.app.clone(), self.node_id.clone());
        self.hub
            .run(async move { state.workers.ensure_connection(state.clone(), id).await })
            .await;
        until("the worker to be online", || {
            let node = self.hub.state.db.get_worker_node(&self.node_id).unwrap().unwrap();
            node.status == WorkerNodeStatus::Online
                && !node.capabilities.agents.is_empty()
                && node.last_seen_at.as_deref() != seen_before
        })
        .await;
    }

    async fn cut(&self) {
        self.link.up.send_replace(false);
        until("the worker to be offline", || {
            let node = self.hub.state.db.get_worker_node(&self.node_id).unwrap().unwrap();
            node.status == WorkerNodeStatus::Offline
        })
        .await;
    }

    async fn restart_hub(&mut self) {
        self.hub.crash();
        let node = self.hub.state.db.get_worker_node(&self.node_id).unwrap().unwrap();
        self.hub = Hub::open(&self.base.join("hub"), &self.external);
        let state = self.hub.state.app.clone();
        self.hub
            .run(async move { claim_interrupted_threads(&state, &[], &[]).await })
            .await;
        self.until_online(node.last_seen_at.as_deref()).await;
    }

    async fn start(&self, project_id: Option<String>) -> String {
        let task = store::create_task(
            &self.hub.state.db,
            store::CreateOrchTaskParams {
                title: "Remote work".into(),
                goal: "Work".into(),
                project_id,
                agent_id: AGENT.into(),
                model: "default".into(),
                requested_node_id: Some(self.node_id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &self.hub.state.db,
            &task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some(self.node_id.clone())),
                ..Default::default()
            },
        )
        .unwrap();
        self.turn(&task.id).await;
        task.id
    }

    async fn turn(&self, id: &str) {
        let _ = std::fs::remove_file(self.control("started"));
        let (state, task_id) = (self.hub.state.app.clone(), id.to_string());
        self.hub
            .run(async move { runner::spawn_task_turn(state, task_id, "Go".into()).await })
            .await
            .unwrap();
        self.until_file("started").await;
    }

    fn control(&self, name: &str) -> PathBuf {
        self.base.join("control").join(name)
    }

    fn step(&self, n: u32, step: &Value) {
        let path = self.control(&format!("{n}.step"));
        std::fs::write(path.with_extension("tmp"), step.to_string()).unwrap();
        std::fs::rename(path.with_extension("tmp"), path).unwrap();
    }

    async fn until_file(&self, name: &str) -> Value {
        let path = self.control(name);
        until(name, || path.exists()).await;
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    fn comment(&self, n: u32) {
        self.step(
            n,
            &json!({"do": "call", "server": "/mcp/integrations", "tool": "linear_comment",
                    "args": {"issue_id": "ENG-101", "body": "From the worker"}}),
        );
    }

    fn list_issues(&self, n: u32) {
        self.step(
            n,
            &json!({"do": "call", "server": "/mcp/integrations", "tool": "linear_list", "args": {}}),
        );
    }

    async fn approvals(&self) -> Vec<String> {
        let pending = self.hub.state.approval_gate.list_pending().await;
        pending.into_iter().map(|p| p.id).collect()
    }

    async fn until_approvals(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let pending = self.approvals().await;
            if pending.len() == count {
                return pending;
            }
            assert!(Instant::now() < deadline, "{} approvals, not {count}", pending.len());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn comments_sent(&self) -> usize {
        let settings = self.hub.state.db.get_settings().unwrap();
        let issue = self.external.get_linear_issue("ENG-101", &settings).await.unwrap();
        serde_json::to_string(&issue).unwrap().matches("From the worker").count()
    }

    fn task(&self, id: &str) -> OrchTask {
        store::get_task(&self.hub.state.db, id).unwrap().unwrap()
    }

    /// why: a real stop also kills this machine's processes for the thread, the worker's included.
    fn pause(&self, id: &str) {
        let paused = UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            ..Default::default()
        };
        store::update_task(&self.hub.state.db, id, paused).unwrap();
    }

    fn replies(&self, id: &str) -> Vec<String> {
        store::list_task_messages(&self.hub.state.db, id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "assistant")
            .map(|m| m.content)
            .collect()
    }

    fn run_state(&self, id: &str) -> RemoteRunState {
        self.hub
            .state
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT run_id FROM orch_remote_runs WHERE task_id = ?1 ORDER BY started_at DESC",
                    [id],
                    |row| row.get::<_, String>(0),
                )
                .map_err(|e| e.to_string())
            })
            .and_then(|run| store::get_remote_run(&self.hub.state.db, id, &run))
            .unwrap()
            .unwrap()
            .state
    }

    fn kept_results(&self) -> usize {
        std::fs::read_dir(self.base.join("worker/outbox")).map_or(0, Iterator::count)
    }

    async fn until_settled(&self, id: &str) {
        until("the thread to settle", || {
            self.run_state(id) == RemoteRunState::Settled
                && !matches!(
                    self.task(id).status,
                    OrchTaskStatus::Running | OrchTaskStatus::Queued
                )
        })
        .await;
    }
}

#[tokio::test]
async fn a_thread_stopped_while_its_worker_was_away_stops_on_return() {
    let rig = Rig::new().await;
    let id = rig.start(None).await;
    rig.cut().await;
    rig.pause(&id);
    assert!(rig.worker.has_active_task(&id).await);

    rig.link.up.send_replace(true);
    rig.until_file("cancelled").await;
    assert_eq!(rig.task(&id).status, OrchTaskStatus::Paused);
}

#[tokio::test]
async fn an_agent_keeps_its_tools_after_the_hub_restarts() {
    let mut rig = Rig::new().await;
    let id = rig.start(None).await;
    rig.list_issues(1);
    assert_eq!(rig.until_file("1.out").await["status"], 200);

    rig.restart_hub().await;
    until("the turn to carry on", || rig.task(&id).status == OrchTaskStatus::Running).await;
    rig.list_issues(2);
    let answer = rig.until_file("2.out").await;
    assert_eq!(answer["status"], 200, "{answer}");

    for entry in std::fs::read_dir(rig.base.join("hub")).unwrap().flatten() {
        let bytes = std::fs::read(entry.path()).unwrap_or_default();
        let plain = bytes.windows(5).any(|w| w == b"clks_");
        assert!(!plain, "{} holds a session token", entry.path().display());
    }
    rig.step(3, &json!({"do": "say", "text": "Done"}));
    rig.step(4, &json!({"do": "end"}));
    rig.until_settled(&id).await;
    assert_eq!(rig.replies(&id), ["Done"]);
}

#[tokio::test]
async fn a_stopped_threads_token_is_not_restored() {
    let mut rig = Rig::new().await;
    let id = rig.start(None).await;
    rig.restart_hub().await;
    until("the turn to carry on", || rig.task(&id).status == OrchTaskStatus::Running).await;
    rig.pause(&id);
    rig.list_issues(1);
    assert_eq!(rig.until_file("1.out").await["status"], 401);
}

#[tokio::test]
async fn an_approval_given_after_five_minutes_is_sent_once() {
    let rig = Rig::new().await;
    rig.start(None).await;
    rig.comment(1);
    let pending = rig.until_approvals(1).await;

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(20 * 60)).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!rig.control("1.out").exists(), "the call gave up while the card was open");

    let approve = ApprovalDecisionReq {
        decision: "approve".into(),
        edited_payload: None,
        reason: None,
    };
    rig.hub.state.approval_gate.resolve(&pending[0], approve).await.unwrap();
    let answer = rig.until_file("1.out").await;
    assert_eq!(answer["status"], 200, "{answer}");
    assert!(answer["body"].as_str().unwrap().contains("approved"), "{answer}");
    assert_eq!(rig.comments_sent().await, 1);
}

#[tokio::test]
async fn a_call_the_agent_gave_up_on_closes_its_card() {
    let rig = Rig::new().await;
    rig.start(None).await;
    rig.comment(1);
    rig.until_approvals(1).await;
    std::fs::write(rig.control("1.drop"), "").unwrap();
    rig.until_approvals(0).await;
    assert_eq!(rig.comments_sent().await, 0);
}

#[tokio::test]
async fn a_lost_connection_closes_the_cards_of_calls_it_failed() {
    let rig = Rig::new().await;
    rig.start(None).await;
    rig.comment(1);
    rig.until_approvals(1).await;
    rig.cut().await;
    assert_eq!(rig.until_file("1.out").await["status"], 502);
    rig.until_approvals(0).await;
    assert_eq!(rig.comments_sent().await, 0);
}

/// why: the push to origin hangs, which holds the hub between the finished turn and its end.
fn project_with_slow_push(rig: &Rig) -> String {
    let (origin, repo) = (rig.base.join("origin.git"), rig.base.join("repo"));
    std::fs::create_dir_all(&origin).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    git(&origin, &["init", "-q", "--bare", "--initial-branch=main"]);
    git(&repo, &["init", "-q", "--initial-branch=main"]);
    std::fs::write(repo.join("readme.md"), "hello\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&repo, &["push", "-q", "-u", "origin", "main"]);
    write_script(
        &origin.join("hooks/pre-receive"),
        &format!(
            "#!/bin/sh\ntouch '{0}/pushing'\nwhile [ ! -e '{0}/let-push' ]; do sleep 0.05; done\n",
            rig.base.join("control").display()
        ),
    );
    rig.hub
        .state
        .db
        .create_project(CreateProjectReq {
            name: "Orchard".into(),
            path: Some(repo.to_string_lossy().into()),
            default_use_worktree: Some(true),
            ..Default::default()
        })
        .unwrap()
        .id
}

#[tokio::test]
async fn a_hub_crash_while_finishing_neither_loses_nor_repeats_the_reply() {
    let mut rig = Rig::new().await;
    let project = project_with_slow_push(&rig);
    let id = rig.start(Some(project)).await;
    rig.step(1, &json!({"do": "say", "text": "All of the answer"}));
    rig.step(2, &json!({"do": "end"}));
    until("the push to start", || rig.control("pushing").exists()).await;
    until("the reply to be saved", || rig.replies(&id) == ["All of the answer"]).await;
    assert_eq!(rig.run_state(&id), RemoteRunState::Waiting);
    assert_eq!(rig.kept_results(), 1);
    assert_eq!(rig.hub.state.workers.results_being_saved(), 1);

    rig.hub.crash();
    std::fs::write(rig.control("let-push"), "").unwrap();
    rig.restart_hub().await;
    rig.until_settled(&id).await;
    assert_eq!(rig.replies(&id), ["All of the answer"]);
    until("the worker to drop its copy", || rig.kept_results() == 0).await;
}

#[tokio::test]
async fn a_large_file_reaches_the_hub_without_dropping_the_worker() {
    let rig = Rig::new().await;
    let id = rig.start(None).await;
    let home = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("link-{}.png", uuid::Uuid::new_v4()));
    std::fs::write(&home, vec![7u8; 13 * 1024 * 1024]).unwrap();
    let home = home.canonicalize().unwrap();
    rig.step(
        1,
        &json!({"do": "call", "server": "/mcp/orchestrator", "tool": "task_publish_artifact",
                "args": {"task_id": id, "kind": "image", "title": "Large", "path": home}}),
    );
    let answer = rig.until_file("1.out").await;
    let _ = std::fs::remove_file(&home);
    assert_eq!(answer["status"], 200, "{answer}");
    assert!(!answer["body"].as_str().unwrap().contains("\"isError\":true"), "{answer}");
    assert_eq!(store::list_artifacts(&rig.hub.state.db, Some(&id)).unwrap().len(), 1);
    assert_eq!(rig.task(&id).status, OrchTaskStatus::Running);
}

#[tokio::test]
async fn a_result_too_large_for_one_frame_still_comes_back() {
    let rig = Rig::new().await;
    let id = rig.start(None).await;
    rig.cut().await;
    rig.step(1, &json!({"do": "work", "count": 20, "size": 4 * 1024 * 1024}));
    rig.step(2, &json!({"do": "say", "text": "The reply"}));
    rig.step(3, &json!({"do": "end"}));
    until("the worker to keep the result", || rig.kept_results() == 1).await;

    rig.link.up.send_replace(true);
    rig.until_settled(&id).await;
    assert_eq!(rig.replies(&id).last().map(String::as_str), Some("The reply"));
}
