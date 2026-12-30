use roger_backend_models::models::PermissionDecisionReq;
use crate::protocol::{
    CatchUp, HubToWorkerFrame, RemoteTurnDispatch, ReturnReport, WorkerExecReq, WorkerExecState,
    WorkerExecStatus, WorkerSetRepoPathReq, WorkerToHubFrame,
};
use crate::server::{spawn_worker_with_state_for_test, WorkerServerState};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "rgw_return_test";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Worker {
    addr: SocketAddr,
    state: WorkerServerState,
    handle: tokio::task::JoinHandle<()>,
}

impl Worker {
    async fn start(data_dir: &Path) -> Self {
        let (addr, state, handle) =
            spawn_worker_with_state_for_test(data_dir.to_path_buf(), TOKEN.to_string(), true)
                .await
                .unwrap();
        Self {
            addr,
            state,
            handle,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}/worker{path}", self.addr)
    }

    async fn connect(&self) -> (Socket, ReturnReport) {
        let mut req = format!("ws://{}/worker/session", self.addr)
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {TOKEN}").parse().unwrap(),
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        match next_frame(&mut socket).await {
            WorkerToHubFrame::ReturnReport(report) => (socket, *report),
            other => panic!("the report must come first, got {other:?}"),
        }
    }

    async fn link_checkout(&self, repo_id: &str, checkout: &Path) {
        let linked = reqwest::Client::new()
            .put(self.url(&format!("/repos/{repo_id}/path")))
            .bearer_auth(TOKEN)
            .json(&WorkerSetRepoPathReq {
                path: checkout.to_string_lossy().to_string(),
            })
            .send()
            .await
            .unwrap();
        assert!(linked.status().is_success());
    }
}

async fn next_frame(socket: &mut Socket) -> WorkerToHubFrame {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = socket.next().await.expect("socket open").expect("ws frame");
            if let Message::Text(text) = message {
                return serde_json::from_str(&text).unwrap();
            }
        }
    })
    .await
    .expect("timed out waiting for a frame")
}

async fn frame_where(
    socket: &mut Socket,
    wanted: impl Fn(&WorkerToHubFrame) -> bool,
) -> WorkerToHubFrame {
    loop {
        let frame = next_frame(socket).await;
        if wanted(&frame) {
            return frame;
        }
    }
}

async fn send(socket: &mut Socket, frame: HubToWorkerFrame) {
    let text = serde_json::to_string(&frame).unwrap();
    socket.send(Message::Text(text.into())).await.unwrap();
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..600 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting until {what}");
}

fn kept_results(data_dir: &Path) -> usize {
    std::fs::read_dir(data_dir.join("outbox")).map_or(0, |dir| dir.count())
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("roger-{name}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("data")).unwrap();
    root
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn checkout_with_commit(root: &Path) -> (PathBuf, String) {
    let checkout = root.join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    git(&checkout, &["init", "-b", "main"]);
    std::fs::write(checkout.join("README.md"), "hello\n").unwrap();
    git(&checkout, &["add", "-A"]);
    git(&checkout, &["commit", "-m", "init"]);
    let sha = git(&checkout, &["rev-parse", "HEAD"]);
    (checkout, sha)
}

fn dispatch(task_id: &str, run_id: &str, prompt: &str) -> RemoteTurnDispatch {
    RemoteTurnDispatch {
        task_id: task_id.to_string(),
        run_id: run_id.to_string(),
        project_id: String::new(),
        repo_id: None,
        extra_repos: Vec::new(),
        repo_slug: String::new(),
        branch: String::new(),
        base_branch: String::new(),
        base_sha: String::new(),
        branch_sha: None,
        unmerged: Vec::new(),
        use_worktree: false,
        agent_id: "mock".to_string(),
        model: None,
        effort: None,
        prompt: prompt.to_string(),
        context_block: String::new(),
        session_token: format!("tok-{run_id}"),
        acp_session_id: None,
        env_overrides: HashMap::new(),
        skip_permission_prompts: false,
        may_pause: false,
        recap: None,
    }
}

fn start(dispatch: RemoteTurnDispatch) -> HubToWorkerFrame {
    HubToWorkerFrame::TaskStartTurn {
        req_id: "req".to_string(),
        dispatch,
    }
}

#[tokio::test]
async fn a_turn_that_ends_while_the_hub_is_away_is_reported_until_accepted() {
    let root = temp_root("worker-outbox");
    let data_dir = root.join("data");
    let worker = Worker::start(&data_dir).await;

    let (mut socket, report) = worker.connect().await;
    assert!(report.running.is_empty() && report.finished.is_empty());
    send(&mut socket, start(dispatch("task_away", "run_1", "ask permission"))).await;
    frame_where(&mut socket, |f| {
        matches!(f, WorkerToHubFrame::TaskPermissionRequested { .. })
    })
    .await;
    drop(socket);

    let (mut socket, report) = worker.connect().await;
    assert_eq!(report.running.len(), 1);
    assert_eq!(report.running[0].run_id, "run_1");
    let WorkerToHubFrame::TaskPermissionRequested { request_id, .. } =
        frame_where(&mut socket, |f| {
            matches!(f, WorkerToHubFrame::TaskPermissionRequested { .. })
        })
        .await
    else {
        unreachable!()
    };
    socket.close(None).await.unwrap();
    drop(socket);

    worker
        .state
        .acp_manager
        .resolve_permission(
            &request_id,
            PermissionDecisionReq {
                outcome: "selected".to_string(),
                option_id: Some("allow_once".to_string()),
            },
        )
        .await
        .unwrap();
    eventually("the result is kept", || kept_results(&data_dir) == 1).await;
    worker.handle.abort();

    let worker = Worker::start(&data_dir).await;
    let (mut socket, report) = worker.connect().await;
    assert!(report.running.is_empty());
    assert_eq!(report.worktrees, vec!["task_away".to_string()]);
    let turn = &report.finished[0];
    assert_eq!((turn.run_id.as_str(), turn.outcome.as_str()), ("run_1", "completed"));
    assert!(turn.content.contains("Mock ACP"), "{}", turn.content);
    assert!(!turn.thought.is_empty() && !turn.tool_calls.is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::read_dir(data_dir.join("outbox"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    send(
        &mut socket,
        HubToWorkerFrame::CatchUp(CatchUp {
            accepted: vec!["run_1".to_string()],
            ..Default::default()
        }),
    )
    .await;
    eventually("the accepted result is dropped", || kept_results(&data_dir) == 0).await;
    drop(socket);
    let (_socket, report) = worker.connect().await;
    assert!(report.finished.is_empty());

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn catch_up_stops_turns_and_removes_task_worktrees_after_a_restart() {
    let root = temp_root("worker-catch-up");
    let data_dir = root.join("data");
    let (checkout, base_sha) = checkout_with_commit(&root);
    let worker = Worker::start(&data_dir).await;
    worker.link_checkout("proj1", &checkout).await;

    let (mut socket, _) = worker.connect().await;
    let mut in_repo = dispatch("task_repo", "run_repo", "hello");
    in_repo.project_id = "proj1".to_string();
    in_repo.repo_slug = "demo".to_string();
    in_repo.branch = "roger/catch-up".to_string();
    in_repo.base_branch = "main".to_string();
    in_repo.base_sha = base_sha;
    in_repo.use_worktree = true;
    send(&mut socket, start(in_repo)).await;
    frame_where(&mut socket, |f| {
        matches!(f, WorkerToHubFrame::TaskTurnFinished { .. })
    })
    .await;
    let waiting = tokio::spawn(async move {
        loop {
            socket.next().await;
        }
    });
    eventually("the delivered result is dropped", || kept_results(&data_dir) == 0).await;
    waiting.abort();
    worker.handle.abort();

    let worker = Worker::start(&data_dir).await;
    let (mut socket, report) = worker.connect().await;
    assert_eq!(report.worktrees, vec!["task_repo".to_string()]);
    let worktrees = || git(&checkout, &["worktree", "list"]).lines().count();
    assert_eq!(worktrees(), 2);

    send(&mut socket, start(dispatch("task_busy", "run_busy", "ask permission"))).await;
    frame_where(&mut socket, |f| {
        matches!(f, WorkerToHubFrame::TaskPermissionRequested { .. })
    })
    .await;
    send(
        &mut socket,
        HubToWorkerFrame::CatchUp(CatchUp {
            cancel: vec!["task_busy".to_string()],
            remove_worktrees: vec!["task_repo".to_string()],
            ..Default::default()
        }),
    )
    .await;
    let WorkerToHubFrame::TaskTurnFinished { outcome, .. } = frame_where(&mut socket, |f| {
        matches!(f, WorkerToHubFrame::TaskTurnFinished { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(outcome, "cancelled");
    let registered = checkout.join(".git/worktrees");
    eventually("the worktree is removed", || !registered.exists()).await;
    assert_eq!(worktrees(), 1);

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

fn exec_req(exec_id: &str, head_sha: &str, script: &str) -> WorkerExecReq {
    WorkerExecReq {
        exec_id: exec_id.to_string(),
        project_id: "proj1".to_string(),
        repo_slug: "demo".to_string(),
        head_sha: head_sha.to_string(),
        script: script.to_string(),
        timeout_secs: 60,
        ..Default::default()
    }
}

async fn post_exec(worker: &Worker, req: &WorkerExecReq) -> reqwest::StatusCode {
    reqwest::Client::new()
        .post(worker.url("/exec"))
        .bearer_auth(TOKEN)
        .json(req)
        .send()
        .await
        .unwrap()
        .status()
}

async fn finished_exec(worker: &Worker, exec_id: &str) -> WorkerExecStatus {
    for _ in 0..600 {
        let status: WorkerExecStatus = reqwest::Client::new()
            .get(worker.url(&format!("/exec/{exec_id}")))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if status.state != WorkerExecState::Running {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("exec {exec_id} never finished");
}

#[tokio::test]
async fn exec_runs_a_script_at_a_commit_and_collects_files() {
    let root = temp_root("worker-exec");
    let (checkout, sha) = checkout_with_commit(&root);
    let worker = Worker::start(&root.join("data")).await;
    worker.link_checkout("proj1", &checkout).await;

    let mut req = exec_req(
        "exec_ok",
        &sha,
        r#"cat README.md "$ROGER_EXEC_SCRATCH/in.txt" > "$ROGER_EXEC_SCRATCH/out.txt"
           echo to-stdout; echo to-stderr >&2; echo "$CARGO_TARGET_DIR"; exit 3"#,
    );
    req.inputs = BTreeMap::from([("in.txt".to_string(), "given\n".to_string())]);
    req.collect = vec!["out.txt".to_string(), "never-written".to_string()];
    assert_eq!(post_exec(&worker, &req).await, 202);
    assert_eq!(post_exec(&worker, &req).await, 202);
    let status = finished_exec(&worker, "exec_ok").await;
    assert_eq!(status.state, WorkerExecState::Finished);
    assert_eq!(status.exit_code, Some(3), "{}", status.output);
    assert!(status.stdout.contains("to-stdout") && !status.stdout.contains("to-stderr"));
    assert!(status.stdout.contains("exec/targets/demo"), "{}", status.stdout);
    assert!(status.output.contains("to-stderr"));
    assert_eq!(
        status.files,
        BTreeMap::from([("out.txt".to_string(), "hello\ngiven\n".to_string())])
    );
    assert_eq!(git(&checkout, &["worktree", "list"]).lines().count(), 1);

    let mut slow = exec_req("exec_slow", &sha, "echo started; sleep 30 & sleep 30");
    slow.timeout_secs = 1;
    assert_eq!(post_exec(&worker, &slow).await, 202);
    let status = finished_exec(&worker, "exec_slow").await;
    assert_eq!(status.state, WorkerExecState::TimedOut);
    assert_eq!(status.exit_code, None);
    assert!(status.output.contains("started"), "{}", status.output);

    let client = reqwest::Client::new();
    let pid_file = root.join("child.pid");
    let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
    assert_eq!(
        post_exec(&worker, &exec_req("exec_del", &sha, &script)).await,
        202
    );
    eventually("the script starts a child", || {
        std::fs::read_to_string(&pid_file).is_ok_and(|pid| pid.ends_with('\n'))
    })
    .await;
    let url = worker.url("/exec/exec_del");
    let deleted = client.delete(&url).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(deleted.status(), 204);
    let gone = client.get(&url).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(gone.status(), 404);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let alive = std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .output()
        .unwrap();
    assert!(!alive.status.success(), "the child outlived its exec");
    assert_eq!(git(&checkout, &["worktree", "list"]).lines().count(), 1);

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn exec_fetches_bundled_commits_and_rejects_bad_requests() {
    let root = temp_root("worker-exec-bad");
    let (checkout, sha) = checkout_with_commit(&root);
    let worker = Worker::start(&root.join("data")).await;
    worker.link_checkout("proj1", &checkout).await;

    let other = root.join("other");
    git(&root, &["clone", &checkout.to_string_lossy(), "other"]);
    std::fs::write(other.join("new.txt"), "from the hub\n").unwrap();
    git(&other, &["add", "-A"]);
    git(&other, &["commit", "-m", "new"]);
    let new_sha = git(&other, &["rev-parse", "HEAD"]);
    git(&other, &["bundle", "create", "new.bundle", &format!("{sha}..main")]);

    let mut req = exec_req("exec_bundle", &new_sha, "cat new.txt");
    assert_eq!(post_exec(&worker, &req).await, 409);
    let bundle = std::fs::read(other.join("new.bundle")).unwrap();
    req.bundle_b64 = Some(base64::engine::general_purpose::STANDARD.encode(bundle));
    assert_eq!(post_exec(&worker, &req).await, 202);
    assert_eq!(
        finished_exec(&worker, "exec_bundle").await.stdout,
        "from the hub\n"
    );

    for bad_id in ["..", "a/b", ""] {
        assert_eq!(post_exec(&worker, &exec_req(bad_id, &sha, "true")).await, 400);
    }
    let mut escaping = exec_req("exec_escape", &sha, "true");
    escaping.inputs = BTreeMap::from([("../x".to_string(), String::new())]);
    assert_eq!(post_exec(&worker, &escaping).await, 400);
    escaping.inputs.clear();
    escaping.collect = vec!["/etc/hosts".to_string()];
    assert_eq!(post_exec(&worker, &escaping).await, 400);
    assert_eq!(
        post_exec(&worker, &exec_req("exec_ref", "--help", "true")).await,
        400
    );
    let mut elsewhere = exec_req("exec_none", &sha, "true");
    elsewhere.project_id = "unknown".to_string();
    assert_eq!(post_exec(&worker, &elsewhere).await, 409);

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}
