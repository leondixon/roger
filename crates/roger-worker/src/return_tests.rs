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
        let mut finished = Vec::new();
        loop {
            match next_frame(&mut socket).await {
                WorkerToHubFrame::TurnRecovered(turn) => finished.push(*turn),
                WorkerToHubFrame::ReturnReport(report) => {
                    assert!(report.finished.is_empty());
                    return (socket, ReturnReport { finished, ..*report });
                }
                other => panic!("only kept results may come before the report, got {other:?}"),
            }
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
        auto_merge_base: false,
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
    assert_eq!(kept_results(&data_dir), 1, "kept until the hub has saved it");
    send(
        &mut socket,
        HubToWorkerFrame::CatchUp(CatchUp {
            accepted: vec!["run_repo".to_string()],
            ..Default::default()
        }),
    )
    .await;
    eventually("the accepted result is dropped", || kept_results(&data_dir) == 0).await;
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

#[tokio::test]
async fn a_cancel_stops_only_the_run_it_names() {
    let root = temp_root("worker-cancel");
    let worker = Worker::start(&root.join("data")).await;
    let (mut socket, _) = worker.connect().await;
    let asks = |f: &WorkerToHubFrame| matches!(f, WorkerToHubFrame::TaskPermissionRequested { .. });
    let ends = |f: &WorkerToHubFrame| matches!(f, WorkerToHubFrame::TaskTurnFinished { .. });
    let cancel = |run_id: &str| HubToWorkerFrame::TaskCancel {
        task_id: "task".to_string(),
        run_id: run_id.to_string(),
        reason: "cancelled".to_string(),
    };
    send(&mut socket, start(dispatch("task", "run_new", "ask permission"))).await;
    frame_where(&mut socket, asks).await;

    send(&mut socket, cancel("run_old")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(worker.state.has_active_task("task").await);
    send(&mut socket, cancel("run_new")).await;
    frame_where(&mut socket, ends).await;

    send(&mut socket, start(dispatch("task", "run_last", "ask permission"))).await;
    frame_where(&mut socket, asks).await;
    let by_run_id = CatchUp {
        cancel: vec!["run_last".to_string()],
        ..Default::default()
    };
    send(&mut socket, HubToWorkerFrame::CatchUp(by_run_id)).await;
    frame_where(&mut socket, ends).await;

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn kept_results_arrive_one_by_one_within_an_older_hubs_limit() {
    let root = temp_root("worker-large");
    let data_dir = root.join("data");
    let outbox = crate::outbox::Outbox::new(&data_dir);
    let large = |run: usize, size: usize| crate::protocol::FinishedTurn {
        task_id: format!("task_{run}"),
        run_id: format!("run_{run}"),
        outcome: "completed".to_string(),
        content: "The reply".to_string(),
        tool_calls: (0..3)
            .map(|i| roger_backend_models::models::ToolCallRecord {
                id: format!("tc_{i}"),
                title: "big".to_string(),
                kind: "execute".to_string(),
                status: "completed".to_string(),
                input: None,
                output: Some("x".repeat(size).into()),
                diff: None,
            })
            .collect(),
        ..Default::default()
    };
    for run in 0..3 {
        outbox.save(&large(run, 2 * 1024 * 1024)).unwrap();
    }
    outbox.save(&large(3, 7 * 1024 * 1024)).unwrap();

    let worker = Worker::start(&data_dir).await;
    let (_socket, report) = worker.connect().await;
    assert_eq!(report.finished.len(), 4);
    assert!(report.finished.iter().all(|turn| turn.content == "The reply"));
    let sizes = |run: &str| -> Vec<usize> {
        let turn = report.finished.iter().find(|turn| turn.run_id == run).unwrap();
        turn.tool_calls
            .iter()
            .map(|call| call.output.as_ref().unwrap().as_str().unwrap().len())
            .collect()
    };
    assert_eq!(sizes("run_0"), [2 * 1024 * 1024; 3]);
    let trimmed = sizes("run_3");
    assert!(trimmed[0] < 200 && trimmed[1] < 200, "{trimmed:?}");
    assert_eq!(trimmed[2], 7 * 1024 * 1024, "the newest output is kept");

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

async fn finish_turn(socket: &mut Socket, task_id: &str, branch: &str, base_sha: &str) {
    let mut turn = dispatch(task_id, &format!("run_{task_id}"), "hello");
    turn.project_id = "proj1".to_string();
    turn.repo_slug = "demo".to_string();
    turn.branch = branch.to_string();
    turn.base_branch = "main".to_string();
    turn.base_sha = base_sha.to_string();
    turn.use_worktree = true;
    send(socket, start(turn)).await;
    frame_where(socket, |f| {
        matches!(f, WorkerToHubFrame::TaskTurnFinished { .. })
    })
    .await;
}

fn checked_out(checkout: &Path, branch: &str) -> Option<PathBuf> {
    let wanted = format!("branch refs/heads/{branch}");
    git(checkout, &["worktree", "list", "--porcelain"])
        .split("\n\n")
        .find(|entry| entry.lines().any(|line| line == wanted))
        .and_then(|entry| entry.lines().next()?.strip_prefix("worktree "))
        .map(PathBuf::from)
}

async fn export(worker: &Worker, task_id: &str) {
    let exported = reqwest::Client::new()
        .post(worker.url(&format!("/tasks/{task_id}/export-bundle")))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert!(exported.status().is_success(), "{}", exported.status());
}

async fn clean_up_merged(socket: &mut Socket, branch: &str) -> Result<(), String> {
    send(
        socket,
        HubToWorkerFrame::WorktreeCleanup {
            req_id: branch.to_string(),
            project_id: "proj1".to_string(),
            branch: branch.to_string(),
            only_if_exported: true,
        },
    )
    .await;
    let WorkerToHubFrame::WorktreeCleanupResponse { ok, error, .. } = frame_where(socket, |f| {
        matches!(f, WorkerToHubFrame::WorktreeCleanupResponse { .. })
    })
    .await
    else {
        unreachable!()
    };
    if ok {
        Ok(())
    } else {
        Err(error.unwrap_or_default())
    }
}

#[tokio::test]
async fn a_merged_worktree_goes_only_when_the_hub_has_all_of_it() {
    let root = temp_root("worker-merged");
    let data_dir = root.join("data");
    let (checkout, base_sha) = checkout_with_commit(&root);
    let worker = Worker::start(&data_dir).await;
    worker.link_checkout("proj1", &checkout).await;
    let (mut socket, _) = worker.connect().await;
    let branches = ["done", "edited", "ahead", "away"].map(|name| format!("roger/{name}"));
    for branch in &branches {
        let task_id = branch.replace("roger/", "task_");
        finish_turn(&mut socket, &task_id, branch, &base_sha).await;
        let worktree = checked_out(&checkout, branch).unwrap();
        std::fs::write(worktree.join("work.txt"), branch).unwrap();
        export(&worker, &task_id).await;
    }
    let [done, edited, ahead, away] = &branches;
    let edited_dir = checked_out(&checkout, edited).unwrap();
    std::fs::write(edited_dir.join("late.txt"), "late").unwrap();
    let ahead_dir = checked_out(&checkout, ahead).unwrap();
    std::fs::write(ahead_dir.join("late.txt"), "late").unwrap();
    git(&ahead_dir, &["add", "-A"]);
    git(
        &ahead_dir,
        &["-c", "user.name=T", "-c", "user.email=t@t", "commit", "-qm", "late"],
    );

    let done_dir = checked_out(&checkout, done).unwrap();
    assert_eq!(clean_up_merged(&mut socket, done).await, Ok(()));
    assert!(!done_dir.exists());
    assert_eq!(git(&checkout, &["branch", "--list", done]).trim(), "");
    assert_eq!(
        clean_up_merged(&mut socket, edited).await,
        Err("uncommitted changes".to_string())
    );
    assert_eq!(
        clean_up_merged(&mut socket, ahead).await,
        Err("commits the hub does not have".to_string())
    );
    assert!(edited_dir.join("late.txt").is_file());
    assert!(ahead_dir.join("late.txt").is_file());

    send(
        &mut socket,
        HubToWorkerFrame::CatchUp(CatchUp {
            remove_if_exported: vec!["task_away".to_string()],
            ..Default::default()
        }),
    )
    .await;
    eventually("the thread merged while away is removed", || {
        checked_out(&checkout, away).is_none()
    })
    .await;

    worker.handle.abort();
    std::fs::remove_file(edited_dir.join("late.txt")).unwrap();
    let worker = Worker::start(&data_dir).await;
    worker.state.retry_merged_removals().await;
    assert!(!edited_dir.exists());
    assert!(ahead_dir.join("late.txt").is_file());

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_new_turn_withdraws_the_removal_and_old_databases_still_open() {
    let root = temp_root("worker-withdrawn");
    let data_dir = root.join("data");
    let (checkout, base_sha) = checkout_with_commit(&root);
    let worker = Worker::start(&data_dir).await;
    worker
        .state
        .db_for_test()
        .with_conn(|conn| {
            conn.execute_batch(
                "ALTER TABLE task_worktrees DROP COLUMN exported_sha;
                 ALTER TABLE task_worktrees DROP COLUMN removal_requested_at;",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    worker.handle.abort();

    let worker = Worker::start(&data_dir).await;
    worker.link_checkout("proj1", &checkout).await;
    let (mut socket, _) = worker.connect().await;
    let branch = "roger/again";
    finish_turn(&mut socket, "task_again", branch, &base_sha).await;
    let worktree = checked_out(&checkout, branch).unwrap();
    std::fs::write(worktree.join("late.txt"), "late").unwrap();
    assert!(clean_up_merged(&mut socket, branch).await.is_err());
    finish_turn(&mut socket, "task_again", branch, &base_sha).await;
    export(&worker, "task_again").await;
    worker.state.retry_merged_removals().await;
    assert!(worktree.join("late.txt").is_file());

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
async fn a_queued_exec_has_newer_files_than_the_build_it_waited_for() {
    let root = temp_root("worker-exec-queue");
    let (checkout, sha) = checkout_with_commit(&root);
    let worker = Worker::start(&root.join("data")).await;
    worker.link_checkout("proj1", &checkout).await;

    let started = root.join("started");
    let build = format!(
        "touch '{}'; sleep 2; touch \"$CARGO_TARGET_DIR/built\"",
        started.display()
    );
    assert_eq!(post_exec(&worker, &exec_req("exec_first", &sha, &build)).await, 202);
    eventually("the first exec builds", || started.exists()).await;
    let newer = "find README.md -newer \"$CARGO_TARGET_DIR/built\"";
    assert_eq!(post_exec(&worker, &exec_req("exec_queued", &sha, newer)).await, 202);
    let status = finished_exec(&worker, "exec_queued").await;
    assert_eq!(status.stdout.trim(), "README.md", "{}", status.output);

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

#[tokio::test]
async fn running_exec_reports_in_telemetry_and_blocks_update_with_409() {
    let root = temp_root("worker-exec-telemetry");
    let (checkout, sha) = checkout_with_commit(&root);
    let exe = root.join("fake-worker");
    std::fs::write(&exe, b"current").unwrap();
    let (addr, handle) = crate::server::spawn_updatable_worker_for_test(
        root.join("data"),
        TOKEN.to_string(),
        false,
        Some(crate::self_update::UpdateTarget {
            exe,
            restart: std::sync::Arc::new(|| {}),
        }),
    )
    .await
    .unwrap();
    let url = |path: &str| format!("http://{addr}/worker{path}");
    let client = reqwest::Client::new();

    let linked = client
        .put(url("/repos/proj1/path"))
        .bearer_auth(TOKEN)
        .json(&WorkerSetRepoPathReq {
            path: checkout.to_string_lossy().to_string(),
        })
        .send()
        .await
        .unwrap();
    assert!(linked.status().is_success());

    let started = root.join("started");
    let script = format!("touch '{}'; sleep 30", started.display());
    let resp = client
        .post(url("/exec"))
        .bearer_auth(TOKEN)
        .json(&exec_req("exec_busy", &sha, &script))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 202);
    eventually("exec started", || started.exists()).await;

    let probe: crate::protocol::WorkerProbeResponse = client
        .get(url("/probe"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(probe.telemetry.running_execs, 1);

    let update_resp = client
        .post(url("/update"))
        .bearer_auth(TOKEN)
        .body("unused")
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), 409);
    let body: serde_json::Value = update_resp.json().await.unwrap();
    assert_eq!(body["error"], "A check is running on this worker.");

    let deleted = client
        .delete(url("/exec/exec_busy"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);

    let probe_after: crate::protocol::WorkerProbeResponse = client
        .get(url("/probe"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(probe_after.telemetry.running_execs, 0);

    handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}
