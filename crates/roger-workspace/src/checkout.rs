use crate::github::{github_owner, github_repo_name, same_github_repo};
pub use roger_protocol::{CheckoutFailure, CheckoutState};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{broadcast, watch, Mutex};
use uuid::Uuid;

pub const DEFAULT_WORKER_PROJECTS_ROOT: &str = "~/coding";
pub const DEFAULT_LOCAL_PROJECTS_ROOT: &str = "~/Documents/coding";
pub const DEFAULT_CLONE_STALL_TIMEOUT: Duration = Duration::from_secs(120);

const GIT_LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_FETCH_TIMEOUT: Duration = Duration::from_secs(120);
const GIT_SSH_CMD: &str = "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes";
const CRED_HELPER_TOKEN_ENV: &str = "ROGER_GIT_TOKEN";
const CRED_HELPER_PATH_ENV: &str = "ROGER_GIT_CRED_HELPER";

pub type CheckoutProgressCallback = Arc<dyn Fn(CheckoutState) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct CheckoutRequest {
    pub repo_id: String,
    pub github_repo: String,
    pub remote_url: String,
    pub base_branch: Option<String>,
    pub projects_root: PathBuf,
    pub saved_path: Option<PathBuf>,
    pub github_token: Option<String>,
    pub allow_reclone_missing_saved: bool,
}

struct InFlightCheckout {
    progress_tx: broadcast::Sender<CheckoutState>,
    done_rx: watch::Receiver<Option<Result<CheckoutState, String>>>,
}

type InFlightMap = HashMap<(PathBuf, String), Arc<InFlightCheckout>>;

fn in_flight_checkouts() -> &'static Mutex<InFlightMap> {
    static MAP: OnceLock<Mutex<InFlightMap>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

struct InFlightGuard {
    key: (PathBuf, String),
    done_tx: Option<watch::Sender<Option<Result<CheckoutState, String>>>>,
    finished: bool,
}

impl InFlightGuard {
    async fn complete(mut self, result: Result<CheckoutState, String>) {
        self.finished = true;
        in_flight_checkouts().lock().await.remove(&self.key);
        if let Some(tx) = self.done_tx.take() {
            let _ = tx.send(Some(result));
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.finished {
            let key = self.key.clone();
            let done_tx = self.done_tx.take();
            if let Ok(mut guard) = in_flight_checkouts().try_lock() {
                guard.remove(&key);
            } else {
                tokio::spawn(async move {
                    in_flight_checkouts().lock().await.remove(&key);
                });
            }
            if let Some(tx) = done_tx {
                let _ = tx.send(Some(Err("Checkout cancelled".to_string())));
            }
        }
    }
}

struct TempDirGuard {
    path: PathBuf,
    armed: bool,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.armed && self.path.exists() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

struct TempCredHelper {
    script_path: PathBuf,
}

impl TempCredHelper {
    fn create() -> Result<Self, String> {
        let script_path =
            std::env::temp_dir().join(format!("roger-git-cred-{}.sh", Uuid::new_v4().simple()));
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"get\" ]; then\n  printf 'username=x-access-token\\npassword=%s\\n' \"${CRED_HELPER_TOKEN_ENV}\"\nfi\n"
        );
        std::fs::write(&script_path, script.as_bytes())
            .map_err(|e| format!("Failed to write temporary credential helper: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o700);
            if let Err(e) = std::fs::set_permissions(&script_path, perms) {
                let _ = std::fs::remove_file(&script_path);
                return Err(format!(
                    "Failed to set permissions on credential helper: {e}"
                ));
            }
        }
        Ok(Self { script_path })
    }
}

impl Drop for TempCredHelper {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.script_path);
    }
}

pub fn expand_projects_root(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Projects folder path is required".to_string());
    }
    if trimmed == "~" {
        return home_dir().ok_or_else(|| "Could not determine home directory".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = home_dir().ok_or_else(|| "Could not determine home directory".to_string())?;
        return Ok(home.join(rest));
    }
    Ok(PathBuf::from(trimmed))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn validate_and_prepare_projects_root(raw: &str) -> Result<PathBuf, String> {
    let path = expand_projects_root(raw)?;
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("Could not create projects folder '{}': {e}", path.display()))?;
    verify_dir_writable(&path)?;
    Ok(path)
}

pub fn verify_dir_writable(path: &Path) -> Result<(), String> {
    let probe = path.join(format!(".roger-write-check-{}", Uuid::new_v4()));
    std::fs::write(&probe, b"ok")
        .map_err(|e| format!("Cannot write to '{}': {e}", path.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

fn configure_git_env(cmd: &mut Command, token: Option<&str>, helper: Option<&TempCredHelper>) {
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_SSH_COMMAND", GIT_SSH_CMD)
        .stdin(Stdio::null());
    if let (Some(tok), Some(h)) = (token, helper) {
        cmd.env(CRED_HELPER_TOKEN_ENV, tok)
            .env(CRED_HELPER_PATH_ENV, &h.script_path);
    }
}

fn build_git_command(
    dir: Option<&Path>,
    token: Option<&str>,
    helper: Option<&TempCredHelper>,
) -> Command {
    let mut cmd = Command::new("git");
    if token.is_some() && helper.is_some() {
        // why: clear inherited helpers so only the scoped env-var token is used without modifying git config.
        cmd.args([
            "-c",
            "credential.helper=",
            "-c",
            &format!("credential.helper=!\"${CRED_HELPER_PATH_ENV}\""),
        ]);
    }
    if let Some(cwd) = dir {
        cmd.current_dir(cwd);
    }
    configure_git_env(&mut cmd, token, helper);
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

async fn run_git_simple(
    dir: &Path,
    args: &[&str],
    timeout: Duration,
    token: Option<&str>,
) -> Result<String, String> {
    let clean_token = token.map(str::trim).filter(|s| !s.is_empty());
    let helper = match clean_token {
        Some(_) => Some(TempCredHelper::create()?),
        None => None,
    };
    let mut cmd = build_git_command(Some(dir), clean_token, helper.as_ref());
    cmd.args(args);
    let out = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| "git command timed out".to_string())?
        .map_err(|e| format!("failed to run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let stderr = sanitize_secret(
            String::from_utf8_lossy(&out.stderr).trim(),
            clean_token,
        );
        Err(if stderr.is_empty() {
            format!("git exited with status {}", out.status)
        } else {
            stderr
        })
    }
}

fn sanitize_secret(text: &str, token: Option<&str>) -> String {
    match token {
        Some(tok) if !tok.is_empty() => text.replace(tok, "[REDACTED]"),
        _ => text.to_string(),
    }
}

async fn is_git_repo(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    run_git_simple(path, &["rev-parse", "--git-dir"], GIT_LOCAL_TIMEOUT, None)
        .await
        .is_ok()
}

async fn git_origin_url(path: &Path) -> Option<String> {
    run_git_simple(
        path,
        &["remote", "get-url", "origin"],
        GIT_LOCAL_TIMEOUT,
        None,
    )
    .await
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

fn same_local_remote(origin_url: &str, remote_url: &str) -> bool {
    let a = origin_url.trim().trim_end_matches('/');
    let b = remote_url.trim().trim_end_matches('/');
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let pa = Path::new(a.strip_prefix("file://").unwrap_or(a));
    let pb = Path::new(b.strip_prefix("file://").unwrap_or(b));
    match (std::fs::canonicalize(pa), std::fs::canonicalize(pb)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

async fn origin_matches_repo(path: &Path, github_repo: &str, remote_url: &str) -> bool {
    if !is_git_repo(path).await {
        return false;
    }
    let Some(origin) = git_origin_url(path).await else {
        return false;
    };
    same_github_repo(&origin, github_repo) || same_local_remote(&origin, remote_url)
}

fn sanitize_dir_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "repo".to_string()
    } else {
        trimmed.to_string()
    }
}

fn classify_fs_error(err: &str) -> CheckoutFailure {
    let lower = err.to_ascii_lowercase();
    if lower.contains("no space left on device")
        || lower.contains("enospc")
        || lower.contains("os error 28")
        || lower.contains("disk full")
    {
        CheckoutFailure::DiskFull
    } else {
        CheckoutFailure::FolderBlocked
    }
}

fn classify_clone_error(stderr: &str) -> CheckoutFailure {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("no space left on device")
        || lower.contains("enospc")
        || lower.contains("os error 28")
        || lower.contains("disk full")
    {
        return CheckoutFailure::DiskFull;
    }
    if lower.contains("authentication failed")
        || lower.contains("permission denied (publickey")
        || lower.contains("could not read username")
        || lower.contains("terminal prompts disabled")
        || lower.contains("repository not found")
        || lower.contains("access denied")
        || lower.contains("invalid credentials")
        || lower.contains("requested url returned error: 401")
        || lower.contains("requested url returned error: 403")
        || lower.contains("could not read from remote repository")
    {
        return CheckoutFailure::NoAccess;
    }
    if lower.contains("already exists and is not an empty directory")
        || lower.contains("read-only file system")
        || lower.contains("could not create work tree dir")
        || lower.contains("could not create leading directories")
        || lower.contains("permission denied")
    {
        return CheckoutFailure::FolderBlocked;
    }
    CheckoutFailure::Unreachable
}

fn parse_git_progress_line(line: &str) -> Option<(String, Option<u8>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let trimmed = trimmed.strip_prefix("remote:").map(str::trim).unwrap_or(trimmed);
    if trimmed.starts_with("Cloning into ") {
        return Some(("Cloning".to_string(), None));
    }
    const PHASES: &[&str] = &[
        "Enumerating objects",
        "Counting objects",
        "Compressing objects",
        "Receiving objects",
        "Resolving deltas",
        "Updating files",
        "Checking out files",
    ];
    for phase in PHASES {
        if let Some(rest) = trimmed.strip_prefix(phase) {
            let pct = rest.find('%').and_then(|idx| {
                rest[..idx]
                    .split(|c: char| !c.is_ascii_digit())
                    .rfind(|s| !s.is_empty())
                    .and_then(|digits| digits.parse::<u8>().ok())
                    .map(|v| v.min(100))
            });
            return Some(((*phase).to_string(), pct));
        }
    }
    None
}

async fn find_existing_checkout(req: &CheckoutRequest) -> Result<Option<CheckoutState>, String> {
    if let Some(saved) = req.saved_path.as_ref() {
        if is_git_repo(saved).await {
            return Ok(Some(CheckoutState::Ready {
                path: saved.to_string_lossy().to_string(),
                reused: true,
            }));
        }
        if !req.allow_reclone_missing_saved {
            let message = if saved.exists() {
                format!("Saved path '{}' is not a valid git repository", saved.display())
            } else {
                format!(
                    "Saved path '{}' is missing; reconnect the drive or allow re-cloning",
                    saved.display()
                )
            };
            return Ok(Some(CheckoutState::Failed {
                reason: CheckoutFailure::FolderBlocked,
                message,
            }));
        }
    }

    let primary_name = github_repo_name(&req.github_repo)
        .map(str::to_string)
        .unwrap_or_else(|| sanitize_dir_segment(&req.repo_id));
    let primary_dir = req.projects_root.join(&primary_name);
    if origin_matches_repo(&primary_dir, &req.github_repo, &req.remote_url).await {
        return Ok(Some(CheckoutState::Ready {
            path: primary_dir.to_string_lossy().to_string(),
            reused: true,
        }));
    }

    if req.projects_root.is_dir() {
        if let Ok(read_dir) = std::fs::read_dir(&req.projects_root) {
            let mut subdirs: Vec<PathBuf> = read_dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p != &primary_dir
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| !n.starts_with('.'))
                })
                .collect();
            subdirs.sort();
            for subdir in subdirs {
                if origin_matches_repo(&subdir, &req.github_repo, &req.remote_url).await {
                    return Ok(Some(CheckoutState::Ready {
                        path: subdir.to_string_lossy().to_string(),
                        reused: true,
                    }));
                }
            }
        }
    }

    Ok(None)
}

fn choose_target_dir(req: &CheckoutRequest) -> Result<PathBuf, CheckoutState> {
    let repo_name = github_repo_name(&req.github_repo)
        .map(str::to_string)
        .unwrap_or_else(|| sanitize_dir_segment(&req.repo_id));
    let primary = req.projects_root.join(&repo_name);
    if !primary.exists() {
        return Ok(primary);
    }
    let owner = github_owner(&req.github_repo)
        .map(sanitize_dir_segment)
        .unwrap_or_else(|| sanitize_dir_segment(&req.repo_id));
    let fallback = req.projects_root.join(format!("{owner}-{repo_name}"));
    if !fallback.exists() {
        return Ok(fallback);
    }
    Err(CheckoutState::Failed {
        reason: CheckoutFailure::FolderBlocked,
        message: format!(
            "Target folders '{}' and '{}' already exist",
            primary.display(),
            fallback.display()
        ),
    })
}

async fn run_checkout_inner(
    req: CheckoutRequest,
    stall_timeout: Duration,
    emit: Arc<dyn Fn(CheckoutState) + Send + Sync>,
) -> Result<CheckoutState, String> {
    if let Some(found) = find_existing_checkout(&req).await? {
        return Ok(found);
    }

    if let Err(err) = std::fs::create_dir_all(&req.projects_root)
        .map_err(|e| format!("Could not create projects folder '{}': {e}", req.projects_root.display()))
        .and_then(|()| verify_dir_writable(&req.projects_root))
    {
        return Ok(CheckoutState::Failed {
            reason: classify_fs_error(&err),
            message: err,
        });
    }

    let target_dir = match choose_target_dir(&req) {
        Ok(path) => path,
        Err(failed) => return Ok(failed),
    };

    let tmp_dir = req.projects_root.join(format!(
        ".roger-clone-{}-{}",
        sanitize_dir_segment(&req.repo_id),
        Uuid::new_v4().simple()
    ));
    let mut tmp_guard = TempDirGuard::new(tmp_dir.clone());

    let clean_token = req
        .github_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let helper = match clean_token {
        Some(_) => Some(TempCredHelper::create()?),
        None => None,
    };

    emit(CheckoutState::Cloning {
        phase: "Starting clone".to_string(),
        percent: Some(0),
    });

    let mut cmd = build_git_command(None, clean_token, helper.as_ref());
    cmd.args(["clone", "--progress", "--", req.remote_url.trim()]);
    cmd.arg(&tmp_dir);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Ok(CheckoutState::Failed {
                reason: CheckoutFailure::Unreachable,
                message: format!("Failed to spawn git clone: {e}"),
            });
        }
    };

    let mut stderr = child.stderr.take();
    let mut recent_errors: VecDeque<String> = VecDeque::with_capacity(32);
    let mut last_emitted: Option<(String, Option<u8>)> = None;

    if let Some(ref mut err_stream) = stderr {
        let mut buf = [0u8; 4096];
        let mut pending = String::new();
        loop {
            let read_res = tokio::time::timeout(stall_timeout, err_stream.read(&mut buf)).await;
            match read_res {
                Err(_) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Ok(CheckoutState::Failed {
                        reason: CheckoutFailure::Stalled,
                        message: format!(
                            "Git clone stalled with no output for {}s",
                            stall_timeout.as_secs()
                        ),
                    });
                }
                Ok(Err(e)) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Ok(CheckoutState::Failed {
                        reason: CheckoutFailure::Unreachable,
                        message: format!("Error reading git clone output: {e}"),
                    });
                }
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => {
                    pending.push_str(&String::from_utf8_lossy(&buf[..n]));
                    while let Some(pos) = pending.find(['\r', '\n']) {
                        let line = pending[..pos].to_string();
                        pending.drain(..=pos);
                        process_stderr_line(
                            &line,
                            clean_token,
                            &mut recent_errors,
                            &mut last_emitted,
                            &emit,
                        );
                    }
                }
            }
        }
        if !pending.is_empty() {
            process_stderr_line(
                &pending,
                clean_token,
                &mut recent_errors,
                &mut last_emitted,
                &emit,
            );
        }
    }

    let status = match tokio::time::timeout(stall_timeout, child.wait()).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            return Ok(CheckoutState::Failed {
                reason: CheckoutFailure::Unreachable,
                message: format!("Failed waiting for git clone: {e}"),
            });
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Ok(CheckoutState::Failed {
                reason: CheckoutFailure::Stalled,
                message: format!(
                    "Git clone stalled while finalizing for {}s",
                    stall_timeout.as_secs()
                ),
            });
        }
    };

    if !status.success() {
        let combined = recent_errors
            .into_iter()
            .collect::<Vec<_>>()
            .join("\n");
        let reason = classify_clone_error(&combined);
        let message = if combined.trim().is_empty() {
            format!("git clone exited with status {status}")
        } else {
            combined
        };
        return Ok(CheckoutState::Failed { reason, message });
    }

    if let Err(e) = std::fs::rename(&tmp_dir, &target_dir) {
        let msg = format!(
            "Failed to move cloned repository into '{}': {e}",
            target_dir.display()
        );
        return Ok(CheckoutState::Failed {
            reason: classify_fs_error(&msg),
            message: msg,
        });
    }
    tmp_guard.disarm();

    Ok(CheckoutState::Ready {
        path: target_dir.to_string_lossy().to_string(),
        reused: false,
    })
}

fn process_stderr_line(
    raw_line: &str,
    token: Option<&str>,
    recent_errors: &mut VecDeque<String>,
    last_emitted: &mut Option<(String, Option<u8>)>,
    emit: &Arc<dyn Fn(CheckoutState) + Send + Sync>,
) {
    let cleaned = sanitize_secret(raw_line.trim(), token);
    if cleaned.is_empty() {
        return;
    }
    if let Some((phase, percent)) = parse_git_progress_line(&cleaned) {
        let key = (phase.clone(), percent);
        if last_emitted.as_ref() != Some(&key) {
            *last_emitted = Some(key);
            emit(CheckoutState::Cloning { phase, percent });
        }
    } else {
        if recent_errors.len() >= 32 {
            recent_errors.pop_front();
        }
        recent_errors.push_back(cleaned);
    }
}

pub async fn ensure_checkout(
    req: CheckoutRequest,
    on_progress: Option<CheckoutProgressCallback>,
) -> Result<CheckoutState, String> {
    ensure_checkout_with_stall_timeout(req, on_progress, DEFAULT_CLONE_STALL_TIMEOUT).await
}

fn normalize_path_key(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut current = path.to_path_buf();
    let mut tail = Vec::new();
    while let Some(name) = current.file_name().map(|n| n.to_os_string()) {
        tail.push(name);
        if !current.pop() {
            break;
        }
        if let Ok(mut base) = std::fs::canonicalize(&current) {
            for seg in tail.into_iter().rev() {
                base.push(seg);
            }
            return base;
        }
    }
    path.to_path_buf()
}

pub async fn ensure_checkout_with_stall_timeout(
    req: CheckoutRequest,
    on_progress: Option<CheckoutProgressCallback>,
    stall_timeout: Duration,
) -> Result<CheckoutState, String> {
    let normalized_root = normalize_path_key(&req.projects_root);
    let key = (normalized_root, req.repo_id.clone());

    let existing = {
        let mut map = in_flight_checkouts().lock().await;
        if let Some(entry) = map.get(&key) {
            Ok(entry.clone())
        } else {
            let (progress_tx, _) = broadcast::channel(64);
            let (done_tx, done_rx) = watch::channel(None);
            let entry = Arc::new(InFlightCheckout {
                progress_tx: progress_tx.clone(),
                done_rx,
            });
            map.insert(key.clone(), entry);
            Err((progress_tx, done_tx))
        }
    };

    match existing {
        Ok(in_flight) => {
            let mut progress_rx = in_flight.progress_tx.subscribe();
            let mut done_rx = in_flight.done_rx.clone();
            if let Some(res) = done_rx.borrow().clone() {
                return res;
            }
            loop {
                tokio::select! {
                    biased;
                    changed = done_rx.changed() => {
                        if let Some(res) = done_rx.borrow().clone() {
                            return res;
                        }
                        if changed.is_err() {
                            return Err("In-flight checkout ended unexpectedly".to_string());
                        }
                    }
                    ev = progress_rx.recv() => {
                        if let Ok(state) = ev {
                            if let Some(ref cb) = on_progress {
                                cb(state);
                            }
                        }
                    }
                }
            }
        }
        Err((progress_tx, done_tx)) => {
            let guard = InFlightGuard {
                key,
                done_tx: Some(done_tx),
                finished: false,
            };
            let emit: Arc<dyn Fn(CheckoutState) + Send + Sync> = Arc::new(move |state| {
                let _ = progress_tx.send(state.clone());
                if let Some(ref cb) = on_progress {
                    cb(state);
                }
            });
            let result = run_checkout_inner(req, stall_timeout, emit).await;
            guard.complete(result.clone()).await;
            result
        }
    }
}

pub async fn sync_existing_checkout(
    path: &Path,
    base_branch: Option<&str>,
    github_token: Option<&str>,
) -> Result<(), String> {
    if !is_git_repo(path).await {
        return Err(format!("'{}' is not a git repository", path.display()));
    }
    run_git_simple(path, &["fetch", "origin"], GIT_FETCH_TIMEOUT, github_token).await?;

    let status = run_git_simple(path, &["status", "--porcelain"], GIT_LOCAL_TIMEOUT, None).await?;
    if !status.trim().is_empty() {
        return Ok(());
    }

    let current_branch = match run_git_simple(
        path,
        &["symbolic-ref", "--short", "HEAD"],
        GIT_LOCAL_TIMEOUT,
        None,
    )
    .await
    {
        Ok(b) => b.trim().to_string(),
        Err(_) => return Ok(()),
    };
    if current_branch.is_empty() {
        return Ok(());
    }

    if let Some(expected) = base_branch.map(str::trim).filter(|s| !s.is_empty()) {
        if current_branch != expected {
            return Ok(());
        }
    }

    let remote_ref = format!("refs/remotes/origin/{current_branch}");
    if run_git_simple(
        path,
        &["show-ref", "--verify", "--quiet", &remote_ref],
        GIT_LOCAL_TIMEOUT,
        None,
    )
    .await
    .is_err()
    {
        return Ok(());
    }

    let target = format!("origin/{current_branch}");
    let _ = run_git_simple(
        path,
        &["merge", "--ff-only", &target],
        GIT_LOCAL_TIMEOUT,
        None,
    )
    .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn git(dir: Option<&Path>, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        let out = cmd.output().await.unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    async fn create_bare_origin(root: &Path, name: &str) -> (PathBuf, PathBuf, String) {
        let bare = root.join(format!("{name}.git"));
        let bare_str = bare.to_string_lossy().to_string();
        git(None, &["init", "--bare", "-b", "main", &bare_str]).await;

        let work = root.join(format!("{name}-src"));
        fs::create_dir_all(&work).unwrap();
        git(Some(&work), &["init", "-b", "main"]).await;
        git(Some(&work), &["config", "user.name", "Test"]).await;
        git(Some(&work), &["config", "user.email", "test@example.com"]).await;
        fs::write(work.join("README.md"), format!("# {name}\n")).unwrap();
        git(Some(&work), &["add", "-A"]).await;
        git(Some(&work), &["commit", "-m", "initial"]).await;
        git(Some(&work), &["remote", "add", "origin", &bare_str]).await;
        git(Some(&work), &["push", "-u", "origin", "main"]).await;
        let sha = git(Some(&work), &["rev-parse", "HEAD"]).await;
        (bare, work, sha)
    }

    fn temp_test_root(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-co-{label}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn clones_into_projects_root_and_reuses_primary_dir() {
        let root = temp_test_root("clone-reuse");
        let (bare, _, _) = create_bare_origin(&root, "widget").await;
        let projects_root = root.join("coding");

        let progress_count = Arc::new(AtomicUsize::new(0));
        let pc = progress_count.clone();
        let cb: CheckoutProgressCallback = Arc::new(move |state| {
            if matches!(state, CheckoutState::Cloning { .. }) {
                pc.fetch_add(1, Ordering::SeqCst);
            }
        });

        let req = CheckoutRequest {
            repo_id: "gh-widget".to_string(),
            github_repo: "acme/widget".to_string(),
            remote_url: bare.to_string_lossy().to_string(),
            base_branch: Some("main".to_string()),
            projects_root: projects_root.clone(),
            saved_path: None,
            github_token: None,
            allow_reclone_missing_saved: false,
        };

        let first = ensure_checkout(req.clone(), Some(cb)).await.unwrap();
        let expected = projects_root.join("widget");
        assert_eq!(
            first,
            CheckoutState::Ready {
                path: expected.to_string_lossy().to_string(),
                reused: false,
            }
        );
        assert!(expected.join("README.md").is_file());
        assert!(progress_count.load(Ordering::SeqCst) >= 1);

        let second = ensure_checkout(req, None).await.unwrap();
        assert_eq!(
            second,
            CheckoutState::Ready {
                path: expected.to_string_lossy().to_string(),
                reused: true,
            }
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn reuses_matching_origin_in_other_subdirectory() {
        let root = temp_test_root("reuse-scan");
        let (bare, _, _) = create_bare_origin(&root, "widget").await;
        let projects_root = root.join("coding");
        fs::create_dir_all(&projects_root).unwrap();

        let existing = projects_root.join("custom-folder-name");
        let bare_str = bare.to_string_lossy().to_string();
        let existing_str = existing.to_string_lossy().to_string();
        git(None, &["clone", &bare_str, &existing_str]).await;
        git(
            Some(&existing),
            &[
                "remote",
                "set-url",
                "origin",
                "git@github.com:acme/widget.git",
            ],
        )
        .await;

        let req = CheckoutRequest {
            repo_id: "gh-widget-scan".to_string(),
            github_repo: "acme/widget".to_string(),
            remote_url: bare_str,
            base_branch: None,
            projects_root: projects_root.clone(),
            saved_path: None,
            github_token: None,
            allow_reclone_missing_saved: false,
        };

        let res = ensure_checkout(req, None).await.unwrap();
        assert_eq!(
            res,
            CheckoutState::Ready {
                path: existing_str,
                reused: true,
            }
        );
        assert!(!projects_root.join("widget").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn name_clash_clones_into_owner_prefixed_dir_without_overwriting() {
        let root = temp_test_root("name-clash");
        let (bare, _, _) = create_bare_origin(&root, "widget").await;
        let projects_root = root.join("coding");
        let conflicting = projects_root.join("widget");
        fs::create_dir_all(&conflicting).unwrap();
        fs::write(conflicting.join("keep.txt"), "precious").unwrap();

        let req = CheckoutRequest {
            repo_id: "gh-clash".to_string(),
            github_repo: "acme/widget".to_string(),
            remote_url: bare.to_string_lossy().to_string(),
            base_branch: None,
            projects_root: projects_root.clone(),
            saved_path: None,
            github_token: None,
            allow_reclone_missing_saved: false,
        };

        let res = ensure_checkout(req, None).await.unwrap();
        let expected = projects_root.join("acme-widget");
        assert_eq!(
            res,
            CheckoutState::Ready {
                path: expected.to_string_lossy().to_string(),
                reused: false,
            }
        );
        assert_eq!(
            fs::read_to_string(conflicting.join("keep.txt")).unwrap(),
            "precious"
        );
        assert!(expected.join("README.md").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn concurrent_callers_share_single_in_flight_clone() {
        let root = temp_test_root("dedup");
        let (bare, _, _) = create_bare_origin(&root, "shared").await;
        let projects_root = root.join("coding");

        let req = CheckoutRequest {
            repo_id: "gh-dedup-shared".to_string(),
            github_repo: "acme/shared".to_string(),
            remote_url: bare.to_string_lossy().to_string(),
            base_branch: None,
            projects_root: projects_root.clone(),
            saved_path: None,
            github_token: None,
            allow_reclone_missing_saved: false,
        };

        let (r1, r2) = tokio::join!(
            ensure_checkout(req.clone(), None),
            ensure_checkout(req, None),
        );
        let s1 = r1.unwrap();
        let s2 = r2.unwrap();
        let expected = projects_root.join("shared").to_string_lossy().to_string();
        assert!(matches!(s1, CheckoutState::Ready { ref path, .. } if path == &expected));
        assert!(matches!(s2, CheckoutState::Ready { ref path, .. } if path == &expected));
        assert!(!projects_root.join("acme-shared").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn failed_or_interrupted_clone_cleans_up_temp_dir() {
        let root = temp_test_root("cleanup");
        let projects_root = root.join("coding");
        let missing_remote = root.join("does-not-exist.git");

        let req = CheckoutRequest {
            repo_id: "gh-fail".to_string(),
            github_repo: "acme/missing".to_string(),
            remote_url: missing_remote.to_string_lossy().to_string(),
            base_branch: None,
            projects_root: projects_root.clone(),
            saved_path: None,
            github_token: None,
            allow_reclone_missing_saved: false,
        };

        let res = ensure_checkout(req, None).await.unwrap();
        assert!(matches!(res, CheckoutState::Failed { .. }));

        let leftover_temps: Vec<_> = fs::read_dir(&projects_root)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".roger-clone-")
            })
            .collect();
        assert!(leftover_temps.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn missing_saved_path_refuses_silent_reclone_unless_allowed() {
        let root = temp_test_root("saved-missing");
        let (bare, _, _) = create_bare_origin(&root, "drive").await;
        let projects_root = root.join("coding");
        let unplugged = root.join("unplugged-drive/drive");

        let req = CheckoutRequest {
            repo_id: "gh-drive".to_string(),
            github_repo: "acme/drive".to_string(),
            remote_url: bare.to_string_lossy().to_string(),
            base_branch: None,
            projects_root: projects_root.clone(),
            saved_path: Some(unplugged.clone()),
            github_token: None,
            allow_reclone_missing_saved: false,
        };

        let refused = ensure_checkout(req.clone(), None).await.unwrap();
        match refused {
            CheckoutState::Failed { reason, message } => {
                assert_eq!(reason, CheckoutFailure::FolderBlocked);
                assert!(message.contains(&unplugged.to_string_lossy().to_string()));
            }
            other => panic!("expected FolderBlocked, got {other:?}"),
        }
        assert!(!projects_root.join("drive").exists());

        let allowed = ensure_checkout(
            CheckoutRequest {
                allow_reclone_missing_saved: true,
                ..req
            },
            None,
        )
        .await
        .unwrap();
        assert!(matches!(allowed, CheckoutState::Ready { reused: false, .. }));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sync_existing_checkout_fast_forwards_clean_and_preserves_dirty() {
        let root = temp_test_root("sync-clean-dirty");
        let (bare, src, initial_sha) = create_bare_origin(&root, "syncme").await;
        let projects_root = root.join("coding");

        let req = CheckoutRequest {
            repo_id: "gh-sync".to_string(),
            github_repo: "acme/syncme".to_string(),
            remote_url: bare.to_string_lossy().to_string(),
            base_branch: Some("main".to_string()),
            projects_root: projects_root.clone(),
            saved_path: None,
            github_token: None,
            allow_reclone_missing_saved: false,
        };
        let CheckoutState::Ready { path, .. } = ensure_checkout(req, None).await.unwrap() else {
            panic!("expected ready checkout");
        };
        let checkout_dir = PathBuf::from(&path);

        fs::write(src.join("new.txt"), "v2\n").unwrap();
        git(Some(&src), &["add", "-A"]).await;
        git(Some(&src), &["commit", "-m", "v2"]).await;
        git(Some(&src), &["push", "origin", "main"]).await;
        let v2_sha = git(Some(&src), &["rev-parse", "HEAD"]).await;
        assert_ne!(v2_sha, initial_sha);

        sync_existing_checkout(&checkout_dir, Some("main"), None)
            .await
            .unwrap();
        let after_clean = git(Some(&checkout_dir), &["rev-parse", "HEAD"]).await;
        assert_eq!(after_clean, v2_sha);

        fs::write(checkout_dir.join("README.md"), "local uncommitted edit\n").unwrap();
        fs::write(src.join("third.txt"), "v3\n").unwrap();
        git(Some(&src), &["add", "-A"]).await;
        git(Some(&src), &["commit", "-m", "v3"]).await;
        git(Some(&src), &["push", "origin", "main"]).await;
        let v3_sha = git(Some(&src), &["rev-parse", "HEAD"]).await;

        sync_existing_checkout(&checkout_dir, Some("main"), None)
            .await
            .unwrap();
        let after_dirty = git(Some(&checkout_dir), &["rev-parse", "HEAD"]).await;
        assert_eq!(after_dirty, v2_sha);
        assert_eq!(
            fs::read_to_string(checkout_dir.join("README.md")).unwrap(),
            "local uncommitted edit\n"
        );
        let fetched_origin = git(Some(&checkout_dir), &["rev-parse", "origin/main"]).await;
        assert_eq!(fetched_origin, v3_sha);

        let _ = fs::remove_dir_all(&root);
    }
}
