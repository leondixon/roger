use crate::worker::protocol::{WorkerRefsResponse, WorkerSeedOriginReq};
use crate::workspace::git_diff::{slugify_worktree_segment, validate_branch_name};
use ring::digest::{digest, SHA256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

const MAX_READ_FILE_BYTES: u64 = 2 * 1024 * 1024;
const GIT_LOCAL_TIMEOUT_SECS: u64 = 30;
const GIT_TRANSFER_TIMEOUT_SECS: u64 = 120;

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

async fn run_git_cmd(dir: Option<&Path>, args: &[&str], timeout_secs: u64) -> Result<String, String> {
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

async fn ensure_bare_repo(bare: &Path) -> Result<(), String> {
    if bare.is_dir() && run_git_cmd(Some(bare), &["rev-parse", "--git-dir"], 10).await.is_ok() {
        return Ok(());
    }
    if let Some(parent) = bare.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let bare_str = bare.to_string_lossy().to_string();
    run_git_cmd(None, &["init", "--bare", &bare_str], GIT_LOCAL_TIMEOUT_SECS).await?;
    Ok(())
}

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
    } else {
        if run_git_cmd(Some(&bare), &["remote", "get-url", "origin"], 10)
            .await
            .is_ok()
        {
            run_git_cmd(Some(&bare), &["remote", "set-url", "origin", origin], 10).await?;
        } else {
            run_git_cmd(Some(&bare), &["remote", "add", "origin", origin], 10).await?;
        }
        if let Some(branch) = req.branch.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let valid = validate_branch_name(branch)?;
            let refspec = format!("+refs/heads/{valid}:refs/heads/{valid}");
            run_git_cmd(
                Some(&bare),
                &["fetch", "origin", &refspec],
                GIT_TRANSFER_TIMEOUT_SECS,
            )
            .await?;
        } else {
            run_git_cmd(
                Some(&bare),
                &["fetch", "--prune", "origin", "+refs/heads/*:refs/heads/*"],
                GIT_TRANSFER_TIMEOUT_SECS,
            )
            .await?;
        }
    }

    list_project_refs(data_dir, &id).await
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
    ensure_bare_repo(&bare).await?;

    if !bundle_bytes.is_empty() {
        let tmp_path = temp_bundle_path(data_dir, "incoming")?;
        tokio::fs::write(&tmp_path, bundle_bytes)
            .await
            .map_err(|e| format!("write bundle: {e}"))?;
        let tmp_str = tmp_path.to_string_lossy().to_string();
        let fetch_res = run_git_cmd(
            Some(&bare),
            &["fetch", "--force", &tmp_str, "+refs/*:refs/*"],
            GIT_TRANSFER_TIMEOUT_SECS,
        )
        .await;
        let _ = tokio::fs::remove_file(&tmp_path).await;
        fetch_res?;
    }

    if let (Some(branch), Some(sha)) = (
        base_branch.map(str::trim).filter(|s| !s.is_empty()),
        base_sha.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        let valid_branch = validate_branch_name(branch)?;
        let valid_sha = validate_commit_ish(sha)?;
        let commit_spec = format!("{valid_sha}^{{commit}}");
        if run_git_cmd(Some(&bare), &["cat-file", "-e", &commit_spec], 10)
            .await
            .is_ok()
        {
            let target_ref = format!("refs/heads/{valid_branch}");
            run_git_cmd(Some(&bare), &["update-ref", &target_ref, valid_sha], 10).await?;
        }
    }

    list_project_refs(data_dir, &id).await
}

async fn find_seed_source_worktree(bare: &Path, exclude: &Path) -> Option<PathBuf> {
    let out = run_git_cmd(Some(bare), &["worktree", "list", "--porcelain"], 10)
        .await
        .ok()?;
    let mut is_bare = false;
    let mut cur_path: Option<PathBuf> = None;
    for line in out.lines().chain(std::iter::once("")) {
        if line.is_empty() {
            if let Some(p) = cur_path.take() {
                if !is_bare && p != exclude && p.is_dir() {
                    return Some(p);
                }
            }
            is_bare = false;
            continue;
        }
        if let Some(rest) = line.strip_prefix("worktree ") {
            cur_path = Some(PathBuf::from(rest.trim()));
        } else if line == "bare" {
            is_bare = true;
        }
    }
    None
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
            GIT_LOCAL_TIMEOUT_SECS,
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
            GIT_LOCAL_TIMEOUT_SECS,
        )
        .await?;
    }

    if let Some(seed_src) = find_seed_source_worktree(&bare, &wt_path).await {
        crate::workspace::cargo_seed::seed(&seed_src, &wt_path).await;
    }

    Ok(wt_path)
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

pub async fn export_task_bundle_at_path(
    data_dir: &Path,
    project_id: &str,
    wt_path: &Path,
    branch: &str,
    base_sha: Option<&str>,
) -> Result<ExportBundleOutcome, String> {
    let id = validate_project_id(project_id)?;
    let valid_branch = validate_branch_name(branch)?;
    let bare = repo_dir(data_dir, &id)?;
    if !wt_path.is_dir() {
        return Err(format!("Task worktree not found: {}", wt_path.display()));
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

    let head_sha = run_git_cmd(Some(wt_path), &["rev-parse", "HEAD"], 10)
        .await?
        .trim()
        .to_string();

    let branch_ref = format!("refs/heads/{valid_branch}");
    let mut rev_range = branch_ref.clone();
    if let Some(base) = base_sha.map(str::trim).filter(|s| !s.is_empty()) {
        let valid_base = validate_commit_ish(base)?;
        if valid_base == head_sha {
            return Ok(ExportBundleOutcome {
                head_sha,
                has_changes: false,
                bundle_bytes: Vec::new(),
            });
        }
        let base_spec = format!("{valid_base}^{{commit}}");
        if run_git_cmd(Some(&bare), &["cat-file", "-e", &base_spec], 10)
            .await
            .is_ok()
        {
            let range = format!("{valid_base}..{branch_ref}");
            let ahead = run_git_cmd(Some(&bare), &["rev-list", "--count", &range], 10)
                .await
                .unwrap_or_default();
            if ahead.trim() == "0" {
                return Ok(ExportBundleOutcome {
                    head_sha,
                    has_changes: false,
                    bundle_bytes: Vec::new(),
                });
            }
            rev_range = range;
        }
    }

    let tmp_path = temp_bundle_path(data_dir, "export")?;
    let tmp_str = tmp_path.to_string_lossy().to_string();
    let create_res = run_git_cmd(
        Some(&bare),
        &["bundle", "create", &tmp_str, &rev_range],
        GIT_TRANSFER_TIMEOUT_SECS,
    )
    .await;
    if let Err(err) = create_res {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        if err.to_ascii_lowercase().contains("empty bundle") {
            return Ok(ExportBundleOutcome {
                head_sha,
                has_changes: false,
                bundle_bytes: Vec::new(),
            });
        }
        return Err(err);
    }

    let bundle_bytes = tokio::fs::read(&tmp_path)
        .await
        .map_err(|e| format!("read exported bundle: {e}"))?;
    let _ = tokio::fs::remove_file(&tmp_path).await;

    Ok(ExportBundleOutcome {
        head_sha,
        has_changes: !bundle_bytes.is_empty(),
        bundle_bytes,
    })
}

pub async fn export_task_bundle(
    data_dir: &Path,
    project_id: &str,
    repo_slug: &str,
    branch: &str,
    base_sha: Option<&str>,
) -> Result<ExportBundleOutcome, String> {
    let valid_branch = validate_branch_name(branch)?;
    let wt_path = worktree_path(data_dir, repo_slug, valid_branch)?;
    export_task_bundle_at_path(data_dir, project_id, &wt_path, valid_branch, base_sha).await
}

pub async fn cleanup_worktree(
    data_dir: &Path,
    project_id: &str,
    branch: &str,
) -> Result<(), String> {
    let id = validate_project_id(project_id)?;
    let valid_branch = validate_branch_name(branch)?;
    let bare = repo_dir(data_dir, &id)?;
    if !bare.is_dir() {
        return Ok(());
    }

    let worktrees_root = data_dir.join("worktrees");
    let canon_root = fs::canonicalize(&worktrees_root).ok();
    let target_ref = format!("refs/heads/{valid_branch}");

    if let Ok(list) = run_git_cmd(Some(&bare), &["worktree", "list", "--porcelain"], 15).await {
        let mut cur_path: Option<PathBuf> = None;
        let mut cur_branch: Option<String> = None;
        for line in list.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if cur_branch.as_deref() == Some(target_ref.as_str()) {
                    if let Some(wt_path) = cur_path.take() {
                        let p_str = wt_path.to_string_lossy().to_string();
                        let _ = run_git_cmd(
                            Some(&bare),
                            &["worktree", "remove", "--force", &p_str],
                            GIT_LOCAL_TIMEOUT_SECS,
                        )
                        .await;
                        if wt_path.exists() {
                            if let (Some(root), Ok(canon_wt)) =
                                (canon_root.as_ref(), fs::canonicalize(&wt_path))
                            {
                                if canon_wt.starts_with(root) && canon_wt != *root {
                                    let _ = fs::remove_dir_all(&canon_wt);
                                }
                            }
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

    let _ = run_git_cmd(Some(&bare), &["worktree", "prune"], 10).await;
    if run_git_cmd(
        Some(&bare),
        &["show-ref", "--verify", "--quiet", &target_ref],
        10,
    )
    .await
    .is_ok()
    {
        let _ = run_git_cmd(Some(&bare), &["branch", "-D", valid_branch], 10).await;
    }

    Ok(())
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

        let unchanged = export_task_bundle(&worker_data, "proj1", "hub", "roger/task-1", Some(&base_sha))
            .await
            .unwrap();
        assert!(!unchanged.has_changes);
        assert!(unchanged.bundle_bytes.is_empty());

        fs::write(wt.join("worker.txt"), "from worker\n").unwrap();
        let exported = export_task_bundle(&worker_data, "proj1", "hub", "roger/task-1", Some(&base_sha))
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
}
