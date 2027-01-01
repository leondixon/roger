use super::checkout_queue::{resolve_task_repo, resolve_task_repo_name};
use super::nodes::{slugify_branch_hint, RemoteExecGuard};
use super::types::OrchTask;
use crate::state::AppState;
use crate::worker::protocol::{WorkerExecReq, WorkerExecState, WorkerExecStatus};
use base64::Engine;
use roger_backend_models::worker_types::{WorkerNodeRecord, WorkerNodeStatus};
use reqwest::StatusCode;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;

const POLL: Duration = Duration::from_millis(500);
const RETRY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// why: a sleeping or roaming machine drops off for a while without losing its run.
const LOST_AFTER: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 90 });
const START_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct Job {
    pub project_id: String,
    pub repo_id: Option<String>,
    pub repo_slug: String,
    pub preferred_node: Option<String>,
    pub repo_dir: PathBuf,
    pub head_sha: String,
    pub base_sha: Option<String>,
    pub script: String,
    pub timeout: Duration,
    pub collect: Vec<String>,
}

impl Job {
    pub(super) fn new(
        state: &AppState,
        task: &OrchTask,
        repo_dir: &Path,
        head_sha: String,
        script: String,
        timeout: Duration,
    ) -> Self {
        let project_id = task.project_id.clone().unwrap_or_default();
        let project = state.db.get_project(&project_id).ok().flatten();
        let repo_id = project
            .as_ref()
            .and_then(|p| resolve_task_repo(p, task.repo_id.as_deref()))
            .map(|r| r.repo_id.clone())
            .or_else(|| task.repo_id.clone());
        let repo_slug = project
            .as_ref()
            .map(|p| slugify_branch_hint(resolve_task_repo_name(p, task.repo_id.as_deref())))
            .unwrap_or_default();
        Self {
            project_id,
            repo_id,
            repo_slug,
            preferred_node: task.node_id.clone(),
            repo_dir: repo_dir.to_path_buf(),
            head_sha,
            base_sha: None,
            script,
            timeout,
            collect: Vec::new(),
        }
    }
}

pub(super) fn hub_runs_no_project_work(state: &AppState) -> bool {
    state
        .db
        .get_settings()
        .is_ok_and(|settings| settings.local_no_project_work)
}

#[derive(Clone)]
struct Worker {
    name: String,
    url: String,
    token: String,
    client: reqwest::Client,
}

impl Worker {
    fn open(state: &AppState, node: &WorkerNodeRecord) -> Result<Self, String> {
        let token = state
            .mcp
            .secrets()
            .get(&node.token_secret_key)?
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| format!("The pairing token for {} is missing.", node.name))?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| format!("build the connection to {}: {e}", node.name))?;
        Ok(Self {
            name: node.name.clone(),
            url: node.tailscale_url.trim_end_matches('/').to_string(),
            token: token.trim().to_string(),
            client,
        })
    }

    async fn start(&self, request: &WorkerExecReq) -> Result<(), (StatusCode, String)> {
        let response = self
            .client
            .post(format!("{}/worker/exec", self.url))
            .bearer_auth(&self.token)
            .timeout(START_TIMEOUT)
            .json(request)
            .send()
            .await
            .map_err(|e| {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{} can't be reached: {}", self.name, e.without_url()),
                )
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body: serde_json::Value = response.json().await.unwrap_or_default();
        let reason = body["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| status.to_string());
        Err((status, format!("{}: {reason}", self.name)))
    }
}

/// why: dropping the future is how a check stops being wanted, so the worker has to be told here.
struct Started {
    worker: Worker,
    exec_id: String,
    is_over: bool,
    _guard: RemoteExecGuard,
}

impl Drop for Started {
    fn drop(&mut self) {
        if self.is_over {
            return;
        }
        let request = self
            .worker
            .client
            .delete(format!("{}/worker/exec/{}", self.worker.url, self.exec_id))
            .bearer_auth(&self.worker.token)
            .timeout(POLL_TIMEOUT);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = request.send().await;
            });
        }
    }
}

impl Started {
    /// why: `None` means this worker lost the run, and it has to start again.
    async fn finish(mut self) -> Option<WorkerExecStatus> {
        let url = format!("{}/worker/exec/{}", self.worker.url, self.exec_id);
        let mut silent_since = None;
        loop {
            tokio::time::sleep(POLL).await;
            let reply = self
                .worker
                .client
                .get(&url)
                .bearer_auth(&self.worker.token)
                .timeout(POLL_TIMEOUT)
                .send()
                .await;
            let status = match reply {
                Ok(response) if response.status() == StatusCode::NOT_FOUND => return None,
                Ok(response) if response.status().is_success() => {
                    response.json::<WorkerExecStatus>().await.ok()
                }
                _ => None,
            };
            match status {
                Some(status) if status.state != WorkerExecState::Running => {
                    self.is_over = true;
                    return Some(status);
                }
                Some(_) => silent_since = None,
                None => {
                    if silent_since.get_or_insert_with(Instant::now).elapsed() >= LOST_AFTER {
                        return None;
                    }
                }
            }
        }
    }
}

fn eligible(state: &AppState, preferred: Option<&str>) -> Result<Vec<WorkerNodeRecord>, String> {
    if !state.server.owns_workers() {
        return Ok(Vec::new());
    }
    let excluded = state.db.get_settings()?.node_routing_excluded_nodes;
    let mut nodes: Vec<WorkerNodeRecord> = state
        .db
        .list_worker_nodes()?
        .into_iter()
        .filter(|n| {
            n.enabled
                && n.moved_to_hub.is_none()
                && !n.no_project_work
                && !excluded.contains(&n.id)
                && matches!(
                    n.status,
                    WorkerNodeStatus::Online | WorkerNodeStatus::Degraded
                )
        })
        .collect();
    nodes.sort_by_key(|n| {
        (
            Some(n.id.as_str()) != preferred,
            n.status != WorkerNodeStatus::Online,
            n.routing_priority,
            n.name.clone(),
        )
    });
    Ok(nodes)
}

async fn git(dir: &Path, envs: &[(&str, &str)], args: &[&str]) -> Result<Vec<u8>, String> {
    let out = tokio::process::Command::new("git")
        .args(args)
        .envs(envs.iter().copied())
        .current_dir(dir)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

async fn git_line(dir: &Path, envs: &[(&str, &str)], args: &[&str]) -> Result<String, String> {
    let out = git(dir, envs, args).await?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// why: a worker only receives commits, so uncommitted files are captured in one without touching
/// the hub's branch or index.
pub(super) async fn snapshot_head(dir: &Path) -> Result<String, String> {
    let head = git_line(dir, &[], &["rev-parse", "HEAD"]).await?;
    let index = std::env::temp_dir().join(format!("roger-exec-index-{}", Uuid::new_v4()));
    let index_text = index.to_string_lossy().to_string();
    let envs = [
        ("GIT_INDEX_FILE", index_text.as_str()),
        ("GIT_AUTHOR_NAME", "Roger"),
        ("GIT_AUTHOR_EMAIL", "roger@localhost"),
        ("GIT_COMMITTER_NAME", "Roger"),
        ("GIT_COMMITTER_EMAIL", "roger@localhost"),
    ];
    let snapshot = async {
        git(dir, &envs, &["read-tree", "HEAD"]).await?;
        git(dir, &envs, &["add", "-A"]).await?;
        let tree = git_line(dir, &envs, &["write-tree"]).await?;
        if tree == git_line(dir, &[], &["rev-parse", "HEAD^{tree}"]).await? {
            return Ok(head.clone());
        }
        let args = ["commit-tree", &tree, "-p", &head, "-m", "Uncommitted work"];
        git_line(dir, &envs, &args).await
    }
    .await;
    let _ = std::fs::remove_file(&index);
    snapshot
}

async fn bundle(job: &Job, base: Option<&str>) -> Result<Option<String>, String> {
    let dir = job.repo_dir.as_path();
    let name = format!("refs/roger/exec/{}", Uuid::new_v4().simple());
    git(dir, &[], &["update-ref", &name, &job.head_sha]).await?;
    let mut args = vec!["bundle", "create", "--quiet", "-", name.as_str()];
    if let Some(base) = base {
        args.extend(["--not", base]);
    }
    let bytes = git(dir, &[], &args).await;
    let _ = git(dir, &[], &["update-ref", "-d", &name]).await;
    match bytes {
        Ok(bytes) => Ok(Some(base64::engine::general_purpose::STANDARD.encode(bytes))),
        Err(e) if e.to_ascii_lowercase().contains("empty bundle") => Ok(None),
        Err(e) => Err(e),
    }
}

/// why: a thin bundle goes first, and everything only when the worker lacks what it builds on.
async fn start(
    state: &AppState,
    job: &Job,
    node_id: &str,
    worker: Worker,
) -> Result<Result<Started, String>, String> {
    let bundles = match job.base_sha.as_deref() {
        Some(base) => vec![Some(base), None],
        None => vec![None],
    };
    let mut refusal = String::new();
    for base in bundles {
        let exec_id = format!("exec_{}", Uuid::new_v4().simple());
        let request = WorkerExecReq {
            exec_id: exec_id.clone(),
            project_id: job.project_id.clone(),
            repo_id: job.repo_id.clone(),
            repo_slug: job.repo_slug.clone(),
            head_sha: job.head_sha.clone(),
            bundle_b64: bundle(job, base).await?,
            script: job.script.clone(),
            timeout_secs: job.timeout.as_secs(),
            inputs: BTreeMap::new(),
            collect: job.collect.clone(),
        };
        // why: held before asking, so a check dropped mid-request is still cancelled.
        let mut started = Started {
            worker: worker.clone(),
            exec_id,
            is_over: false,
            _guard: state.workers.track_remote_exec(state, node_id),
        };
        match worker.start(&request).await {
            Ok(()) => return Ok(Ok(started)),
            Err((status, reason)) => {
                refusal = reason;
                started.is_over = status != StatusCode::SERVICE_UNAVAILABLE;
                if status != StatusCode::CONFLICT {
                    break;
                }
            }
        }
    }
    Ok(Err(refusal))
}

pub(super) struct RanOn {
    pub node_id: String,
    pub name: String,
}

pub(super) async fn run(
    state: &AppState,
    job: &Job,
    note: &mut (dyn FnMut(Option<String>) + Send),
    waiting: &str,
) -> Result<WorkerExecStatus, String> {
    run_somewhere(state, job, note, waiting)
        .await
        .map(|(status, _)| status)
}

/// why: waits as long as it takes for a worker that can; `note` hears why nothing is running yet.
pub(super) async fn run_somewhere(
    state: &AppState,
    job: &Job,
    note: &mut (dyn FnMut(Option<String>) + Send),
    waiting: &str,
) -> Result<(WorkerExecStatus, RanOn), String> {
    let mut lost = HashSet::new();
    loop {
        let mut refusals = Vec::new();
        let mut nodes = eligible(state, job.preferred_node.as_deref())?;
        if nodes.iter().all(|n| lost.contains(&n.id)) {
            lost.clear();
        }
        nodes.retain(|n| !lost.contains(&n.id));
        for node in nodes {
            let worker = match Worker::open(state, &node) {
                Ok(worker) => worker,
                Err(e) => {
                    refusals.push(e);
                    continue;
                }
            };
            match start(state, job, &node.id, worker).await? {
                Ok(started) => {
                    note(None);
                    match started.finish().await {
                        Some(status) => {
                            let ran_on = RanOn {
                                node_id: node.id,
                                name: node.name,
                            };
                            return Ok((status, ran_on));
                        }
                        None => {
                            lost.insert(node.id);
                            break;
                        }
                    }
                }
                Err(refusal) => refusals.push(refusal),
            }
        }
        note(Some(if refusals.is_empty() {
            waiting.to_string()
        } else {
            format!("{waiting} ({})", refusals.join("; "))
        }));
        tokio::time::sleep(RETRY).await;
    }
}
