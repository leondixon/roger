use roger_runtime::{build_slots, locate};
use roger_runtime::process_tree::{self, ProcessSnapshot};
use crate::git_sync;
use crate::protocol::{WorkerExecLane, WorkerExecReq, WorkerExecState, WorkerExecStatus};
use crate::server::WorkerServerState;
use roger_workspace::git_diff::{run_git_with_timeout, slugify_worktree_segment};
use axum::{
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::watch;

const MAX_STDOUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_TAIL_BYTES: usize = 64 * 1024;
const MAX_COLLECT_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_COLLECT_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ID_LEN: usize = 128;
const FINISHED_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_FINISHED: usize = 32;
const GIT_TIMEOUT_SECS: u64 = 120;
const PIPE_DRAIN: Duration = Duration::from_secs(2);

struct Entry {
    status: WorkerExecStatus,
    finished_at: Option<Instant>,
    cancel: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

#[derive(Clone)]
pub struct ExecStore {
    root: PathBuf,
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    repo_turns: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl ExecStore {
    pub fn new(data_dir: &Path) -> Self {
        let root = data_dir.join("exec");
        // why: nothing remembers runs across a restart, so their worktrees would pile up.
        let _ = std::fs::remove_dir_all(root.join("runs"));
        Self {
            root,
            entries: Arc::default(),
            repo_turns: Arc::default(),
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn running_count(&self) -> u32 {
        self.entries()
            .values()
            .filter(|e| e.finished_at.is_none())
            .count() as u32
    }

    pub fn has_running(&self) -> bool {
        self.running_count() > 0
    }

    fn repo_turn(&self, slug: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.repo_turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(slug.to_string())
            .or_default()
            .clone()
    }

    fn sweep(&self) {
        let mut entries = self.entries();
        entries.retain(|_, e| e.finished_at.is_none_or(|at| at.elapsed() < FINISHED_TTL));
        let mut finished: Vec<(Instant, String)> = entries
            .iter()
            .filter_map(|(id, e)| Some((e.finished_at?, id.clone())))
            .collect();
        finished.sort();
        let excess = finished.len().saturating_sub(MAX_FINISHED);
        for (_, id) in finished.into_iter().take(excess) {
            entries.remove(&id);
        }
    }

    pub async fn shutdown(&self) {
        let tasks: Vec<_> = self
            .entries()
            .drain()
            .filter_map(|(_, entry)| {
                let _ = entry.cancel.send(true);
                entry.task
            })
            .collect();
        for task in tasks {
            let _ = task.await;
        }
    }
}

fn valid_name(raw: &str) -> bool {
    raw.len() <= MAX_ID_LEN && git_sync::validate_project_id(raw).is_ok_and(|v| v == raw)
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn accepted() -> Response {
    StatusCode::ACCEPTED.into_response()
}

fn validate(req: &WorkerExecReq) -> Result<(), String> {
    if !valid_name(&req.exec_id) {
        return Err("Invalid exec_id".to_string());
    }
    if !(7..=64).contains(&req.head_sha.len())
        || !req.head_sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Invalid head_sha".to_string());
    }
    for name in req.inputs.keys().chain(&req.collect) {
        if !valid_name(name) {
            return Err(format!("Invalid file name '{name}'"));
        }
    }
    Ok(())
}

struct Run {
    exec_id: String,
    dir: PathBuf,
    checkout: PathBuf,
}

impl Run {
    fn tree(&self) -> PathBuf {
        self.dir.join("tree")
    }

    fn scratch(&self) -> PathBuf {
        self.dir.join("scratch")
    }

    async fn remove(&self, state: &WorkerServerState) {
        let lock = state
            .repo_write_lock(&format!("checkout:{}", self.checkout.display()))
            .await;
        let _writing = lock.lock().await;
        let tree = self.tree().to_string_lossy().to_string();
        if self.tree().exists() {
            let _ = run_git_with_timeout(
                &self.checkout,
                &["worktree", "remove", "--force", &tree],
                GIT_TIMEOUT_SECS,
            )
            .await;
        }
        let _ = tokio::fs::remove_dir_all(&self.dir).await;
        let _ = run_git_with_timeout(&self.checkout, &["worktree", "prune"], GIT_TIMEOUT_SECS).await;
    }

    async fn prepare(
        &self,
        state: &WorkerServerState,
        req: &WorkerExecReq,
    ) -> Result<(), (StatusCode, String)> {
        let internal = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        let scratch = self.scratch();
        tokio::fs::create_dir_all(&scratch).await.map_err(internal)?;
        let lock = state
            .repo_write_lock(&format!("checkout:{}", self.checkout.display()))
            .await;
        let _writing = lock.lock().await;
        if let Some(encoded) = req.bundle_b64.as_deref().filter(|b| !b.is_empty()) {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|e| (StatusCode::BAD_REQUEST, format!("Invalid bundle_b64: {e}")))?;
            let bundle = self.dir.join("commits.bundle");
            tokio::fs::write(&bundle, bytes).await.map_err(internal)?;
            run_git_with_timeout(
                &self.checkout,
                &["bundle", "unbundle", &bundle.to_string_lossy()],
                GIT_TIMEOUT_SECS,
            )
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, format!("Could not read bundle: {e}")))?;
        }
        let commit = format!("{}^{{commit}}", req.head_sha);
        run_git_with_timeout(&self.checkout, &["cat-file", "-e", &commit], GIT_TIMEOUT_SECS)
            .await
            .map_err(|_| {
                (
                    StatusCode::CONFLICT,
                    format!("Commit {} is not on this worker", req.head_sha),
                )
            })?;
        for (name, contents) in &req.inputs {
            tokio::fs::write(scratch.join(name), contents)
                .await
                .map_err(internal)?;
        }
        Ok(())
    }

    /// why: runs share a target folder and cargo trusts file times, so files checked out before
    /// another run's build would count as already built.
    async fn check_out(&self, state: &WorkerServerState, head_sha: &str) -> Result<(), String> {
        let lock = state
            .repo_write_lock(&format!("checkout:{}", self.checkout.display()))
            .await;
        let _writing = lock.lock().await;
        let tree = self.tree().to_string_lossy().to_string();
        run_git_with_timeout(
            &self.checkout,
            &["worktree", "add", "--detach", &tree, head_sha],
            GIT_TIMEOUT_SECS,
        )
        .await
        .map(|_| ())
    }
}

pub async fn start_handler(
    State(state): State<WorkerServerState>,
    Json(req): Json<WorkerExecReq>,
) -> Response {
    if let Err(e) = validate(&req) {
        return error(StatusCode::BAD_REQUEST, e);
    }
    // why: a client that hangs up drops the handler, which must not leave the exec half set up.
    tokio::spawn(start(state, req))
        .await
        .unwrap_or_else(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn start(state: WorkerServerState, req: WorkerExecReq) -> Response {
    let store = state.execs.clone();
    store.sweep();
    let (cancel, cancelled) = watch::channel(false);
    {
        let mut entries = store.entries();
        if entries.contains_key(&req.exec_id) {
            return accepted();
        }
        entries.insert(
            req.exec_id.clone(),
            Entry {
                status: WorkerExecStatus::default(),
                finished_at: None,
                cancel,
                task: None,
            },
        );
    }
    let keys: Vec<&str> = req
        .repo_id
        .as_deref()
        .into_iter()
        .chain(std::iter::once(req.project_id.as_str()))
        .collect();
    let Some(checkout) = state.resolve_checkout_path_for_keys(&keys) else {
        store.entries().remove(&req.exec_id);
        return error(
            StatusCode::CONFLICT,
            "This worker has no checkout of the repository",
        );
    };
    let run = Run {
        exec_id: req.exec_id.clone(),
        dir: store.root.join("runs").join(&req.exec_id),
        checkout,
    };
    state.push_heartbeat_if_connected().await;
    if let Err((status, message)) = run.prepare(&state, &req).await {
        run.remove(&state).await;
        store.entries().remove(&req.exec_id);
        state.push_heartbeat_if_connected().await;
        return error(status, message);
    }
    let exec_id = req.exec_id.clone();
    let task = {
        let state = state.clone();
        async move { execute(state, run, req, cancelled).await }
    };
    let mut entries = store.entries();
    let task = tokio::spawn(task);
    if let Some(entry) = entries.get_mut(&exec_id) {
        entry.task = Some(task);
    }
    accepted()
}

pub async fn status_handler(
    State(state): State<WorkerServerState>,
    AxumPath(exec_id): AxumPath<String>,
) -> Response {
    state.execs.sweep();
    match state.execs.entries().get(&exec_id) {
        Some(entry) => Json(entry.status.clone()).into_response(),
        None => error(StatusCode::NOT_FOUND, "Unknown exec_id"),
    }
}

pub async fn delete_handler(
    State(state): State<WorkerServerState>,
    AxumPath(exec_id): AxumPath<String>,
) -> Response {
    let Some(entry) = state.execs.entries().remove(&exec_id) else {
        return error(StatusCode::NOT_FOUND, "Unknown exec_id");
    };
    let _ = entry.cancel.send(true);
    if let Some(task) = entry.task {
        let _ = task.await;
    }
    state.push_heartbeat_if_connected().await;
    StatusCode::NO_CONTENT.into_response()
}

async fn execute(
    state: WorkerServerState,
    run: Run,
    req: WorkerExecReq,
    mut cancelled: watch::Receiver<bool>,
) {
    let status = match req.lane {
        WorkerExecLane::Metadata => {
            let is_cancelled = *cancelled.borrow() || cancelled.has_changed().is_err();
            if is_cancelled {
                None
            } else {
                let target_dir = run.scratch().join("target");
                match run.check_out(&state, &req.head_sha).await {
                    Ok(()) => run_script(&target_dir, &run, &req, cancelled).await,
                    Err(e) => Some(WorkerExecStatus {
                        state: WorkerExecState::Finished,
                        output: format!("Failed to check out {}: {e}", req.head_sha),
                        ..Default::default()
                    }),
                }
            }
        }
        WorkerExecLane::Heavy => {
            let slug = slugify_worktree_segment(&req.repo_slug, "repo", 40);
            let turn = state.execs.repo_turn(&slug);
            let one_exec = tokio::select! {
                biased;
                // why: a dropped sender means the exec was deleted while it was being set up.
                _ = cancelled.wait_for(|c| *c) => None,
                guard = turn.lock() => Some(guard),
            };
            match one_exec {
                Some(_one_exec) => {
                    let target_dir = state.execs.root.join("targets").join(&slug);
                    match run.check_out(&state, &req.head_sha).await {
                        Ok(()) => run_script(&target_dir, &run, &req, cancelled).await,
                        Err(e) => Some(WorkerExecStatus {
                            state: WorkerExecState::Finished,
                            output: format!("Failed to check out {}: {e}", req.head_sha),
                            ..Default::default()
                        }),
                    }
                }
                None => None,
            }
        }
    };
    run.remove(&state).await;
    if let Some(status) = status {
        if let Some(entry) = state.execs.entries().get_mut(&run.exec_id) {
            entry.status = status;
            entry.finished_at = Some(Instant::now());
        }
    }
    state.push_heartbeat_if_connected().await;
}

fn login_shell() -> (String, &'static [&'static str]) {
    let preferred = std::env::var("SHELL")
        .ok()
        .filter(|s| Path::new(s).is_file());
    let shell = preferred.unwrap_or_else(|| {
        if Path::new("/bin/bash").is_file() {
            "/bin/bash".to_string()
        } else {
            "/bin/sh".to_string()
        }
    });
    let is_sh = Path::new(&shell).file_name().is_some_and(|n| n == "sh");
    (shell, if is_sh { &["-c"] } else { &["-l", "-c"] })
}

fn script_command(run: &Run, script: &str, target_dir: &Path, tag: &str) -> Command {
    let (shell, args) = login_shell();
    let mut cmd = Command::new(shell);
    cmd.args(args)
        .arg(locate::with_tool_path(script))
        .current_dir(run.tree())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env_remove("ROGER_BACKEND_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env(process_tree::CHAT_ID_ENV, tag)
        .env("ROGER_EXEC_SCRATCH", run.scratch())
        .env("CARGO_TARGET_DIR", target_dir);
    cmd.env(locate::TOOL_PATH_ENV, locate::augmented_path_os());
    build_slots::forget_inherited_slot(&mut cmd);
    if let Some(shims) = build_slots::shim_dir() {
        cmd.env(
            "PATH",
            build_slots::path_with_shims(shims, std::env::var_os("PATH")),
        );
    }
    cmd
}

#[derive(Default)]
struct Captured {
    stdout: Vec<u8>,
    tail: Vec<u8>,
}

impl Captured {
    fn push(&mut self, chunk: &[u8], is_stdout: bool) {
        if is_stdout {
            let room = MAX_STDOUT_BYTES.saturating_sub(self.stdout.len());
            self.stdout.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
        self.tail.extend_from_slice(chunk);
        if self.tail.len() > MAX_TAIL_BYTES * 2 {
            self.tail.drain(..self.tail.len() - MAX_TAIL_BYTES);
        }
    }

    fn output(&self) -> String {
        let start = self.tail.len().saturating_sub(MAX_TAIL_BYTES);
        String::from_utf8_lossy(&self.tail[start..]).to_string()
    }
}

async fn collect_pipe(
    pipe: Option<impl AsyncRead + Unpin>,
    into: Arc<Mutex<Captured>>,
    is_stdout: bool,
) {
    let Some(mut pipe) = pipe else { return };
    let mut chunk = [0u8; 8192];
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        into.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(&chunk[..n], is_stdout);
    }
}

async fn kill_tree(child: &mut tokio::process::Child, tag: &str) {
    let mut snapshot = match child.id() {
        Some(pid) => process_tree::snapshot_descendants(&[pid]).await,
        None => ProcessSnapshot::default(),
    };
    snapshot.include_tagged(tag).await;
    // why: the shell goes first, or it runs its next command while its children are stopping.
    let _ = child.start_kill();
    snapshot.terminate().await;
    let _ = tokio::time::timeout(PIPE_DRAIN, child.wait()).await;
}

async fn run_script(
    target_dir: &Path,
    run: &Run,
    req: &WorkerExecReq,
    mut cancelled: watch::Receiver<bool>,
) -> Option<WorkerExecStatus> {
    let tag = format!("exec-{}", run.exec_id);
    let spawned = std::fs::create_dir_all(target_dir)
        .and_then(|()| script_command(run, &req.script, target_dir, &tag).spawn());
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            return Some(WorkerExecStatus {
                state: WorkerExecState::Finished,
                output: format!("Failed to start script: {e}"),
                ..Default::default()
            });
        }
    };
    let captured = Arc::new(Mutex::new(Captured::default()));
    let stdout = tokio::spawn(collect_pipe(child.stdout.take(), captured.clone(), true));
    let stderr = tokio::spawn(collect_pipe(child.stderr.take(), captured.clone(), false));

    let waited = tokio::select! {
        waited = tokio::time::timeout(Duration::from_secs(req.timeout_secs), child.wait()) => Some(waited),
        _ = cancelled.wait_for(|c| *c) => None,
    };
    // why: also after a clean exit, as a background child would outlive the worktree.
    kill_tree(&mut child, &tag).await;
    for mut pipe in [stdout, stderr] {
        if tokio::time::timeout(PIPE_DRAIN, &mut pipe).await.is_err() {
            pipe.abort();
        }
    }

    let (state, exit_code) = match waited? {
        Ok(status) => (
            WorkerExecState::Finished,
            status.ok().and_then(|s| s.code()),
        ),
        Err(_) => (WorkerExecState::TimedOut, None),
    };
    let files = collect_files(&run.scratch(), &req.collect).await;
    let captured = captured.lock().unwrap_or_else(|e| e.into_inner());
    Some(WorkerExecStatus {
        state,
        exit_code,
        stdout: String::from_utf8_lossy(&captured.stdout).to_string(),
        output: captured.output(),
        files,
    })
}

async fn collect_files(scratch: &Path, names: &[String]) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let mut room = MAX_COLLECT_TOTAL_BYTES;
    for name in names {
        let path = scratch.join(name);
        let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(file) = tokio::fs::File::open(&path).await else {
            continue;
        };
        let mut bytes = Vec::new();
        let limit = room.min(MAX_COLLECT_FILE_BYTES);
        if file.take(limit).read_to_end(&mut bytes).await.is_ok() {
            room -= bytes.len() as u64;
            files.insert(name.clone(), String::from_utf8_lossy(&bytes).to_string());
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::WorkerSetRepoPathReq;
    use crate::server::spawn_worker_with_state_for_test;

    const TOKEN: &str = "rgw_exec_lane_test";

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn checkout_with_commit(root: &Path) -> (PathBuf, String) {
        let checkout = root.join("repo");
        std::fs::create_dir_all(&checkout).unwrap();
        git(&checkout, &["init", "-b", "main"]);
        git(&checkout, &["config", "user.email", "test@example.com"]);
        git(&checkout, &["config", "user.name", "Test"]);
        std::fs::write(checkout.join("README.md"), "hello\n").unwrap();
        git(&checkout, &["add", "README.md"]);
        git(&checkout, &["commit", "-m", "initial"]);
        let sha = git(&checkout, &["rev-parse", "HEAD"]);
        (checkout, sha)
    }

    #[tokio::test]
    async fn metadata_lane_bypasses_repo_turn_while_heavy_holds_it() {
        let root = temp_root("worker-exec-lane");
        let (checkout, sha) = checkout_with_commit(&root);
        let (addr, _state, handle) =
            spawn_worker_with_state_for_test(root.join("data"), TOKEN.to_string(), true)
                .await
                .unwrap();
        let client = reqwest::Client::new();
        let url = |path: &str| format!("http://{addr}/worker{path}");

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

        let started_marker = root.join("heavy.started");
        let release_marker = root.join("heavy.release");

        let heavy_req = WorkerExecReq {
            exec_id: "exec_heavy".to_string(),
            project_id: "proj1".to_string(),
            repo_slug: "demo".to_string(),
            head_sha: sha.clone(),
            script: format!(
                ": > '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; echo \"$CARGO_TARGET_DIR\"",
                started_marker.display(),
                release_marker.display(),
            ),
            timeout_secs: 30,
            lane: WorkerExecLane::Heavy,
            ..Default::default()
        };
        let heavy_resp = client
            .post(url("/exec"))
            .bearer_auth(TOKEN)
            .json(&heavy_req)
            .send()
            .await
            .unwrap();
        assert_eq!(heavy_resp.status(), reqwest::StatusCode::ACCEPTED);

        let deadline = Instant::now() + Duration::from_secs(15);
        while !started_marker.exists() {
            assert!(Instant::now() < deadline, "heavy exec never started");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let meta_req = WorkerExecReq {
            exec_id: "exec_meta".to_string(),
            project_id: "proj1".to_string(),
            repo_slug: "demo".to_string(),
            head_sha: sha,
            script: r#"echo "meta-ok"; echo "$CARGO_TARGET_DIR""#.to_string(),
            timeout_secs: 30,
            lane: WorkerExecLane::Metadata,
            ..Default::default()
        };
        let meta_resp = client
            .post(url("/exec"))
            .bearer_auth(TOKEN)
            .json(&meta_req)
            .send()
            .await
            .unwrap();
        assert_eq!(meta_resp.status(), reqwest::StatusCode::ACCEPTED);

        let meta_deadline = Instant::now() + Duration::from_secs(10);
        let meta_status = loop {
            let status: WorkerExecStatus = client
                .get(url("/exec/exec_meta"))
                .bearer_auth(TOKEN)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if status.state != WorkerExecState::Running {
                break status;
            }
            assert!(
                Instant::now() < meta_deadline,
                "metadata exec was blocked by heavy exec"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(meta_status.state, WorkerExecState::Finished);
        assert_eq!(meta_status.exit_code, Some(0), "{}", meta_status.output);
        assert!(meta_status.stdout.contains("meta-ok"), "{}", meta_status.stdout);
        assert!(
            !meta_status.stdout.contains("exec/targets/demo"),
            "metadata lane must not use shared CARGO_TARGET_DIR: {}",
            meta_status.stdout
        );

        let heavy_still_running: WorkerExecStatus = client
            .get(url("/exec/exec_heavy"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(heavy_still_running.state, WorkerExecState::Running);

        std::fs::write(&release_marker, "").unwrap();
        let heavy_deadline = Instant::now() + Duration::from_secs(15);
        let heavy_status = loop {
            let status: WorkerExecStatus = client
                .get(url("/exec/exec_heavy"))
                .bearer_auth(TOKEN)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if status.state != WorkerExecState::Running {
                break status;
            }
            assert!(Instant::now() < heavy_deadline, "heavy exec never finished");
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(heavy_status.state, WorkerExecState::Finished);
        assert_eq!(heavy_status.exit_code, Some(0), "{}", heavy_status.output);
        assert!(
            heavy_status.stdout.contains("exec/targets/demo"),
            "{}",
            heavy_status.stdout
        );

        handle.abort();
        let _ = std::fs::remove_dir_all(&root);
    }
}
