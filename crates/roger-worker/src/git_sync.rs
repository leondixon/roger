use crate::protocol::{
    OriginSync, WorkerPushBranchResp, WorkerRefsResponse, WorkerRepoSyncReq, WorkerRepoSyncResp,
    WorkerSeedOriginReq,
};
use roger_workspace::git_diff::{
    delete_trashed_in_background, is_thread_branch, move_worktree_to_trash,
    slugify_worktree_segment, validate_branch_name, TRASH_WORKTREES_DIR,
};
use ring::digest::{digest, SHA256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
#[cfg(test)]
use uuid::Uuid;

const MAX_READ_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_IMAGE_READ_BYTES: u64 = 25 * 1024 * 1024;
const GIT_LOCAL_TIMEOUT_SECS: u64 = 30;
const GIT_TRANSFER_TIMEOUT_SECS: u64 = 120;
const ORIGIN_FETCH_REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";

#[derive(Debug, Clone)]
pub struct ExportBundleOutcome {
    pub head_sha: String,
    pub has_changes: bool,
    pub bundle_bytes: Vec<u8>,
}

pub fn validate_project_id(project_id: &str) -> Result<String, String> {
    let trimmed = project_id.trim();
    if matches!(trimmed, "" | "." | "..")
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!("Invalid project id '{project_id}'"));
    }
    Ok(trimmed.to_string())
}

fn short_hash(raw: &str) -> String {
    let hash = digest(&SHA256, raw.as_bytes());
    hash.as_ref()
        .iter()
        .take(3)
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn repo_dir(data_dir: &Path, project_id: &str) -> Result<PathBuf, String> {
    let id = validate_project_id(project_id)?;
    Ok(data_dir.join("repos").join(format!("{id}.git")))
}

pub fn worktree_path(data_dir: &Path, repo_slug: &str, branch: &str) -> Result<PathBuf, String> {
    let valid_branch = validate_branch_name(branch)?;
    let safe_repo = slugify_worktree_segment(repo_slug, "repo", 40);
    let safe_branch = format!(
        "{}-{}",
        slugify_worktree_segment(valid_branch, "branch", 48),
        short_hash(valid_branch)
    );
    Ok(data_dir.join("worktrees").join(safe_repo).join(safe_branch))
}

pub fn find_thread_worktree(data_dir: &Path, branch: &str) -> Option<PathBuf> {
    if !is_thread_branch(branch) {
        return None;
    }
    let sample = worktree_path(data_dir, "repo", branch).ok()?;
    let leaf = sample.file_name()?;
    let mut found = fs::read_dir(data_dir.join("worktrees"))
        .ok()?
        .flatten()
        .filter(|repo| repo.file_name() != TRASH_WORKTREES_DIR)
        .map(|repo| repo.path().join(leaf))
        .filter(|path| path.join(".git").exists());
    let only = found.next()?;
    found.next().is_none().then_some(only)
}

pub fn ensure_task_scratch_dir(data_dir: &Path, task_id: &str) -> Result<PathBuf, String> {
    let id = validate_project_id(task_id).map_err(|_| format!("Invalid task id '{task_id}'"))?;
    let dir = data_dir.join("research-scratch").join(id);
    fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(dir)
}

pub fn task_scratch_dir_if_exists(data_dir: &Path, task_id: &str) -> Option<PathBuf> {
    let id = validate_project_id(task_id).ok()?;
    let dir = data_dir.join("research-scratch").join(id);
    dir.is_dir().then_some(dir)
}

pub fn cleanup_task_scratch_dir(data_dir: &Path, task_id: &str) -> Result<(), String> {
    let id = validate_project_id(task_id).map_err(|_| format!("Invalid task id '{task_id}'"))?;
    let scratch_root = data_dir.join("research-scratch");
    let dir = scratch_root.join(id);
    if !dir.exists() {
        return Ok(());
    }
    let canon_root = fs::canonicalize(&scratch_root)
        .map_err(|e| format!("resolve {}: {e}", scratch_root.display()))?;
    let canon_dir =
        fs::canonicalize(&dir).map_err(|e| format!("resolve {}: {e}", dir.display()))?;
    if !canon_dir.starts_with(&canon_root) || canon_dir == canon_root {
        return Err("Scratch directory escapes research-scratch root".to_string());
    }
    fs::remove_dir_all(&canon_dir).map_err(|e| format!("remove {}: {e}", canon_dir.display()))?;
    Ok(())
}

async fn run_git_bytes(
    dir: Option<&Path>,
    args: &[&str],
    timeout_secs: u64,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = dir {
        cmd.current_dir(cwd);
    }
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| "git command timed out".to_string())?
        .map_err(|e| format!("failed to run git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("git exited with status {}", out.status)
        } else {
            stderr
        })
    }
}

async fn run_git_cmd(dir: Option<&Path>, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let bytes = run_git_bytes(dir, args, timeout_secs).await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

async fn run_git_with_stdin(
    dir: Option<&Path>,
    args: &[&str],
    stdin_bytes: &[u8],
    timeout_secs: u64,
) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = dir {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn().map_err(|e| format!("failed to run git: {e}"))?;
    let stdin_opt = child.stdin.take();
    let write_fut = async move {
        if let Some(mut stdin) = stdin_opt {
            let res = stdin.write_all(stdin_bytes).await;
            let _ = stdin.shutdown().await;
            drop(stdin);
            res
        } else {
            Ok(())
        }
    };
    let (write_res, wait_res) = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        async { tokio::join!(write_fut, child.wait_with_output()) },
    )
    .await
    .map_err(|_| "git command timed out".to_string())?;
    let out = wait_res.map_err(|e| format!("failed to run git: {e}"))?;
    if out.status.success() {
        if let Err(e) = write_res {
            if e.kind() != std::io::ErrorKind::BrokenPipe {
                return Err(format!("failed to write git stdin: {e}"));
            }
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("git exited with status {}", out.status)
        } else {
            stderr
        })
    }
}

async fn existing_commits(repo: &Path, candidates: &[String]) -> Vec<String> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut cmd = Command::new("git");
    cmd.args(["cat-file", "--batch-check=%(objecttype)"])
        .current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let mut input = String::new();
    for sha in candidates {
        input.push_str(sha);
        input.push('\n');
    }
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(input.as_bytes()).await.is_err() {
            return Vec::new();
        }
    }
    let Ok(Ok(out)) = tokio::time::timeout(
        Duration::from_secs(GIT_LOCAL_TIMEOUT_SECS),
        child.wait_with_output(),
    )
    .await
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    candidates
        .iter()
        .zip(stdout.lines())
        .filter(|(_, kind)| kind.trim() == "commit")
        .map(|(sha, _)| sha.clone())
        .collect()
}

pub fn cleanup_stale_temp_bundles(data_dir: &Path) {
    let tmp_dir = data_dir.join("tmp");
    let Ok(entries) = fs::read_dir(tmp_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("bundle") && path.is_file() {
            let _ = fs::remove_file(path);
        }
    }
}

fn validate_commit_ish(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.len() > 128
        || !trimmed.chars().all(|c| c.is_ascii_hexdigit())
    {
        return Err(format!("Invalid commit sha '{raw}'"));
    }
    Ok(trimmed)
}

fn object_format_of(sha: &str) -> Option<&'static str> {
    match sha.trim().len() {
        40 => Some("sha1"),
        64 => Some("sha256"),
        _ => None,
    }
}

async fn repo_object_format(repo: &Path) -> Result<String, String> {
    let format = run_git_cmd(Some(repo), &["rev-parse", "--show-object-format"], 10).await?;
    Ok(format.trim().to_string())
}

async fn init_bare_repo(bare: &Path, object_format: Option<&str>) -> Result<(), String> {
    let bare_str = bare.to_string_lossy().to_string();
    let format_arg = object_format.map(|format| format!("--object-format={format}"));
    let mut args = vec!["init", "--bare"];
    args.extend(format_arg.as_deref());
    args.push(&bare_str);
    run_git_cmd(None, &args, GIT_LOCAL_TIMEOUT_SECS).await?;
    Ok(())
}

async fn ensure_bare_repo(bare: &Path, object_format: Option<&str>) -> Result<(), String> {
    if bare.is_dir() && run_git_cmd(Some(bare), &["rev-parse", "--git-dir"], 10).await.is_ok() {
        let Some(wanted) = object_format else {
            return Ok(());
        };
        let current = repo_object_format(bare).await?;
        if current == wanted {
            return Ok(());
        }
        // why: git cannot convert a repository between hash formats. A mirror without refs or
        // worktrees holds no work, so it is safe to recreate; any other mirror is kept.
        let refs = run_git_cmd(Some(bare), &["for-each-ref", "--count=1"], 10).await?;
        if !refs.trim().is_empty() || bare.join("worktrees").exists() {
            return Err(format!(
                "Worker mirror {} uses {current} objects but the project uses {wanted}, and it still holds branches or worktrees",
                bare.display()
            ));
        }
        remove_dir_if_exists(bare)?;
    }
    if let Some(parent) = bare.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    init_bare_repo(bare, object_format).await
}

#[cfg(test)]
fn temp_bundle_path(data_dir: &Path, prefix: &str) -> Result<PathBuf, String> {
    let tmp_dir = data_dir.join("tmp");
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("create {}: {e}", tmp_dir.display()))?;
    Ok(tmp_dir.join(format!("{prefix}-{}.bundle", Uuid::new_v4().simple())))
}

pub fn list_cached_project_ids(data_dir: &Path) -> Vec<String> {
    let repos_dir = data_dir.join("repos");
    let Ok(entries) = fs::read_dir(repos_dir) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(id) = name.strip_suffix(".git") {
            if validate_project_id(id).is_ok() {
                ids.push(id.to_string());
            }
        }
    }
    ids.sort();
    ids
}

pub async fn list_project_refs(
    data_dir: &Path,
    project_id: &str,
) -> Result<WorkerRefsResponse, String> {
    let id = validate_project_id(project_id)?;
    let bare = repo_dir(data_dir, &id)?;
    if !bare.is_dir() || run_git_cmd(Some(&bare), &["rev-parse", "--git-dir"], 10).await.is_err() {
        return Ok(WorkerRefsResponse {
            project_id: id,
            has_repo: false,
            refs: BTreeMap::new(),
        });
    }
    // why: with no refs to build on, the hub sends a full bundle, which can restore these objects.
    if !empty_loose_objects(&bare)?.is_empty() {
        return Ok(WorkerRefsResponse {
            project_id: id,
            has_repo: true,
            refs: BTreeMap::new(),
        });
    }
    let out = match run_git_cmd(Some(&bare), &["show-ref"], GIT_LOCAL_TIMEOUT_SECS).await {
        Ok(s) => s,
        Err(e) => {
            if e.contains("exit") || e.is_empty() {
                return Ok(WorkerRefsResponse {
                    project_id: id,
                    has_repo: true,
                    refs: BTreeMap::new(),
                });
            }
            return Err(e);
        }
    };
    let mut refs = BTreeMap::new();
    for line in out.lines() {
        if let Some((sha, name)) = line.split_once(' ') {
            let sha = sha.trim();
            let name = name.trim();
            if !sha.is_empty() && !name.is_empty() {
                refs.insert(name.to_string(), sha.to_string());
            }
        }
    }
    Ok(WorkerRefsResponse {
        project_id: id,
        has_repo: true,
        refs,
    })
}

async fn git_config_is(bare: &Path, key: &str, value: &str) -> bool {
    run_git_cmd(Some(bare), &["config", "--local", "--get-all", key], 10)
        .await
        .is_ok_and(|current| current.trim_end_matches('\n') == value)
}

// why: git rewrites the config file even for an unchanged value, which fails on a full disk and
// would block a mirror that is otherwise ready to use.
async fn set_git_config(bare: &Path, key: &str, value: &str) -> Result<(), String> {
    if git_config_is(bare, key, value).await {
        return Ok(());
    }
    run_git_cmd(Some(bare), &["config", key, value], 10).await?;
    Ok(())
}

async fn configure_origin_remote(bare: &Path, origin_url: &str) -> Result<(), String> {
    if !git_config_is(bare, "remote.origin.url", origin_url).await {
        let has_origin = run_git_cmd(Some(bare), &["remote", "get-url", "origin"], 10)
            .await
            .is_ok();
        let action = if has_origin { "set-url" } else { "add" };
        run_git_cmd(Some(bare), &["remote", action, "origin", origin_url], 10).await?;
    }
    set_git_config(bare, "remote.origin.fetch", ORIGIN_FETCH_REFSPEC).await
}

fn is_unreadable_ref(content: &[u8]) -> bool {
    let value = content.trim_ascii();
    if value.starts_with(b"ref:") {
        return false;
    }
    !matches!(value.len(), 40 | 64)
        || !value.iter().all(u8::is_ascii_hexdigit)
        || value.iter().all(|b| *b == b'0')
}

// why: an interrupted write can leave a tracking ref empty or zeroed, which makes every later
// fetch fail and which `git update-ref -d` refuses to delete. Only origin's tracking refs are
// removed because fetch recreates them; a broken local branch must still surface as an error.
fn remove_unreadable_origin_refs(bare: &Path) -> Result<(), String> {
    let mut pending = vec![bare.join("refs/remotes/origin")];
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("read {}: {e}", dir.display())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("read {}: {e}", dir.display()))?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|e| format!("inspect {}: {e}", path.display()))?;
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if !kind.is_file() || path.extension().is_some_and(|ext| ext == "lock") {
                continue;
            }
            let content = match fs::read(&path) {
                Ok(content) => content,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("read {}: {e}", path.display())),
            };
            if is_unreadable_ref(&content) {
                fs::remove_file(&path)
                    .map_err(|e| format!("remove broken ref {}: {e}", path.display()))?;
                eprintln!("[worker] removed broken tracking ref {}", path.display());
            }
        }
    }
    Ok(())
}

fn empty_loose_objects(bare: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let objects_dir = bare.join("objects");
    let mut empty = BTreeMap::new();
    for prefix in 0..=u8::MAX {
        let prefix = format!("{prefix:02x}");
        let dir = objects_dir.join(&prefix);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("read {}: {e}", dir.display())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("read {}: {e}", dir.display()))?;
            let name = entry.file_name().to_string_lossy().to_string();
            if !matches!(name.len(), 38 | 62) || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("inspect {}: {e}", entry.path().display())),
            };
            if meta.is_file() && meta.len() == 0 {
                empty.insert(format!("{prefix}{name}"), entry.path());
            }
        }
    }
    Ok(empty)
}

enum ObjectSource<'a> {
    Origin(&'a str),
    Bundle(&'a [u8]),
}

// why: a crash can leave loose objects as empty files, and git refuses to import any pack holding
// an object it already has as an empty file. The replacements are downloaded beside the mirror and
// each empty file is deleted only once its replacement is in place, so an interrupted repair is
// still detected and retried. Objects that exist nowhere else keep their empty file.
async fn restore_empty_objects(bare: &Path, source: ObjectSource<'_>) -> Result<(), String> {
    let empty = empty_loose_objects(bare)?;
    if empty.is_empty() {
        return Ok(());
    }
    let scratch = bare.join("roger-restore.git");
    remove_dir_if_exists(&scratch)?;
    init_bare_repo(&scratch, Some(&repo_object_format(bare).await?)).await?;
    match source {
        ObjectSource::Origin(url) => {
            run_git_cmd(
                Some(&scratch),
                &["-c", "fetch.unpackLimit=1", "fetch", "--", url, "+refs/heads/*:refs/heads/*"],
                GIT_TRANSFER_TIMEOUT_SECS,
            )
            .await?;
        }
        ObjectSource::Bundle(bytes) => {
            run_git_with_stdin(
                Some(&scratch),
                &["bundle", "unbundle", "--no-progress", "-"],
                bytes,
                GIT_TRANSFER_TIMEOUT_SECS,
            )
            .await
            .map_err(|e| format!("unbundle: {e}"))?;
        }
    }

    let mut wanted = String::new();
    for sha in empty.keys() {
        wanted.push_str(sha);
        wanted.push('\n');
    }
    let found = run_git_with_stdin(
        Some(&scratch),
        &["cat-file", "--batch-check=%(objecttype)"],
        wanted.as_bytes(),
        GIT_LOCAL_TIMEOUT_SECS,
    )
    .await?;
    import_packs(&scratch, bare)?;
    remove_dir_if_exists(&scratch)?;

    let mut lost = BTreeMap::new();
    for ((sha, path), kind) in empty.iter().zip(found.lines()) {
        if kind.ends_with(" missing") {
            lost.insert(sha.as_str(), path);
        } else {
            remove_empty_object(path)?;
        }
    }
    eprintln!(
        "[worker] restored {} empty git objects in {}, {} not found",
        empty.len() - lost.len(),
        bare.display(),
        lost.len()
    );
    if lost.is_empty() {
        return Ok(());
    }

    if matches!(source, ObjectSource::Origin(_)) {
        let tracking = run_git_cmd(
            Some(bare),
            &["for-each-ref", "--format=%(objectname) %(refname)", "refs/remotes/origin"],
            GIT_LOCAL_TIMEOUT_SECS,
        )
        .await?;
        for (sha, name) in tracking.lines().filter_map(|line| line.split_once(' ')) {
            if lost.contains_key(sha) {
                run_git_cmd(Some(bare), &["update-ref", "--no-deref", "-d", name], 10).await?;
            }
        }
    }
    // why: rev-list fails when a commit or tree still in use is empty; those files must stay.
    if let Ok(reachable) = run_git_cmd(
        Some(bare),
        &["rev-list", "--objects", "--no-object-names", "--all"],
        GIT_LOCAL_TIMEOUT_SECS,
    )
    .await
    {
        let reachable: HashSet<&str> = reachable.lines().collect();
        for (sha, path) in lost {
            if !reachable.contains(sha) {
                remove_empty_object(path)?;
            }
        }
    }
    Ok(())
}

fn remove_dir_if_exists(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {}: {e}", dir.display()))
        }
        _ => Ok(()),
    }
}

fn remove_empty_object(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| format!("remove empty object {}: {e}", path.display()))
}

fn import_packs(from: &Path, to: &Path) -> Result<(), String> {
    let from_dir = from.join("objects/pack");
    let to_dir = to.join("objects/pack");
    fs::create_dir_all(&to_dir).map_err(|e| format!("create {}: {e}", to_dir.display()))?;
    let mut files = Vec::new();
    for entry in fs::read_dir(&from_dir).map_err(|e| format!("read {}: {e}", from_dir.display()))? {
        files.push(entry.map_err(|e| format!("read {}: {e}", from_dir.display()))?.path());
    }
    // why: git treats a pack as present once its .idx appears, so the .idx must arrive last.
    files.sort_by_key(|path| path.extension().is_some_and(|ext| ext == "idx"));
    for path in files {
        if let Some(name) = path.file_name() {
            fs::rename(&path, to_dir.join(name))
                .map_err(|e| format!("move {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

// why: git does not fsync loose objects by default, so a crash soon after a small fetch or a
// commit leaves them as empty files.
async fn sync_loose_objects_to_disk(bare: &Path) -> Result<(), String> {
    set_git_config(bare, "core.fsync", "loose-object").await
}

fn classify_origin_error(error: String) -> OriginSync {
    let lower = error.to_ascii_lowercase();
    let is_auth = [
        "authentication failed",
        "permission denied",
        "could not read username",
        "terminal prompts disabled",
        "access denied",
        "403",
        "401",
        "invalid credentials",
        "publickey",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if is_auth {
        OriginSync::AuthFailed { error }
    } else {
        OriginSync::Unreachable { error }
    }
}

async fn fast_forward_branch_from_origin(
    bare: &Path,
    branch: &str,
) -> Result<OriginSync, String> {
    let remote_ref = format!("refs/remotes/origin/{branch}");
    let remote_commit = format!("{remote_ref}^{{commit}}");
    let local_ref = format!("refs/heads/{branch}");
    let local_commit = format!("{local_ref}^{{commit}}");

    let remote_sha = match run_git_cmd(Some(bare), &["rev-parse", "--verify", &remote_commit], 10).await {
        Ok(s) => s.trim().to_string(),
        Err(_) => {
            let local_sha = run_git_cmd(Some(bare), &["rev-parse", "--verify", &local_commit], 10)
                .await
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            return Ok(OriginSync::UpToDate { sha: local_sha });
        }
    };

    let local_sha = match run_git_cmd(Some(bare), &["rev-parse", "--verify", &local_commit], 10).await {
        Ok(s) => s.trim().to_string(),
        Err(_) => {
            run_git_cmd(Some(bare), &["update-ref", &local_ref, &remote_sha], 10).await?;
            return Ok(OriginSync::FastForwarded {
                from: String::new(),
                to: remote_sha,
            });
        }
    };

    let range = format!("{local_ref}...{remote_ref}");
    let counts = run_git_cmd(
        Some(bare),
        &["rev-list", "--left-right", "--count", &range],
        10,
    )
    .await?;
    let mut parts = counts.split_whitespace();
    let local_ahead: u64 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("unexpected rev-list output: {}", counts.trim()))?;
    let remote_ahead: u64 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("unexpected rev-list output: {}", counts.trim()))?;

    if remote_ahead == 0 {
        Ok(OriginSync::UpToDate { sha: local_sha })
    } else if local_ahead == 0 {
        run_git_cmd(Some(bare), &["update-ref", &local_ref, &remote_sha], 10).await?;
        Ok(OriginSync::FastForwarded {
            from: local_sha,
            to: remote_sha,
        })
    } else {
        Ok(OriginSync::Diverged {
            local_ahead: local_ahead as u32,
            remote_ahead: remote_ahead as u32,
        })
    }
}

pub async fn seed_from_origin(
    data_dir: &Path,
    project_id: &str,
    req: WorkerSeedOriginReq,
) -> Result<WorkerRefsResponse, String> {
    let id = validate_project_id(project_id)?;
    let origin = req.origin_url.trim();
    if origin.is_empty() || origin.starts_with('-') {
        return Err("Invalid origin URL".to_string());
    }
    let bare = repo_dir(data_dir, &id)?;
    let bare_exists = bare.is_dir()
        && run_git_cmd(Some(&bare), &["rev-parse", "--git-dir"], 10)
            .await
            .is_ok();

    if !bare_exists {
        if let Some(parent) = bare.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        let bare_str = bare.to_string_lossy().to_string();
        run_git_cmd(
            None,
            &["clone", "--bare", "--", origin, &bare_str],
            GIT_TRANSFER_TIMEOUT_SECS,
        )
        .await?;
        run_git_cmd(
            Some(&bare),
            &["config", "remote.origin.fetch", ORIGIN_FETCH_REFSPEC],
            10,
        )
        .await?;
        sync_loose_objects_to_disk(&bare).await?;
    } else {
        remove_unreadable_origin_refs(&bare)?;
        sync_loose_objects_to_disk(&bare).await?;
        configure_origin_remote(&bare, origin).await?;
        restore_empty_objects(&bare, ObjectSource::Origin(origin)).await?;
        run_git_cmd(Some(&bare), &["fetch", "origin"], GIT_TRANSFER_TIMEOUT_SECS).await?;
        if let Some(branch) = req.branch.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let valid = validate_branch_name(branch)?;
            let _ = fast_forward_branch_from_origin(&bare, valid).await?;
        }
    }

    list_project_refs(data_dir, &id).await
}

pub async fn sync_origin(
    data_dir: &Path,
    project_id: &str,
    req: WorkerRepoSyncReq,
) -> Result<WorkerRepoSyncResp, String> {
    let id = validate_project_id(project_id)?;
    let origin_url = req.origin_url.trim();
    if origin_url.is_empty() || origin_url.starts_with('-') {
        return Err("Invalid origin URL".to_string());
    }
    let base_branch = validate_branch_name(&req.base_branch)?;
    let bare = repo_dir(data_dir, &id)?;
    remove_unreadable_origin_refs(&bare)?;

    let listed = run_git_cmd(
        None,
        &["ls-remote", "--", origin_url],
        GIT_TRANSFER_TIMEOUT_SECS,
    )
    .await;
    let ready = match listed {
        Ok(remote_refs) => {
            let object_format = remote_refs.split_whitespace().next().and_then(object_format_of);
            ensure_bare_repo(&bare, object_format).await
        }
        Err(err) => Err(err),
    };
    if let Err(err) = ready {
        let origin = classify_origin_error(err);
        let refs = list_project_refs(data_dir, &id).await?;
        return Ok(WorkerRepoSyncResp { refs, origin });
    }

    sync_loose_objects_to_disk(&bare).await?;
    configure_origin_remote(&bare, origin_url).await?;

    let fetched = match restore_empty_objects(&bare, ObjectSource::Origin(origin_url)).await {
        Ok(()) => run_git_cmd(Some(&bare), &["fetch", "origin"], GIT_TRANSFER_TIMEOUT_SECS).await,
        Err(err) => Err(err),
    };
    if let Err(err) = fetched {
        let origin = classify_origin_error(err);
        let refs = list_project_refs(data_dir, &id).await?;
        return Ok(WorkerRepoSyncResp { refs, origin });
    }

    let origin = fast_forward_branch_from_origin(&bare, base_branch).await?;
    let refs = list_project_refs(data_dir, &id).await?;
    Ok(WorkerRepoSyncResp { refs, origin })
}

pub async fn push_branch_to_origin_in_repo(
    repo_path: &Path,
    branch: &str,
) -> Result<WorkerPushBranchResp, String> {
    let valid_branch = validate_branch_name(branch)?;
    if !is_thread_branch(valid_branch) {
        return Err(format!(
            "Refusing to push non-thread branch '{valid_branch}'"
        ));
    }
    if !repo_path.is_dir()
        || run_git_cmd(Some(repo_path), &["rev-parse", "--git-dir"], 10)
            .await
            .is_err()
    {
        return Err(format!("Git repository missing at '{}'", repo_path.display()));
    }
    run_git_cmd(Some(repo_path), &["remote", "get-url", "origin"], 10)
        .await
        .map_err(|_| format!("Repository at '{}' has no origin remote", repo_path.display()))?;

    let branch_ref = format!("refs/heads/{valid_branch}");
    let commit_spec = format!("{branch_ref}^{{commit}}");
    let pushed_sha = run_git_cmd(Some(repo_path), &["rev-parse", "--verify", &commit_spec], 10)
        .await
        .map_err(|e| format!("Branch '{valid_branch}' not found in repo: {e}"))?
        .trim()
        .to_string();

    let refspec = format!("{branch_ref}:{branch_ref}");
    run_git_cmd(
        Some(repo_path),
        &["push", "--force-with-lease", "origin", &refspec],
        GIT_TRANSFER_TIMEOUT_SECS,
    )
    .await?;

    Ok(WorkerPushBranchResp { pushed_sha })
}

pub async fn push_branch_to_origin(
    data_dir: &Path,
    project_id: &str,
    branch: &str,
) -> Result<WorkerPushBranchResp, String> {
    let id = validate_project_id(project_id)?;
    let valid_branch = validate_branch_name(branch)?;
    if !is_thread_branch(valid_branch) {
        return Err(format!(
            "Refusing to push non-thread branch '{valid_branch}'"
        ));
    }
    let bare = repo_dir(data_dir, &id)?;
    if !bare.is_dir() || run_git_cmd(Some(&bare), &["rev-parse", "--git-dir"], 10).await.is_err() {
        return Err(format!("Bare mirror missing for project '{id}'"));
    }
    push_branch_to_origin_in_repo(&bare, valid_branch).await
}

pub async fn apply_bundle(
    data_dir: &Path,
    project_id: &str,
    bundle_bytes: &[u8],
    base_branch: Option<&str>,
    base_sha: Option<&str>,
) -> Result<WorkerRefsResponse, String> {
    let id = validate_project_id(project_id)?;
    let bare = repo_dir(data_dir, &id)?;
    ensure_bare_repo(&bare, base_sha.and_then(object_format_of)).await?;
    sync_loose_objects_to_disk(&bare).await?;

    let in_use = checked_out_refs(&bare).await?;
    if !bundle_bytes.is_empty() {
        restore_empty_objects(&bare, ObjectSource::Bundle(bundle_bytes)).await?;
        // why: streaming via stdin avoids writing large temp bundles on a tight worker disk.
        let unbundled = run_git_with_stdin(
            Some(&bare),
            &["bundle", "unbundle", "--no-progress", "-"],
            bundle_bytes,
            GIT_TRANSFER_TIMEOUT_SECS,
        )
        .await
        .map_err(|e| format!("unbundle: {e}"))?;

        let mut updates = Vec::new();
        for line in unbundled.lines() {
            if let Some((sha, refname)) = line.split_once(' ') {
                let sha = sha.trim();
                let refname = refname.trim();
                if refname.starts_with("refs/")
                    && !refname.contains('\0')
                    && !in_use.contains(refname)
                    && validate_commit_ish(sha).is_ok()
                {
                    updates.extend_from_slice(b"update ");
                    updates.extend_from_slice(refname.as_bytes());
                    updates.push(0);
                    updates.extend_from_slice(sha.as_bytes());
                    updates.extend_from_slice(b"\0\0");
                }
            }
        }
        if !updates.is_empty() {
            run_git_with_stdin(
                Some(&bare),
                &["update-ref", "-z", "--stdin"],
                &updates,
                GIT_LOCAL_TIMEOUT_SECS,
            )
            .await?;
        }
    }

    if let Some(sha) = base_sha.map(str::trim).filter(|s| !s.is_empty()) {
        let valid_sha = validate_commit_ish(sha)?;
        let commit_spec = format!("{valid_sha}^{{commit}}");
        let has_commit = run_git_cmd(Some(&bare), &["cat-file", "-e", &commit_spec], 10)
            .await
            .is_ok();
        if !has_commit {
            return Err(format!(
                "Base commit '{valid_sha}' not found in bare repo after applying bundle"
            ));
        }
        if let Some(branch) = base_branch.map(str::trim).filter(|s| !s.is_empty()) {
            let valid_branch = validate_branch_name(branch)?;
            let target_ref = format!("refs/heads/{valid_branch}");
            if !in_use.contains(&target_ref) {
                run_git_cmd(Some(&bare), &["update-ref", &target_ref, valid_sha], 10).await?;
            }
        }
    }

    list_project_refs(data_dir, &id).await
}

pub async fn ensure_task_worktree(
    data_dir: &Path,
    project_id: &str,
    repo_slug: &str,
    branch: &str,
    base_sha: &str,
) -> Result<PathBuf, String> {
    let id = validate_project_id(project_id)?;
    let valid_branch = validate_branch_name(branch)?;
    let bare = repo_dir(data_dir, &id)?;
    if !bare.is_dir() {
        return Err(format!("Bare mirror missing for project '{id}'"));
    }
    let wt_path = worktree_path(data_dir, repo_slug, valid_branch)?;
    if wt_path.join(".git").exists()
        && run_git_cmd(Some(&wt_path), &["rev-parse", "--show-toplevel"], 10)
            .await
            .is_ok()
    {
        return Ok(wt_path);
    }

    if let Some(parent) = wt_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let _ = run_git_cmd(Some(&bare), &["worktree", "prune"], 10).await;
    if wt_path.exists() {
        let _ = fs::remove_dir_all(&wt_path);
    }

    let wt_str = wt_path.to_string_lossy().to_string();
    let branch_ref = format!("refs/heads/{valid_branch}");
    let branch_exists = run_git_cmd(
        Some(&bare),
        &["show-ref", "--verify", "--quiet", &branch_ref],
        10,
    )
    .await
    .is_ok();

    if branch_exists {
        run_git_cmd(
            Some(&bare),
            &["worktree", "add", "--force", &wt_str, valid_branch],
            GIT_TRANSFER_TIMEOUT_SECS,
        )
        .await?;
    } else {
        let start_ref = match base_sha.trim() {
            s if !s.is_empty() => validate_commit_ish(s)?.to_string(),
            _ => "HEAD".to_string(),
        };
        run_git_cmd(
            Some(&bare),
            &[
                "worktree",
                "add",
                "-b",
                valid_branch,
                &wt_str,
                &start_ref,
            ],
            GIT_TRANSFER_TIMEOUT_SECS,
        )
        .await?;
    }

    roger_workspace::cargo_seed::seed(&bare, &wt_path).await;

    Ok(wt_path)
}

pub async fn ensure_task_worktree_from_checkout(
    data_dir: &Path,
    checkout_path: &Path,
    repo_slug: &str,
    branch: &str,
    base_branch: Option<&str>,
    base_sha: &str,
    github_token: Option<&str>,
) -> Result<PathBuf, String> {
    let valid_branch = validate_branch_name(branch)?;
    if !checkout_path.is_dir()
        || run_git_cmd(Some(checkout_path), &["rev-parse", "--git-dir"], 10)
            .await
            .is_err()
    {
        return Err(format!(
            "Checkout path '{}' is not a valid git repository",
            checkout_path.display()
        ));
    }
    let wt_path = worktree_path(data_dir, repo_slug, valid_branch)?;
    if wt_path.join(".git").exists()
        && run_git_cmd(Some(&wt_path), &["rev-parse", "--show-toplevel"], 10)
            .await
            .is_ok()
    {
        return Ok(wt_path);
    }

    // why: sync_existing_checkout only fast-forwards when clean, preserving any uncommitted user files.
    let _ = roger_workspace::checkout::sync_existing_checkout(
        checkout_path,
        base_branch,
        github_token,
    )
    .await;

    if let Some(parent) = wt_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let _ = run_git_cmd(Some(checkout_path), &["worktree", "prune"], 10).await;
    if wt_path.exists() {
        let _ = fs::remove_dir_all(&wt_path);
    }

    let wt_str = wt_path.to_string_lossy().to_string();
    let branch_ref = format!("refs/heads/{valid_branch}");
    let branch_exists = run_git_cmd(
        Some(checkout_path),
        &["show-ref", "--verify", "--quiet", &branch_ref],
        10,
    )
    .await
    .is_ok();

    if branch_exists {
        let checked_out_branch = run_git_cmd(
            Some(checkout_path),
            &["symbolic-ref", "--short", "HEAD"],
            10,
        )
        .await
        .ok()
        .map(|s| s.trim().to_string());
        if checked_out_branch.as_deref() == Some(valid_branch) {
            run_git_cmd(
                Some(checkout_path),
                &["worktree", "add", "--detach", "--force", &wt_str, valid_branch],
                GIT_TRANSFER_TIMEOUT_SECS,
            )
            .await?;
        } else {
            run_git_cmd(
                Some(checkout_path),
                &["worktree", "add", "--force", &wt_str, valid_branch],
                GIT_TRANSFER_TIMEOUT_SECS,
            )
            .await?;
        }
    } else {
        let start_ref = resolve_checkout_start_ref(checkout_path, base_branch, base_sha).await?;
        run_git_cmd(
            Some(checkout_path),
            &[
                "worktree",
                "add",
                "-b",
                valid_branch,
                &wt_str,
                &start_ref,
            ],
            GIT_TRANSFER_TIMEOUT_SECS,
        )
        .await?;
    }

    roger_workspace::cargo_seed::seed(checkout_path, &wt_path).await;

    Ok(wt_path)
}

async fn resolve_checkout_start_ref(
    checkout_path: &Path,
    base_branch: Option<&str>,
    base_sha: &str,
) -> Result<String, String> {
    let trimmed_sha = base_sha.trim();
    if !trimmed_sha.is_empty() {
        let valid_sha = validate_commit_ish(trimmed_sha)?;
        let spec = format!("{valid_sha}^{{commit}}");
        if run_git_cmd(Some(checkout_path), &["cat-file", "-e", &spec], 10)
            .await
            .is_ok()
        {
            return Ok(valid_sha.to_string());
        }
    }
    if let Some(branch) = base_branch.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(valid_b) = validate_branch_name(branch) {
            let remote_ref = format!("refs/remotes/origin/{valid_b}");
            if run_git_cmd(
                Some(checkout_path),
                &["show-ref", "--verify", "--quiet", &remote_ref],
                10,
            )
            .await
            .is_ok()
            {
                return Ok(remote_ref);
            }
            let local_ref = format!("refs/heads/{valid_b}");
            if run_git_cmd(
                Some(checkout_path),
                &["show-ref", "--verify", "--quiet", &local_ref],
                10,
            )
            .await
            .is_ok()
            {
                return Ok(local_ref);
            }
        }
    }
    Ok("HEAD".to_string())
}

pub async fn worktree_head_and_dirty(worktree_dir: &Path) -> (Option<String>, bool) {
    if !worktree_dir.is_dir() {
        return (None, false);
    }
    let head = run_git_cmd(Some(worktree_dir), &["rev-parse", "HEAD"], 10)
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let dirty = run_git_cmd(Some(worktree_dir), &["status", "--porcelain"], 10)
        .await
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    (head, dirty)
}

pub async fn find_worktree_for_branch(
    data_dir: &Path,
    project_id: &str,
    branch: &str,
) -> Option<PathBuf> {
    let bare = repo_dir(data_dir, project_id).ok()?;
    let valid_branch = validate_branch_name(branch).ok()?;
    if !bare.is_dir() {
        return None;
    }
    let target_ref = format!("refs/heads/{valid_branch}");
    let list = run_git_cmd(Some(&bare), &["worktree", "list", "--porcelain"], 15)
        .await
        .ok()?;
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_branch: Option<String> = None;
    for line in list.lines().chain(std::iter::once("")) {
        if line.is_empty() {
            if cur_branch.as_deref() == Some(target_ref.as_str()) {
                if let Some(p) = cur_path.take() {
                    if p.is_dir() {
                        return Some(p);
                    }
                }
            }
            cur_path = None;
            cur_branch = None;
            continue;
        }
        if let Some(rest) = line.strip_prefix("worktree ") {
            cur_path = Some(PathBuf::from(rest.trim()));
        } else if let Some(rest) = line.strip_prefix("branch ") {
            cur_branch = Some(rest.trim().to_string());
        }
    }
    None
}

pub async fn commit_dirty_worktree(wt_path: &Path) -> Result<(), String> {
    if !wt_path.is_dir() {
        return Ok(());
    }
    let status = run_git_cmd(Some(wt_path), &["status", "--porcelain"], 15).await?;
    if !status.trim().is_empty() {
        run_git_cmd(Some(wt_path), &["add", "-A"], 30).await?;
        run_git_cmd(
            Some(wt_path),
            &[
                "-c",
                "user.name=Roger Worker",
                "-c",
                "user.email=worker@roger.local",
                "commit",
                "-m",
                "Roger worker changes",
            ],
            30,
        )
        .await?;
    }
    Ok(())
}

/// why: a worktree made from a linked checkout does not see what was sent to the bare mirror.
async fn ensure_commit(wt_path: &Path, mirror: &Path, sha: &str) -> Result<(), String> {
    let spec = format!("{sha}^{{commit}}");
    if run_git_cmd(Some(wt_path), &["cat-file", "-e", &spec], 10)
        .await
        .is_ok()
    {
        return Ok(());
    }
    let mirror = mirror.to_string_lossy();
    run_git_cmd(
        Some(wt_path),
        &["fetch", "--no-tags", &mirror, sha],
        GIT_TRANSFER_TIMEOUT_SECS,
    )
    .await
    .map(|_| ())
}

pub async fn take_branch(
    wt_path: &Path,
    mirror: &Path,
    branch: &str,
    sha: &str,
) -> Result<(), String> {
    let sha = validate_commit_ish(sha)?;
    let target_ref = format!("refs/heads/{}", validate_branch_name(branch)?);
    ensure_commit(wt_path, mirror, sha).await?;
    if checked_out_refs(wt_path).await?.contains(&target_ref) {
        return Ok(());
    }
    run_git_cmd(Some(wt_path), &["update-ref", &target_ref, sha], 10)
        .await
        .map(|_| ())
}

/// why: moving a branch under its worktree makes the next commit there undo what the move brought.
async fn checked_out_refs(repo: &Path) -> Result<HashSet<String>, String> {
    let list = run_git_cmd(Some(repo), &["worktree", "list", "--porcelain"], 15).await?;
    Ok(list
        .split("\n\n")
        .filter(|entry| !entry.lines().any(|line| line.starts_with("prunable")))
        .flat_map(str::lines)
        .filter_map(|line| line.strip_prefix("branch "))
        .map(|name| name.trim().to_string())
        .collect())
}

/// why: slices are merged on the machine holding the thread, so its next turn here must start from them.
pub async fn catch_up_worktree(wt_path: &Path, mirror: &Path, sha: &str) -> Result<(), String> {
    let sha = validate_commit_ish(sha)?;
    ensure_commit(wt_path, mirror, sha).await?;
    commit_dirty_worktree(wt_path).await?;
    let has_it = run_git_cmd(
        Some(wt_path),
        &["merge-base", "--is-ancestor", sha, "HEAD"],
        10,
    )
    .await
    .is_ok();
    if has_it {
        return Ok(());
    }
    let merged = run_git_cmd(
        Some(wt_path),
        &[
            "-c",
            "user.name=Roger Worker",
            "-c",
            "user.email=worker@roger.local",
            "merge",
            "--no-edit",
            sha,
        ],
        GIT_TRANSFER_TIMEOUT_SECS,
    )
    .await;
    if let Err(e) = merged {
        let _ = run_git_cmd(Some(wt_path), &["merge", "--abort"], 10).await;
        return Err(format!("bring merged work into this thread's folder: {e}"));
    }
    Ok(())
}

pub async fn merge_base_into_worktree(
    wt_path: &Path,
    repo_dir: &Path,
    base_sha: &str,
) -> Result<roger_workspace::git_diff::WorktreeBaseSyncOutcome, String> {
    if base_sha.trim().is_empty() {
        return Ok(roger_workspace::git_diff::WorktreeBaseSyncOutcome::UpToDate);
    }
    let sha = validate_commit_ish(base_sha)?;
    ensure_commit(wt_path, repo_dir, sha).await?;
    roger_workspace::git_diff::sync_worktree_with_base(wt_path, wt_path, sha, false).await
}

pub async fn export_task_bundle_at_path(
    wt_path: &Path,
    branch: &str,
    base_sha: Option<&str>,
    known_shas: &[String],
) -> Result<ExportBundleOutcome, String> {
    let valid_branch = validate_branch_name(branch)?;
    if !wt_path.is_dir() {
        return Err(format!("Task worktree not found: {}", wt_path.display()));
    }

    commit_dirty_worktree(wt_path).await?;

    let head_sha = run_git_cmd(Some(wt_path), &["rev-parse", "HEAD"], 10)
        .await?
        .trim()
        .to_string();

    let branch_ref = format!("refs/heads/{valid_branch}");
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for raw in base_sha
        .into_iter()
        .chain(known_shas.iter().map(String::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let valid = validate_commit_ish(raw)?;
        if seen.insert(valid.to_string()) {
            candidates.push(valid.to_string());
        }
    }

    if candidates.iter().any(|sha| sha == &head_sha) {
        return Ok(ExportBundleOutcome {
            head_sha,
            has_changes: false,
            bundle_bytes: Vec::new(),
        });
    }

    // why: a worktree made from a linked checkout keeps its branch there, not in the bare mirror.
    let present_bases = existing_commits(wt_path, &candidates).await;
    if !present_bases.is_empty() {
        let mut count_args: Vec<&str> = Vec::with_capacity(present_bases.len() + 4);
        count_args.extend(["rev-list", "--count", &branch_ref, "--not"]);
        count_args.extend(present_bases.iter().map(String::as_str));
        let ahead = run_git_cmd(Some(wt_path), &count_args, 10)
            .await
            .unwrap_or_default();
        if ahead.trim() == "0" {
            return Ok(ExportBundleOutcome {
                head_sha,
                has_changes: false,
                bundle_bytes: Vec::new(),
            });
        }
    }

    // why: streaming to stdout avoids writing large temp bundles on a tight worker disk.
    let mut bundle_args: Vec<&str> = Vec::with_capacity(present_bases.len() + 6);
    bundle_args.extend(["bundle", "create", "--quiet", "-", &branch_ref]);
    if !present_bases.is_empty() {
        bundle_args.push("--not");
        bundle_args.extend(present_bases.iter().map(String::as_str));
    }
    let bundle_bytes = match run_git_bytes(Some(wt_path), &bundle_args, GIT_TRANSFER_TIMEOUT_SECS).await
    {
        Ok(bytes) => bytes,
        Err(err) => {
            if err.to_ascii_lowercase().contains("empty bundle") {
                return Ok(ExportBundleOutcome {
                    head_sha,
                    has_changes: false,
                    bundle_bytes: Vec::new(),
                });
            }
            return Err(err);
        }
    };

    Ok(ExportBundleOutcome {
        head_sha,
        has_changes: !bundle_bytes.is_empty(),
        bundle_bytes,
    })
}

#[cfg(test)]
pub async fn export_task_bundle(
    data_dir: &Path,
    repo_slug: &str,
    branch: &str,
    base_sha: Option<&str>,
    known_shas: &[String],
) -> Result<ExportBundleOutcome, String> {
    let valid_branch = validate_branch_name(branch)?;
    let wt_path = worktree_path(data_dir, repo_slug, valid_branch)?;
    export_task_bundle_at_path(
        &wt_path,
        valid_branch,
        base_sha,
        known_shas,
    )
    .await
}

pub fn trash_worktree(data_dir: &Path, wt_path: &Path) -> Result<(), String> {
    let trashed = move_worktree_to_trash(&data_dir.join("worktrees"), wt_path)?;
    delete_trashed_in_background(trashed);
    Ok(())
}

pub async fn check_hub_has_worktree(
    wt_path: &Path,
    exported_sha: Option<&str>,
) -> Result<(), String> {
    let status = run_git_cmd(
        Some(wt_path),
        &["status", "--porcelain", "--untracked-files=all"],
        GIT_LOCAL_TIMEOUT_SECS,
    )
    .await?;
    if !status.trim().is_empty() {
        return Err("uncommitted changes".to_string());
    }
    let head = run_git_cmd(Some(wt_path), &["rev-parse", "HEAD"], 10).await?;
    let head = head.trim();
    if exported_sha == Some(head) {
        return Ok(());
    }
    let pushed = run_git_cmd(
        Some(wt_path),
        &["for-each-ref", "--count=1", "--contains", head, "refs/remotes"],
        GIT_LOCAL_TIMEOUT_SECS,
    )
    .await?;
    if pushed.trim().is_empty() {
        return Err("commits the hub does not have".to_string());
    }
    Ok(())
}

pub async fn cleanup_worktree_in_repo(
    data_dir: &Path,
    repo_path: &Path,
    branch: &str,
) -> Result<(), String> {
    let valid_branch = validate_branch_name(branch)?;
    if !repo_path.is_dir() {
        return Ok(());
    }

    let worktrees_root = data_dir.join("worktrees");
    let canon_root = fs::canonicalize(&worktrees_root).ok();
    let target_ref = format!("refs/heads/{valid_branch}");

    let list = run_git_cmd(Some(repo_path), &["worktree", "list", "--porcelain"], 15).await?;
    {
        let mut cur_path: Option<PathBuf> = None;
        let mut cur_branch: Option<String> = None;
        for line in list.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if cur_branch.as_deref() == Some(target_ref.as_str()) {
                    if let Some(wt_path) = cur_path.take() {
                        let is_managed_wt = canon_root
                            .as_ref()
                            .zip(fs::canonicalize(&wt_path).ok())
                            .is_some_and(|(root, canon)| canon.starts_with(root) && canon != *root);
                        if is_managed_wt {
                            trash_worktree(data_dir, &wt_path)?;
                        }
                    }
                }
                cur_path = None;
                cur_branch = None;
                continue;
            }
            if let Some(rest) = line.strip_prefix("worktree ") {
                cur_path = Some(PathBuf::from(rest.trim()));
            } else if let Some(rest) = line.strip_prefix("branch ") {
                cur_branch = Some(rest.trim().to_string());
            }
        }
    }

    run_git_cmd(Some(repo_path), &["worktree", "prune"], 10).await?;
    if run_git_cmd(
        Some(repo_path),
        &["show-ref", "--verify", "--quiet", &target_ref],
        10,
    )
    .await
    .is_ok()
    {
        if let Err(e) = run_git_cmd(Some(repo_path), &["branch", "-D", valid_branch], 10).await {
            eprintln!("[worker] kept branch {valid_branch}: {e}");
        }
    }

    Ok(())
}

pub async fn cleanup_worktree(
    data_dir: &Path,
    project_id: &str,
    branch: &str,
) -> Result<(), String> {
    let id = validate_project_id(project_id)?;
    let bare = repo_dir(data_dir, &id)?;
    cleanup_worktree_in_repo(data_dir, &bare, branch).await
}

pub fn read_worktree_file(worktree_dir: &Path, rel_path: &str) -> Result<String, String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        return Err("File path is required".to_string());
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        return Err("File path must be relative".to_string());
    }
    for comp in rel.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return Err("File path traversal is not allowed".to_string());
        }
    }
    let canon_root = fs::canonicalize(worktree_dir)
        .map_err(|e| format!("resolve worktree {}: {e}", worktree_dir.display()))?;
    let target = canon_root.join(rel);
    let canon_target = fs::canonicalize(&target)
        .map_err(|e| format!("resolve {}: {e}", rel.display()))?;
    if !canon_target.starts_with(&canon_root) {
        return Err("File path escapes worktree root".to_string());
    }
    let meta = fs::metadata(&canon_target).map_err(|e| format!("stat {}: {e}", rel.display()))?;
    if !meta.is_file() {
        return Err("Target path is not a file".to_string());
    }
    if meta.len() > MAX_READ_FILE_BYTES {
        return Err(format!("File exceeds max size of {MAX_READ_FILE_BYTES} bytes"));
    }
    fs::read_to_string(&canon_target).map_err(|e| format!("read {}: {e}", rel.display()))
}

pub fn read_worktree_image(worktree_dir: &Path, rel_path: &str) -> Result<(String, Vec<u8>), String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        return Err("File path is required".to_string());
    }
    if trimmed.contains('\0') {
        return Err("File path contains null byte".to_string());
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        return Err("File path must be relative".to_string());
    }
    for comp in rel.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err("File path traversal is not allowed".to_string());
        }
    }
    let canon_root = fs::canonicalize(worktree_dir)
        .map_err(|e| format!("resolve worktree {}: {e}", worktree_dir.display()))?;
    let target = canon_root.join(rel);
    let canon_target = fs::canonicalize(&target)
        .map_err(|e| format!("resolve {}: {e}", rel.display()))?;
    if !canon_target.starts_with(&canon_root) {
        return Err("File path escapes worktree root".to_string());
    }
    let meta = fs::metadata(&canon_target).map_err(|e| format!("stat {}: {e}", rel.display()))?;
    if !meta.is_file() {
        return Err("Target path is not a file".to_string());
    }
    let mime = match canon_target
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        _ => return Err("Unsupported image extension".to_string()),
    };
    if meta.len() > MAX_IMAGE_READ_BYTES {
        return Err(format!(
            "Image exceeds max size of {MAX_IMAGE_READ_BYTES} bytes"
        ));
    }
    let bytes = fs::read(&canon_target).map_err(|e| format!("read {}: {e}", rel.display()))?;
    Ok((mime.to_string(), bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn init_sample_repo(dir: &Path) -> String {
        fs::create_dir_all(dir).unwrap();
        run_git_cmd(Some(dir), &["init", "-b", "main"], 10).await.unwrap();
        run_git_cmd(Some(dir), &["config", "user.name", "Test"], 10).await.unwrap();
        run_git_cmd(Some(dir), &["config", "user.email", "test@example.com"], 10)
            .await
            .unwrap();
        fs::write(dir.join("README.md"), "hello\n").unwrap();
        run_git_cmd(Some(dir), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(Some(dir), &["commit", "-m", "init"], 10).await.unwrap();
        run_git_cmd(Some(dir), &["rev-parse", "HEAD"], 10)
            .await
            .unwrap()
            .trim()
            .to_string()
    }

    #[test]
    fn rejects_path_traversal_inputs() {
        assert!(validate_project_id("../evil").is_err());
        assert!(validate_project_id("a/b").is_err());
        assert!(validate_project_id("").is_err());
        assert!(validate_project_id("proj_1.2-ok").is_ok());

        let tmp = std::env::temp_dir().join(format!("roger-gs-trav-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("ok.txt"), "safe").unwrap();
        assert_eq!(read_worktree_file(&tmp, "ok.txt").unwrap(), "safe");
        assert!(read_worktree_file(&tmp, "../secret").is_err());
        assert!(read_worktree_file(&tmp, "/etc/passwd").is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn bundle_apply_worktree_export_and_cleanup_roundtrip() {
        let root = std::env::temp_dir().join(format!("roger-gs-rt-{}", Uuid::new_v4()));
        let hub_repo = root.join("hub");
        let worker_data = root.join("worker");
        let base_sha = init_sample_repo(&hub_repo).await;

        let init_bundle_path = root.join("init.bundle");
        let init_bundle_str = init_bundle_path.to_string_lossy().to_string();
        run_git_cmd(Some(&hub_repo), &["bundle", "create", &init_bundle_str, "--all"], 20)
            .await
            .unwrap();
        let init_bytes = fs::read(&init_bundle_path).unwrap();

        let refs = apply_bundle(&worker_data, "proj1", &init_bytes, Some("main"), Some(&base_sha))
            .await
            .unwrap();
        assert!(refs.has_repo);
        assert_eq!(refs.refs.get("refs/heads/main").map(String::as_str), Some(base_sha.as_str()));
        assert_eq!(list_cached_project_ids(&worker_data), vec!["proj1".to_string()]);

        let wt = ensure_task_worktree(&worker_data, "proj1", "hub", "roger/task-1", &base_sha)
            .await
            .unwrap();
        assert!(wt.join("README.md").is_file());

        let unchanged = export_task_bundle(
            &worker_data,
            "hub",
            "roger/task-1",
            Some(&base_sha),
            &[],
        )
        .await
        .unwrap();
        assert!(!unchanged.has_changes);
        assert!(unchanged.bundle_bytes.is_empty());

        fs::write(wt.join("worker.txt"), "from worker\n").unwrap();
        let exported = export_task_bundle(
            &worker_data,
            "hub",
            "roger/task-1",
            Some(&base_sha),
            &[],
        )
        .await
        .unwrap();
        assert!(exported.has_changes);
        assert!(!exported.bundle_bytes.is_empty());
        assert_ne!(exported.head_sha, base_sha);

        let back_bundle = root.join("back.bundle");
        fs::write(&back_bundle, &exported.bundle_bytes).unwrap();
        let back_str = back_bundle.to_string_lossy().to_string();
        run_git_cmd(
            Some(&hub_repo),
            &["fetch", &back_str, "refs/heads/roger/task-1:refs/heads/roger/task-1"],
            20,
        )
        .await
        .unwrap();
        let fetched_sha = run_git_cmd(Some(&hub_repo), &["rev-parse", "refs/heads/roger/task-1"], 10)
            .await
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(fetched_sha, exported.head_sha);

        cleanup_worktree(&worker_data, "proj1", "roger/task-1").await.unwrap();
        assert!(!wt.exists());
        let refs_after = list_project_refs(&worker_data, "proj1").await.unwrap();
        assert!(!refs_after.refs.contains_key("refs/heads/roger/task-1"));

        let _ = fs::remove_dir_all(&root);
    }

    async fn setup_fake_origin(root: &Path) -> (PathBuf, PathBuf, String) {
        let origin_bare = root.join("origin.git");
        let origin_str = origin_bare.to_string_lossy().to_string();
        run_git_cmd(None, &["init", "--bare", "-b", "main", &origin_str], 10)
            .await
            .unwrap();
        let work = root.join("origin-work");
        let base_sha = init_sample_repo(&work).await;
        run_git_cmd(Some(&work), &["remote", "add", "origin", &origin_str], 10)
            .await
            .unwrap();
        run_git_cmd(Some(&work), &["push", "-u", "origin", "main"], 10)
            .await
            .unwrap();
        (origin_bare, work, base_sha)
    }

    async fn commit_and_push(work: &Path, filename: &str, content: &str, msg: &str) -> String {
        fs::write(work.join(filename), content).unwrap();
        run_git_cmd(Some(work), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(Some(work), &["commit", "-m", msg], 10).await.unwrap();
        let sha = run_git_cmd(Some(work), &["rev-parse", "HEAD"], 10)
            .await
            .unwrap()
            .trim()
            .to_string();
        run_git_cmd(Some(work), &["push", "origin", "main"], 10)
            .await
            .unwrap();
        sha
    }

    #[tokio::test]
    async fn sync_origin_repairs_originless_bare_mirror() {
        let root = std::env::temp_dir().join(format!("roger-gs-repair-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");

        let bundle_path = root.join("init.bundle");
        let bundle_str = bundle_path.to_string_lossy().to_string();
        run_git_cmd(Some(&work), &["bundle", "create", &bundle_str, "--all"], 20)
            .await
            .unwrap();
        let bundle_bytes = fs::read(&bundle_path).unwrap();
        apply_bundle(&worker_data, "proj1", &bundle_bytes, Some("main"), Some(&base_sha))
            .await
            .unwrap();

        let bare = repo_dir(&worker_data, "proj1").unwrap();
        assert!(run_git_cmd(Some(&bare), &["remote", "get-url", "origin"], 10)
            .await
            .is_err());

        let new_sha = commit_and_push(&work, "advance.txt", "v2\n", "advance main").await;
        let origin_url = origin_bare.to_string_lossy().to_string();
        let resp = sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url: origin_url.clone(),
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();

        assert_eq!(
            resp.origin,
            OriginSync::FastForwarded {
                from: base_sha,
                to: new_sha.clone(),
            }
        );
        assert_eq!(
            resp.refs.refs.get("refs/heads/main").map(String::as_str),
            Some(new_sha.as_str())
        );
        let configured_url = run_git_cmd(Some(&bare), &["remote", "get-url", "origin"], 10)
            .await
            .unwrap();
        assert_eq!(configured_url.trim(), origin_url);
        let fetch_spec = run_git_cmd(Some(&bare), &["config", "--get", "remote.origin.fetch"], 10)
            .await
            .unwrap();
        assert_eq!(fetch_spec.trim(), ORIGIN_FETCH_REFSPEC);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sync_origin_leaves_an_up_to_date_mirror_config_untouched() {
        let root = std::env::temp_dir().join(format!("roger-gs-config-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, _work, base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");
        let sync_req = |origin_url: String| WorkerRepoSyncReq {
            origin_url,
            base_branch: "main".to_string(),
        };
        let origin_url = origin_bare.to_string_lossy().to_string();
        sync_origin(&worker_data, "proj1", sync_req(origin_url.clone()))
            .await
            .unwrap();

        // why: git fails every config write while this lock exists, at the same step as a full disk.
        let bare = repo_dir(&worker_data, "proj1").unwrap();
        fs::write(bare.join("config.lock"), "").unwrap();

        let again = sync_origin(&worker_data, "proj1", sync_req(origin_url.clone()))
            .await
            .unwrap();
        assert_eq!(again.origin, OriginSync::UpToDate { sha: base_sha });

        let moved = sync_origin(&worker_data, "proj1", sync_req(format!("{origin_url}/"))).await;
        assert!(moved.unwrap_err().contains("could not lock config file"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sha256_project_syncs_into_missing_and_empty_sha1_mirrors() {
        let root = std::env::temp_dir().join(format!("roger-gs-sha256-{}", Uuid::new_v4()));
        let hub_repo = root.join("hub");
        fs::create_dir_all(&hub_repo).unwrap();
        run_git_cmd(Some(&hub_repo), &["init", "-b", "main", "--object-format=sha256"], 10)
            .await
            .unwrap();
        let base_sha = init_sample_repo(&hub_repo).await;
        assert_eq!(base_sha.len(), 64);
        let bundle =
            run_git_bytes(Some(&hub_repo), &["bundle", "create", "-", "refs/heads/main"], 20)
                .await
                .unwrap();
        let sync_req = || WorkerRepoSyncReq {
            origin_url: hub_repo.to_string_lossy().to_string(),
            base_branch: "main".to_string(),
        };

        let worker_data = root.join("worker");
        for id in ["bundle-old", "sync-old"] {
            let bare = repo_dir(&worker_data, id).unwrap();
            ensure_bare_repo(&bare, Some("sha1")).await.unwrap();
        }
        for id in ["bundle-new", "bundle-old"] {
            let refs = apply_bundle(&worker_data, id, &bundle, Some("main"), Some(&base_sha))
                .await
                .unwrap();
            assert_eq!(refs.refs.get("refs/heads/main"), Some(&base_sha));
        }
        for id in ["sync-new", "sync-old"] {
            let synced = sync_origin(&worker_data, id, sync_req()).await.unwrap();
            assert_eq!(synced.refs.refs.get("refs/heads/main"), Some(&base_sha));
        }

        let bare = repo_dir(&worker_data, "bundle-old").unwrap();
        let blob = run_git_cmd(Some(&bare), &["rev-parse", "main:README.md"], 10).await.unwrap();
        let (prefix, name) = blob.trim().split_at(2);
        fs::create_dir_all(bare.join("objects").join(prefix)).unwrap();
        fs::write(bare.join("objects").join(prefix).join(name), "").unwrap();
        apply_bundle(&worker_data, "bundle-old", &bundle, Some("main"), Some(&base_sha))
            .await
            .unwrap();
        assert!(empty_loose_objects(&bare).unwrap().is_empty());

        let used_repo = root.join("used");
        let used_sha = init_sample_repo(&used_repo).await;
        let used_bundle =
            run_git_bytes(Some(&used_repo), &["bundle", "create", "-", "refs/heads/main"], 20)
                .await
                .unwrap();
        apply_bundle(&worker_data, "used", &used_bundle, Some("main"), Some(&used_sha))
            .await
            .unwrap();
        let err = apply_bundle(&worker_data, "used", &bundle, Some("main"), Some(&base_sha))
            .await
            .unwrap_err();
        assert!(err.contains("uses sha1 objects but the project uses sha256"), "{err}");
        let kept = sync_origin(&worker_data, "used", sync_req()).await.unwrap();
        assert!(matches!(kept.origin, OriginSync::Unreachable { .. }));
        assert_eq!(kept.refs.refs.get("refs/heads/main"), Some(&used_sha));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sync_and_seed_recover_from_unreadable_tracking_refs() {
        let root = std::env::temp_dir().join(format!("roger-gs-broken-ref-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, base_sha) = setup_fake_origin(&root).await;
        for branch in ["roger/live", "roger/gone"] {
            let refspec = format!("main:refs/heads/{branch}");
            run_git_cmd(Some(&work), &["push", "origin", &refspec], 10)
                .await
                .unwrap();
        }
        let worker_data = root.join("worker");
        let origin_url = origin_bare.to_string_lossy().to_string();
        let sync_req = || WorkerRepoSyncReq {
            origin_url: origin_url.clone(),
            base_branch: "main".to_string(),
        };
        sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
        run_git_cmd(Some(&work), &["push", "origin", ":refs/heads/roger/gone"], 10)
            .await
            .unwrap();

        let bare = repo_dir(&worker_data, "proj1").unwrap();
        let live_ref = "refs/remotes/origin/roger/live";
        let gone_ref = "refs/remotes/origin/roger/gone";
        let zero_sha = format!("{}\n", "0".repeat(40));

        for broken in [zero_sha.as_bytes(), b"".as_slice(), [0u8; 41].as_slice()] {
            fs::write(bare.join(live_ref), broken).unwrap();
            fs::write(bare.join(gone_ref), broken).unwrap();
            let synced = sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
            assert_eq!(synced.origin, OriginSync::UpToDate { sha: base_sha.clone() });
            assert_eq!(synced.refs.refs.get(live_ref), Some(&base_sha));
            assert!(!synced.refs.refs.contains_key(gone_ref));

            fs::write(bare.join(live_ref), broken).unwrap();
            let seeded = seed_from_origin(
                &worker_data,
                "proj1",
                WorkerSeedOriginReq {
                    origin_url: origin_url.clone(),
                    branch: Some("main".to_string()),
                },
            )
            .await
            .unwrap();
            assert_eq!(seeded.refs.get(live_ref), Some(&base_sha));
        }

        fs::write(bare.join("refs/heads/roger-local"), "").unwrap();
        assert!(sync_origin(&worker_data, "proj1", sync_req()).await.is_err());
        assert!(bare.join("refs/heads/roger-local").exists());

        let _ = fs::remove_dir_all(&root);
    }

    fn empty_object(bare: &Path, sha: &str) {
        let path = bare.join("objects").join(&sha[..2]).join(&sha[2..]);
        assert!(path.is_file(), "expected {sha} to be a loose object");
        fs::remove_file(&path).unwrap();
        fs::write(&path, "").unwrap();
    }

    async fn rev_parse(dir: &Path, spec: &str) -> String {
        run_git_cmd(Some(dir), &["rev-parse", "--verify", spec], 10)
            .await
            .unwrap()
            .trim()
            .to_string()
    }

    async fn assert_history_is_complete(bare: &Path, sha: &str) {
        assert!(empty_loose_objects(bare).unwrap().is_empty());
        run_git_cmd(Some(bare), &["rev-list", "--objects", "--quiet", sha], 10)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn sync_and_bundle_recover_from_empty_loose_objects() {
        let root = std::env::temp_dir().join(format!("roger-gs-empty-obj-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, _) = setup_fake_origin(&root).await;
        let base_sha = commit_and_push(&work, "second.txt", "v2\n", "second").await;
        let origin_url = origin_bare.to_string_lossy().to_string();
        let sync_req = || WorkerRepoSyncReq {
            origin_url: origin_url.clone(),
            base_branch: "main".to_string(),
        };
        let full_bundle = run_git_bytes(Some(&work), &["bundle", "create", "-", "main"], 20)
            .await
            .unwrap();

        for (idx, spec) in ["main", "main^{tree}", "main:second.txt", "main~1"]
            .into_iter()
            .enumerate()
        {
            let broken = rev_parse(&work, spec).await;
            for via_origin in [true, false] {
                let worker_data = root.join(format!("worker-{idx}-{via_origin}"));
                sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
                let bare = repo_dir(&worker_data, "proj1").unwrap();
                empty_object(&bare, &broken);
                let advertised = list_project_refs(&worker_data, "proj1").await.unwrap();
                assert!(advertised.has_repo && advertised.refs.is_empty());

                let refs = if via_origin {
                    let synced = sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
                    assert_eq!(synced.origin, OriginSync::UpToDate { sha: base_sha.clone() });
                    synced.refs
                } else {
                    apply_bundle(&worker_data, "proj1", &full_bundle, Some("main"), Some(&base_sha))
                        .await
                        .unwrap()
                };
                assert_eq!(refs.refs.get("refs/heads/main"), Some(&base_sha));
                assert_history_is_complete(&bare, &base_sha).await;
            }
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn lost_thread_commit_does_not_block_other_threads() {
        let root = std::env::temp_dir().join(format!("roger-gs-lost-obj-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, base_sha) = setup_fake_origin(&root).await;
        run_git_cmd(Some(&work), &["checkout", "-b", "roger/lost"], 10).await.unwrap();
        fs::write(work.join("lost.txt"), "lost\n").unwrap();
        run_git_cmd(Some(&work), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(Some(&work), &["commit", "-m", "lost"], 10).await.unwrap();
        let lost_sha = rev_parse(&work, "HEAD").await;
        run_git_cmd(Some(&work), &["push", "origin", "roger/lost"], 10).await.unwrap();
        let origin_url = origin_bare.to_string_lossy().to_string();
        let sync_req = || WorkerRepoSyncReq {
            origin_url: origin_url.clone(),
            base_branch: "main".to_string(),
        };
        let worker_data = root.join("worker");
        sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
        run_git_cmd(Some(&work), &["push", "origin", ":refs/heads/roger/lost"], 10)
            .await
            .unwrap();
        run_git_cmd(Some(&origin_bare), &["gc", "--prune=now"], 20).await.unwrap();

        let bare = repo_dir(&worker_data, "proj1").unwrap();
        empty_object(&bare, &lost_sha);
        let synced = sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
        assert_eq!(synced.origin, OriginSync::UpToDate { sha: base_sha.clone() });
        assert!(!synced.refs.refs.contains_key("refs/remotes/origin/roger/lost"));
        assert_history_is_complete(&bare, &base_sha).await;

        run_git_cmd(Some(&bare), &["fetch", &work.to_string_lossy(), "roger/lost:roger/lost"], 20)
            .await
            .unwrap();
        empty_object(&bare, &lost_sha);
        let synced = sync_origin(&worker_data, "proj1", sync_req()).await.unwrap();
        assert!(synced.refs.refs.is_empty());
        let full_bundle = run_git_bytes(Some(&work), &["bundle", "create", "-", "main"], 20)
            .await
            .unwrap();
        apply_bundle(&worker_data, "proj1", &full_bundle, Some("main"), Some(&base_sha))
            .await
            .unwrap();
        ensure_task_worktree(&worker_data, "proj1", "repo", "roger/other", &base_sha)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(bare.join("refs/heads/roger/lost")).unwrap().trim(),
            lost_sha
        );
        assert_eq!(empty_loose_objects(&bare).unwrap().len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sync_origin_fetches_and_fast_forwards_main() {
        let root = std::env::temp_dir().join(format!("roger-gs-ff-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");
        let origin_url = origin_bare.to_string_lossy().to_string();

        let first = sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url: origin_url.clone(),
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            first.origin,
            OriginSync::FastForwarded {
                from: String::new(),
                to: base_sha.clone(),
            }
        );

        let up_to_date = sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url: origin_url.clone(),
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            up_to_date.origin,
            OriginSync::UpToDate {
                sha: base_sha.clone(),
            }
        );

        let new_sha = commit_and_push(&work, "second.txt", "second\n", "second").await;
        let second = sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url,
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            second.origin,
            OriginSync::FastForwarded {
                from: base_sha,
                to: new_sha.clone(),
            }
        );
        assert_eq!(
            second.refs.refs.get("refs/heads/main").map(String::as_str),
            Some(new_sha.as_str())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sync_origin_reports_diverged_without_forcing_main() {
        let root = std::env::temp_dir().join(format!("roger-gs-div-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, _base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");
        let origin_url = origin_bare.to_string_lossy().to_string();

        sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url: origin_url.clone(),
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();

        let _remote_sha = commit_and_push(&work, "remote.txt", "remote\n", "remote commit").await;

        let local_clone = root.join("local-diverge");
        let bare = repo_dir(&worker_data, "proj1").unwrap();
        let bare_str = bare.to_string_lossy().to_string();
        let local_str = local_clone.to_string_lossy().to_string();
        run_git_cmd(None, &["clone", &bare_str, &local_str], 10)
            .await
            .unwrap();
        run_git_cmd(Some(&local_clone), &["config", "user.name", "Test"], 10)
            .await
            .unwrap();
        run_git_cmd(
            Some(&local_clone),
            &["config", "user.email", "test@example.com"],
            10,
        )
        .await
        .unwrap();
        fs::write(local_clone.join("local.txt"), "local\n").unwrap();
        run_git_cmd(Some(&local_clone), &["add", "-A"], 10)
            .await
            .unwrap();
        run_git_cmd(Some(&local_clone), &["commit", "-m", "local commit"], 10)
            .await
            .unwrap();
        let local_sha = run_git_cmd(Some(&local_clone), &["rev-parse", "HEAD"], 10)
            .await
            .unwrap()
            .trim()
            .to_string();
        run_git_cmd(Some(&local_clone), &["push", "origin", "main"], 10)
            .await
            .unwrap();

        let resp = sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url,
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();

        assert_eq!(
            resp.origin,
            OriginSync::Diverged {
                local_ahead: 1,
                remote_ahead: 1,
            }
        );
        assert_eq!(
            resp.refs.refs.get("refs/heads/main").map(String::as_str),
            Some(local_sha.as_str())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn push_branch_to_origin_pushes_thread_branch_and_rejects_main() {
        let root = std::env::temp_dir().join(format!("roger-gs-push-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, _work, base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");
        let origin_url = origin_bare.to_string_lossy().to_string();

        sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url,
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();

        let wt = ensure_task_worktree(&worker_data, "proj1", "repo", "roger/test-branch", &base_sha)
            .await
            .unwrap();
        fs::write(wt.join("thread.txt"), "branch work\n").unwrap();
        run_git_cmd(Some(&wt), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(
            Some(&wt),
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-m",
                "thread commit",
            ],
            10,
        )
        .await
        .unwrap();
        let expected_sha = run_git_cmd(Some(&wt), &["rev-parse", "HEAD"], 10)
            .await
            .unwrap()
            .trim()
            .to_string();

        let push_resp = push_branch_to_origin(&worker_data, "proj1", "roger/test-branch")
            .await
            .unwrap();
        assert_eq!(push_resp.pushed_sha, expected_sha);

        let origin_sha = run_git_cmd(
            Some(&origin_bare),
            &["rev-parse", "refs/heads/roger/test-branch"],
            10,
        )
        .await
        .unwrap()
        .trim()
        .to_string();
        assert_eq!(origin_sha, expected_sha);

        let err = push_branch_to_origin(&worker_data, "proj1", "main")
            .await
            .unwrap_err();
        assert!(err.contains("non-thread branch"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn live_roger_thread_branches_survive_sync_origin_and_seed_from_origin() {
        let root = std::env::temp_dir().join(format!("roger-gs-prune-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, work, base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");
        let origin_url = origin_bare.to_string_lossy().to_string();

        seed_from_origin(
            &worker_data,
            "proj1",
            WorkerSeedOriginReq {
                origin_url: origin_url.clone(),
                branch: Some("main".to_string()),
            },
        )
        .await
        .unwrap();

        let wt = ensure_task_worktree(&worker_data, "proj1", "repo", "roger/live-thread", &base_sha)
            .await
            .unwrap();
        fs::write(wt.join("wip.txt"), "wip\n").unwrap();
        run_git_cmd(Some(&wt), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(
            Some(&wt),
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-m",
                "wip",
            ],
            10,
        )
        .await
        .unwrap();
        let thread_sha = run_git_cmd(Some(&wt), &["rev-parse", "HEAD"], 10)
            .await
            .unwrap()
            .trim()
            .to_string();

        let new_main = commit_and_push(&work, "main-update.txt", "new\n", "main update").await;

        let sync_resp = sync_origin(
            &worker_data,
            "proj1",
            WorkerRepoSyncReq {
                origin_url: origin_url.clone(),
                base_branch: "main".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            sync_resp.refs.refs.get("refs/heads/roger/live-thread").map(String::as_str),
            Some(thread_sha.as_str())
        );
        assert_eq!(
            sync_resp.refs.refs.get("refs/heads/main").map(String::as_str),
            Some(new_main.as_str())
        );

        let seed_resp = seed_from_origin(
            &worker_data,
            "proj1",
            WorkerSeedOriginReq {
                origin_url,
                branch: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            seed_resp.refs.get("refs/heads/roger/live-thread").map(String::as_str),
            Some(thread_sha.as_str())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn export_bundle_uses_known_shas_and_writes_no_temp_bundle() {
        let root = std::env::temp_dir().join(format!("roger-gs-inc-{}", Uuid::new_v4()));
        let hub_repo = root.join("hub");
        let worker_data = root.join("worker");
        let _ = init_sample_repo(&hub_repo).await;

        let mut blob = vec![0u8; 512 * 1024];
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for b in &mut blob {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x & 0xff) as u8;
        }
        fs::write(hub_repo.join("history.bin"), &blob).unwrap();
        run_git_cmd(Some(&hub_repo), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(Some(&hub_repo), &["commit", "-m", "large history"], 10)
            .await
            .unwrap();
        let base_sha = run_git_cmd(Some(&hub_repo), &["rev-parse", "HEAD"], 10)
            .await
            .unwrap()
            .trim()
            .to_string();

        let init_bundle_path = root.join("init.bundle");
        let init_bundle_str = init_bundle_path.to_string_lossy().to_string();
        run_git_cmd(Some(&hub_repo), &["bundle", "create", &init_bundle_str, "--all"], 20)
            .await
            .unwrap();
        let init_bytes = fs::read(&init_bundle_path).unwrap();

        apply_bundle(&worker_data, "proj1", &init_bytes, Some("main"), Some(&base_sha))
            .await
            .unwrap();
        assert!(!worker_data.join("tmp").exists());

        let wt = ensure_task_worktree(&worker_data, "proj1", "hub", "roger/task-inc", &base_sha)
            .await
            .unwrap();
        fs::write(wt.join("small.txt"), "tiny change\n").unwrap();

        let missing_sha = "1111111111111111111111111111111111111111".to_string();
        let exported = export_task_bundle(
            &worker_data,
            "hub",
            "roger/task-inc",
            Some(&missing_sha),
            &[missing_sha.clone(), base_sha.clone()],
        )
        .await
        .unwrap();
        assert!(exported.has_changes);
        assert!(
            exported.bundle_bytes.len() < 32 * 1024,
            "expected incremental bundle, got {} bytes",
            exported.bundle_bytes.len()
        );
        assert!(!worker_data.join("tmp").exists());

        let back_bundle = root.join("back.bundle");
        fs::write(&back_bundle, &exported.bundle_bytes).unwrap();
        let back_str = back_bundle.to_string_lossy().to_string();
        run_git_cmd(
            Some(&hub_repo),
            &["fetch", &back_str, "refs/heads/roger/task-inc:refs/heads/roger/task-inc"],
            20,
        )
        .await
        .unwrap();
        let content = run_git_cmd(Some(&hub_repo), &["show", "roger/task-inc:small.txt"], 10)
            .await
            .unwrap();
        assert_eq!(content.trim(), "tiny change");

        let stale = temp_bundle_path(&worker_data, "export").unwrap();
        fs::write(&stale, b"stale").unwrap();
        cleanup_stale_temp_bundles(&worker_data);
        assert!(!stale.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn worktree_from_normal_checkout_preserves_dirty_user_files() {
        let root = std::env::temp_dir().join(format!("roger-gs-norm-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let (origin_bare, src_work, _base_sha) = setup_fake_origin(&root).await;
        let worker_data = root.join("worker");
        let checkout = root.join("coding/myrepo");

        let origin_str = origin_bare.to_string_lossy().to_string();
        let checkout_str = checkout.to_string_lossy().to_string();
        run_git_cmd(None, &["clone", &origin_str, &checkout_str], 20)
            .await
            .unwrap();

        fs::write(checkout.join("README.md"), "user dirty edit\n").unwrap();
        let v2_sha = commit_and_push(&src_work, "upstream.txt", "from origin\n", "upstream").await;

        let wt = ensure_task_worktree_from_checkout(
            &worker_data,
            &checkout,
            "myrepo",
            "roger/from-checkout",
            Some("main"),
            &v2_sha,
            None,
        )
        .await
        .unwrap();

        assert_eq!(
            fs::read_to_string(checkout.join("README.md")).unwrap(),
            "user dirty edit\n"
        );
        assert!(wt.join("upstream.txt").is_file());

        cleanup_worktree_in_repo(&worker_data, &checkout, "roger/from-checkout")
            .await
            .unwrap();
        assert!(!wt.exists());
        assert!(checkout.is_dir());
        assert_eq!(
            fs::read_to_string(checkout.join("README.md")).unwrap(),
            "user dirty edit\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_worktree_catches_up_with_work_merged_elsewhere_and_keeps_its_own() {
        let root = std::env::temp_dir().join(format!("roger-gs-catch-{}", Uuid::new_v4()));
        let holder = root.join("holder");
        let _ = init_sample_repo(&holder).await;
        let git = |dir: PathBuf, args: Vec<String>| async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            run_git_cmd(Some(&dir), &args, 20).await.unwrap().trim().to_string()
        };
        let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let wt = root.join("lead");
        git(
            holder.clone(),
            words(&format!("worktree add -b roger/lead {}", wt.display())),
        )
        .await;
        git(holder.clone(), words("checkout -b merged")).await;
        fs::write(holder.join("slice.txt"), "slice\n").unwrap();
        git(holder.clone(), words("add -A")).await;
        git(holder.clone(), words("commit -m slice")).await;
        let merged = git(holder.clone(), words("rev-parse HEAD")).await;

        fs::write(wt.join("own.txt"), "own\n").unwrap();
        catch_up_worktree(&wt, &holder, &merged).await.unwrap();
        assert!(wt.join("slice.txt").is_file());
        assert!(wt.join("own.txt").is_file());
        let head = git(wt.clone(), words("rev-parse HEAD")).await;
        catch_up_worktree(&wt, &holder, &merged).await.unwrap();
        assert_eq!(git(wt.clone(), words("rev-parse HEAD")).await, head);

        fs::write(holder.join("own.txt"), "other\n").unwrap();
        git(holder.clone(), words("add -A")).await;
        git(holder.clone(), words("commit -m clash")).await;
        let clash = git(holder.clone(), words("rev-parse HEAD")).await;
        assert!(catch_up_worktree(&wt, &holder, &clash).await.is_err());
        assert_eq!(git(wt.clone(), words("rev-parse HEAD")).await, head);
        assert_eq!(git(wt.clone(), words("status --porcelain")).await, "");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn sent_work_leaves_a_branch_in_use_alone_and_reaches_a_linked_checkout() {
        let root = std::env::temp_dir().join(format!("roger-gs-sent-{}", Uuid::new_v4()));
        let holder = root.join("holder");
        let worker = root.join("worker");
        let base = init_sample_repo(&holder).await;
        let linked = root.join("linked");
        let (holder_str, linked_str) = (holder.to_string_lossy(), linked.to_string_lossy());
        run_git_cmd(None, &["clone", &holder_str, &linked_str], 20)
            .await
            .unwrap();
        let bundle = |range: &'static [&'static str]| {
            let holder = holder.clone();
            async move {
                let mut args = vec!["bundle", "create", "--quiet", "-"];
                args.extend(range);
                run_git_bytes(Some(&holder), &args, 20).await.unwrap()
            }
        };
        run_git_cmd(Some(&holder), &["checkout", "-b", "roger/lead"], 10)
            .await
            .unwrap();
        let first = bundle(&["main", "roger/lead"]).await;
        apply_bundle(&worker, "proj1", &first, Some("main"), Some(&base))
            .await
            .unwrap();
        let wt = ensure_task_worktree(&worker, "proj1", "repo", "roger/lead", &base)
            .await
            .unwrap();
        fs::write(holder.join("slice.txt"), "slice\n").unwrap();
        run_git_cmd(Some(&holder), &["add", "-A"], 10).await.unwrap();
        run_git_cmd(Some(&holder), &["commit", "-m", "slice"], 10)
            .await
            .unwrap();
        let (merged, _) = worktree_head_and_dirty(&holder).await;
        let merged = merged.unwrap();

        let second = bundle(&["roger/lead"]).await;
        apply_bundle(&worker, "proj1", &second, Some("roger/lead"), Some(&merged))
            .await
            .unwrap();
        assert_eq!(worktree_head_and_dirty(&wt).await, (Some(base), false));

        let mirror = repo_dir(&worker, "proj1").unwrap();
        take_branch(&wt, &mirror, "roger/lead", &merged).await.unwrap();
        catch_up_worktree(&wt, &mirror, &merged).await.unwrap();
        assert_eq!(
            worktree_head_and_dirty(&wt).await,
            (Some(merged.clone()), false)
        );
        assert!(wt.join("slice.txt").is_file());

        take_branch(&linked, &mirror, "roger/slice", &merged).await.unwrap();
        let there = run_git_cmd(Some(&linked), &["rev-parse", "roger/slice"], 10)
            .await
            .unwrap();
        assert_eq!(there.trim(), merged);

        let _ = fs::remove_dir_all(&root);
    }
}
