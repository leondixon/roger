use crate::models::PermissionDecisionReq;
use crate::worker::protocol::{
    CatchUp, HubToWorkerFrame, RemoteTurnDispatch, ReturnReport, WorkerSetRepoPathReq,
    WorkerToHubFrame,
};
use crate::worker::server::{spawn_worker_with_state_for_test, WorkerServerState};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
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
    eventually("the worktree is removed", || worktrees() == 1).await;

    worker.handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}
