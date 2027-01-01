use crate::gate_receipts::{self, ReceiptSource, TestedMerge};
use roger_backend_models::models::{
    GitDiffFile, GitDiffResponse, };
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration};
use tokio::process::Command;
use uuid::Uuid;

const MAX_DIFF_BYTES: usize = 200_000;
const MAX_CLASSIFIER_DIFF_BYTES: usize = 4_000_000;
const MAX_UNTRACKED_FILE_BYTES: u64 = 128_000;
const GIT_DIFF_TIMEOUT_SECS: u64 = 20;
const THREAD_BRANCH_PREFIX: &str = "roger/";
// why: threads created before the rename still sit on clankers/ branches.
const LEGACY_THREAD_BRANCH_PREFIX: &str = "clankers/";

pub async fn run_git_with_timeout(dir: &Path, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let mut cmd = Command::new("git");
    // why: reading status must not take the index lock from the user's own git commands.
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd.args(args)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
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

pub(super) async fn run_git(dir: &Path, args: &[&str]) -> Result<String, String> {
    run_git_with_timeout(dir, args, 6).await
}

async fn run_git_network(dir: &Path, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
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

pub use roger_protocol::BaseSyncOutcome;

pub async fn has_git_remote(repo_root: &Path, remote: &str) -> bool {
    run_git(repo_root, &["remote", "get-url", remote])
        .await
        .is_ok()
}

pub async fn get_origin_url(repo: &Path) -> Option<String> {
    run_git(repo, &["remote", "get-url", "origin"])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn sync_primary_base_with_origin(repo: &Path, base: &str) -> BaseSyncOutcome {
    let base = match validate_branch_name(base) {
        Ok(valid) => valid,
        Err(error) => return BaseSyncOutcome::FetchFailed { error },
    };

    if get_origin_url(repo).await.is_none() {
        return BaseSyncOutcome::NoOrigin;
    }

    if let Err(err) = run_git_network(repo, &["fetch", "origin", base], 30).await {
        if is_missing_remote_ref_error(&err) {
            return BaseSyncOutcome::UpToDate;
        }
        return BaseSyncOutcome::FetchFailed { error: err };
    }

    let remote_ref = format!("refs/remotes/origin/{base}");
    let remote_commit_spec = format!("{remote_ref}^{{commit}}");
    if run_git(repo, &["rev-parse", "--verify", "--quiet", &remote_commit_spec])
        .await
        .is_err()
    {
        return BaseSyncOutcome::UpToDate;
    }

    let local_ref = format!("refs/heads/{base}");
    let local_commit_spec = format!("{local_ref}^{{commit}}");
    if run_git(repo, &["rev-parse", "--verify", "--quiet", &local_commit_spec])
        .await
        .is_err()
    {
        return BaseSyncOutcome::FetchFailed {
            error: format!("Base branch '{base}' does not exist or has no commits"),
        };
    }

    let range = format!("{local_ref}...{remote_ref}");
    let counts_out = match run_git(repo, &["rev-list", "--left-right", "--count", &range]).await {
        Ok(out) => out,
        Err(error) => return BaseSyncOutcome::FetchFailed { error },
    };
    let Some((local_ahead, remote_ahead)) = parse_rev_list_ahead_behind(&counts_out) else {
        return BaseSyncOutcome::FetchFailed {
            error: format!(
                "Failed to parse divergence counts for '{base}' vs 'origin/{base}': {}",
                counts_out.trim()
            ),
        };
    };

    if remote_ahead == 0 {
        return BaseSyncOutcome::UpToDate;
    }

    if local_ahead > 0 {
        return BaseSyncOutcome::SkippedDiverged {
            ahead: local_ahead as u32,
            behind: remote_ahead as u32,
        };
    }

    let from = match run_git(repo, &["rev-parse", &local_ref]).await {
        Ok(s) => s.trim().to_string(),
        Err(error) => return BaseSyncOutcome::FetchFailed { error },
    };
    let to = match run_git(repo, &["rev-parse", &remote_ref]).await {
        Ok(s) => s.trim().to_string(),
        Err(error) => return BaseSyncOutcome::FetchFailed { error },
    };

    if current_git_branch(repo).await.as_deref() == Some(base) {
        let status = match run_git(repo, &["status", "--porcelain"]).await {
            Ok(s) => s,
            Err(error) => return BaseSyncOutcome::FetchFailed { error },
        };
        if !status.trim().is_empty() {
            return BaseSyncOutcome::SkippedDirty {
                behind: remote_ahead as u32,
            };
        }
        match run_git_with_timeout(repo, &["merge", "--ff-only", &remote_ref], 20).await {
            Ok(_) => BaseSyncOutcome::FastForwarded { from, to },
            Err(error) => BaseSyncOutcome::FetchFailed { error },
        }
    } else {
        let refspec = format!("refs/heads/{base}:refs/heads/{base}");
        match run_git_network(repo, &["fetch", "origin", &refspec], 30).await {
            Ok(_) => BaseSyncOutcome::FastForwarded { from, to },
            Err(error) => BaseSyncOutcome::FetchFailed { error },
        }
    }
}

pub async fn add_and_verify_origin(repo: &Path, origin_url: &str) -> Result<String, String> {
    let trimmed = origin_url.trim();
    if trimmed.is_empty() {
        return Err("Origin URL cannot be empty".to_string());
    }
    if trimmed.starts_with('-') {
        return Err(format!("Invalid origin URL: {trimmed}"));
    }

    run_git_network(repo, &["ls-remote", "--", trimmed], 30).await?;

    if has_git_remote(repo, "origin").await {
        run_git(repo, &["remote", "set-url", "origin", trimmed]).await?;
    } else {
        run_git(repo, &["remote", "add", "origin", trimmed]).await?;
    }

    Ok(trimmed.to_string())
}

pub async fn delete_remote_branch(repo: &Path, remote: &str, branch: &str) -> Result<(), String> {
    let valid_branch = validate_branch_name(branch)?;
    if !is_thread_branch(valid_branch) {
        return Err(format!(
            "Refusing to delete non-thread remote branch '{valid_branch}'"
        ));
    }

    if !has_git_remote(repo, remote).await {
        return Ok(());
    }

    match run_git_network(repo, &["push", remote, "--delete", valid_branch], 30).await {
        Ok(_) => Ok(()),
        Err(err) if err.to_ascii_lowercase().contains("remote ref does not exist") => Ok(()),
        Err(err) => Err(err),
    }
}

fn parse_rev_list_ahead_behind(out: &str) -> Option<(usize, usize)> {
    let mut parts = out.split_whitespace();
    let local_ahead = parts.next()?.parse::<usize>().ok()?;
    let remote_ahead = parts.next()?.parse::<usize>().ok()?;
    Some((local_ahead, remote_ahead))
}

fn is_missing_remote_ref_error(err: &str) -> bool {
    err.to_ascii_lowercase().contains("couldn't find remote ref")
}

enum OriginPreSync {
    SkippedNoRemote,
    UpToDate,
    FastForwarded,
    RemoteBranchMissing,
    Diverged {
        local_ahead: usize,
        remote_ahead: usize,
    },
    FetchFailed(String),
}

async fn sync_base_branch_with_origin(
    repo_root: &Path,
    base_branch: &str,
    remote: &str,
) -> OriginPreSync {
    if !has_git_remote(repo_root, remote).await {
        return OriginPreSync::SkippedNoRemote;
    }

    if let Err(err) = run_git_network(repo_root, &["fetch", remote, base_branch], 30).await {
        if is_missing_remote_ref_error(&err) {
            return OriginPreSync::RemoteBranchMissing;
        }
        return OriginPreSync::FetchFailed(err);
    }

    let remote_ref = format!("refs/remotes/{remote}/{base_branch}");
    let remote_commit_spec = format!("{remote_ref}^{{commit}}");
    if run_git(repo_root, &["rev-parse", "--verify", "--quiet", &remote_commit_spec])
        .await
        .is_err()
    {
        return OriginPreSync::RemoteBranchMissing;
    }

    let range = format!("refs/heads/{base_branch}...{remote_ref}");
    let counts_out = match run_git(repo_root, &["rev-list", "--left-right", "--count", &range]).await
    {
        Ok(out) => out,
        Err(err) => return OriginPreSync::FetchFailed(err),
    };
    let Some((local_ahead, remote_ahead)) = parse_rev_list_ahead_behind(&counts_out) else {
        return OriginPreSync::FetchFailed(format!(
            "Failed to parse divergence counts for '{base_branch}' vs '{remote}/{base_branch}': {}",
            counts_out.trim()
        ));
    };

    if remote_ahead == 0 {
        return OriginPreSync::UpToDate;
    }
    if local_ahead == 0 {
        return match run_git_with_timeout(repo_root, &["merge", "--ff-only", &remote_ref], 20).await
        {
            Ok(_) => OriginPreSync::FastForwarded,
            Err(err) => OriginPreSync::FetchFailed(format!(
                "Failed to fast-forward '{base_branch}' to '{remote}/{base_branch}': {err}"
            )),
        };
    }

    OriginPreSync::Diverged {
        local_ahead,
        remote_ahead,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushBaseBranchResult {
    pub base_branch: String,
    pub remote_name: String,
    pub synced_from_origin: bool,
    pub pushed_to_origin: bool,
    pub noop: bool,
}

async fn push_base(repo_root: &Path, base_branch: &str, args: &[&str]) -> Result<String, String> {
    gate_receipts::check_base_push(repo_root, base_branch).await?;
    let mut args = args.to_vec();
    if gate_receipts::is_hook_installed(repo_root).await {
        args.push("--no-verify");
    }
    run_git_network(repo_root, &args, 45).await
}

async fn record_tested_merge(repo_root: &Path, tested: TestedMerge) -> Result<(), String> {
    let from = resolve_commit(repo_root, "HEAD^1").await?;
    let to = resolve_commit(repo_root, "HEAD").await?;
    gate_receipts::record(repo_root, &from, &to, tested, ReceiptSource::App).await
}

pub async fn push_base_branch_to_origin(
    repo_dir: &Path,
    base_branch_hint: Option<&str>,
) -> Result<PushBaseBranchResult, String> {
    if !repo_dir.is_dir() {
        return Err(format!(
            "Repository directory not found: {}",
            repo_dir.display()
        ));
    }
    let repo_root_str = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|e| format!("Not a git repository: {e}"))?;
    let repo_root = PathBuf::from(repo_root_str.trim());
    let primary_cur_branch = current_git_branch(&repo_root).await;
    let base_branch = match base_branch_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => validate_branch_name(b)?.to_string(),
        None => primary_cur_branch
            .clone()
            .unwrap_or_else(|| "main".to_string()),
    };

    let base_commit_spec = format!("refs/heads/{base_branch}^{{commit}}");
    run_git(&repo_root, &["rev-parse", "--verify", "--quiet", &base_commit_spec])
        .await
        .map_err(|_| format!("Base branch '{base_branch}' does not exist or has no commits"))?;

    let remote = "origin";
    if !has_git_remote(&repo_root, remote).await {
        return Err(format!(
            "Repository has no '{remote}' remote configured to push '{base_branch}'"
        ));
    }

    let refspec = format!("refs/heads/{base_branch}:refs/heads/{base_branch}");
    if let Err(err) = run_git_network(&repo_root, &["fetch", remote, &base_branch], 30).await {
        if is_missing_remote_ref_error(&err) {
            run_git_network(&repo_root, &["push", "-u", remote, &refspec], 45)
                .await
                .map_err(|e| format!("`git push -u {remote} {base_branch}` failed: {e}"))?;
            return Ok(PushBaseBranchResult {
                base_branch,
                remote_name: remote.to_string(),
                synced_from_origin: false,
                pushed_to_origin: true,
                noop: false,
            });
        }
        return Err(format!("Failed to fetch {remote}/{base_branch}: {err}"));
    }

    let remote_ref = format!("refs/remotes/{remote}/{base_branch}");
    let remote_commit_spec = format!("{remote_ref}^{{commit}}");
    if run_git(&repo_root, &["rev-parse", "--verify", "--quiet", &remote_commit_spec])
        .await
        .is_err()
    {
        run_git_network(&repo_root, &["push", "-u", remote, &refspec], 45)
            .await
            .map_err(|e| format!("`git push -u {remote} {base_branch}` failed: {e}"))?;
        return Ok(PushBaseBranchResult {
            base_branch,
            remote_name: remote.to_string(),
            synced_from_origin: false,
            pushed_to_origin: true,
            noop: false,
        });
    }

    let range = format!("refs/heads/{base_branch}...{remote_ref}");
    let counts_out = run_git(&repo_root, &["rev-list", "--left-right", "--count", &range]).await?;
    let Some((local_ahead, remote_ahead)) = parse_rev_list_ahead_behind(&counts_out) else {
        return Err(format!(
            "Failed to compare '{base_branch}' with '{remote}/{base_branch}': {}",
            counts_out.trim()
        ));
    };

    if local_ahead == 0 && remote_ahead == 0 {
        return Ok(PushBaseBranchResult {
            base_branch,
            remote_name: remote.to_string(),
            synced_from_origin: false,
            pushed_to_origin: true,
            noop: true,
        });
    }

    if local_ahead == 0 && remote_ahead > 0 {
        let mut synced_from_origin = false;
        if primary_cur_branch.as_deref() == Some(base_branch.as_str()) {
            let status = run_git(&repo_root, &["status", "--porcelain"])
                .await
                .unwrap_or_default();
            if status.trim().is_empty()
                && run_git_with_timeout(&repo_root, &["merge", "--ff-only", &remote_ref], 20)
                    .await
                    .is_ok()
            {
                synced_from_origin = true;
            }
        }
        return Ok(PushBaseBranchResult {
            base_branch,
            remote_name: remote.to_string(),
            synced_from_origin,
            pushed_to_origin: true,
            noop: true,
        });
    }

    if local_ahead > 0 && remote_ahead > 0 {
        return Err(format!(
            "Local '{base_branch}' ({local_ahead} ahead) and '{remote}/{base_branch}' ({remote_ahead} ahead) have diverged. Reconcile locally (e.g. `git pull --rebase {remote} {base_branch}`) before retrying push."
        ));
    }

    push_base(&repo_root, &base_branch, &["push", remote, &refspec])
        .await
        .map_err(|e| format!("`git push {remote} {base_branch}` failed: {e}"))?;

    Ok(PushBaseBranchResult {
        base_branch,
        remote_name: remote.to_string(),
        synced_from_origin: false,
        pushed_to_origin: true,
        noop: false,
    })
}

async fn run_git_diff_cmd(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut full_args: Vec<&str> = vec![
        "-c",
        "core.quotePath=false",
        "-c",
        "diff.mnemonicPrefix=false",
        "-c",
        "diff.noprefix=false",
        "-c",
        "color.diff=false",
        "-c",
        "color.ui=false",
    ];
    full_args.extend_from_slice(args);
    run_git_with_timeout(dir, &full_args, GIT_DIFF_TIMEOUT_SECS).await
}

pub fn validate_branch_name(name: &str) -> Result<&str, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Branch name cannot be empty".to_string());
    }
    if trimmed.starts_with('-')
        || trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || trimmed.ends_with(".lock")
        || trimmed.contains("..")
        || trimmed.contains("@{")
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!("Invalid git branch name: {trimmed}"));
    }
    Ok(trimmed)
}

pub fn slugify_worktree_segment(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub async fn current_git_branch(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    run_git(dir, &["branch", "--show-current"])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn default_base_branch(repo_dir: &Path) -> Option<String> {
    if !repo_dir.is_dir() {
        return None;
    }
    if let Some(current) = current_git_branch(repo_dir)
        .await
        .filter(|b| !is_thread_branch(b))
    {
        if local_branch_exists(repo_dir, &current).await {
            return Some(current);
        }
    }
    if let Ok(origin_head) = run_git(
        repo_dir,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .await
    {
        let trimmed = origin_head.trim();
        let branch = trimmed.strip_prefix("origin/").unwrap_or(trimmed);
        if !branch.is_empty()
            && !is_thread_branch(branch)
            && local_branch_exists(repo_dir, branch).await
        {
            return Some(branch.to_string());
        }
    }
    for candidate in ["main", "master"] {
        if local_branch_exists(repo_dir, candidate).await {
            return Some(candidate.to_string());
        }
    }
    None
}

pub async fn is_git_repo(dir: &Path) -> bool {
    dir.is_dir() && run_git(dir, &["rev-parse", "--show-toplevel"]).await.is_ok()
}

pub fn is_thread_branch(branch: &str) -> bool {
    branch.starts_with(THREAD_BRANCH_PREFIX) || branch.starts_with(LEGACY_THREAD_BRANCH_PREFIX)
}

#[derive(Debug, Clone)]
pub struct CreatedWorktree {
    pub branch: String,
    pub path: PathBuf,
}

pub async fn local_branch_exists(repo_dir: &Path, branch: &str) -> bool {
    let Ok(valid) = validate_branch_name(branch) else {
        return false;
    };
    if !repo_dir.is_dir() {
        return false;
    }
    let spec = format!("refs/heads/{valid}^{{commit}}");
    run_git(repo_dir, &["rev-parse", "--verify", "--quiet", &spec])
        .await
        .is_ok()
}

pub async fn find_worktree_for_branch(repo_dir: &Path, branch: &str) -> Option<PathBuf> {
    let valid = validate_branch_name(branch).ok()?;
    let out = run_git(repo_dir, &["worktree", "list", "--porcelain"])
        .await
        .ok()?;
    let target_ref = format!("refs/heads/{valid}");
    let mut current_path: Option<PathBuf> = None;
    for line in out.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            current_path = Some(PathBuf::from(path.trim()));
        } else if let Some(b) = line.strip_prefix("branch ") {
            if b.trim() == target_ref {
                if let Some(path) = current_path.as_ref().filter(|p| p.is_dir()) {
                    return Some(path.clone());
                }
            }
        } else if line.trim().is_empty() {
            current_path = None;
        }
    }
    None
}

pub async fn attach_existing_branch_worktree(
    repo_dir: &Path,
    worktrees_root: &Path,
    repo_name: &str,
    branch: &str,
    hint: Option<&str>,
) -> Result<CreatedWorktree, String> {
    if !repo_dir.is_dir() {
        return Err(format!("Directory not found: {}", repo_dir.display()));
    }
    let valid = validate_branch_name(branch)?.to_string();
    let repo_root_str = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| {
            "Cannot create a worktree: selected folder is not a git repository".to_string()
        })?;
    let repo_root = PathBuf::from(repo_root_str.trim());
    if let Some(existing) = find_worktree_for_branch(&repo_root, &valid).await {
        let same_as_primary = match (
            std::fs::canonicalize(&existing),
            std::fs::canonicalize(&repo_root),
        ) {
            (Ok(a), Ok(b)) => a == b,
            _ => existing == repo_root,
        };
        if !same_as_primary {
            return Ok(CreatedWorktree {
                branch: valid,
                path: existing,
            });
        }
        return Err(format!(
            "Branch '{valid}' is currently checked out in the primary repository"
        ));
    }

    let repo_slug = slugify_worktree_segment(repo_name, "repo", 32);
    let hint_slug = slugify_worktree_segment(hint.unwrap_or(&valid), "chat", 36);
    let short_id: String = Uuid::new_v4().simple().to_string().chars().take(6).collect();
    let parent_dir = worktrees_root.join(&repo_slug);
    tokio::fs::create_dir_all(&parent_dir)
        .await
        .map_err(|e| format!("Failed to create worktrees directory: {e}"))?;
    let wt_path = parent_dir.join(format!("{hint_slug}-{short_id}"));
    let wt_path_str = wt_path.to_string_lossy().to_string();

    run_git_with_timeout(&repo_root, &["worktree", "add", &wt_path_str, &valid], 20).await?;

    crate::cargo_seed::seed(&repo_root, &wt_path).await;

    Ok(CreatedWorktree {
        branch: valid,
        path: wt_path,
    })
}

pub async fn create_git_worktree(
    repo_dir: &Path,
    worktrees_root: &Path,
    repo_name: &str,
    base_branch: Option<&str>,
    hint: Option<&str>,
) -> Result<CreatedWorktree, String> {
    if !repo_dir.is_dir() {
        return Err(format!("Directory not found: {}", repo_dir.display()));
    }
    let _ = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| "Cannot create a worktree: selected folder is not a git repository".to_string())?;

    let base_ref = match base_branch.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => {
            let valid = validate_branch_name(b)?;
            let commit_spec = format!("{valid}^{{commit}}");
            run_git(repo_dir, &["rev-parse", "--verify", "--quiet", &commit_spec])
                .await
                .map_err(|_| format!("Base branch '{valid}' has no commits or does not exist"))?;
            valid.to_string()
        }
        None => {
            run_git(repo_dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
                .await
                .map_err(|_| "Cannot create a worktree: repository has no commits yet".to_string())?;
            "HEAD".to_string()
        }
    };

    let repo_slug = slugify_worktree_segment(repo_name, "repo", 32);
    let hint_slug = slugify_worktree_segment(hint.unwrap_or(""), "chat", 36);
    let short_id: String = Uuid::new_v4().simple().to_string().chars().take(6).collect();
    let new_branch = format!("{THREAD_BRANCH_PREFIX}{hint_slug}-{short_id}");

    let parent_dir = worktrees_root.join(&repo_slug);
    tokio::fs::create_dir_all(&parent_dir)
        .await
        .map_err(|e| format!("Failed to create worktrees directory: {e}"))?;
    let wt_path = parent_dir.join(format!("{hint_slug}-{short_id}"));
    let wt_path_str = wt_path.to_string_lossy().to_string();

    run_git_with_timeout(
        repo_dir,
        &["worktree", "add", "-b", &new_branch, &wt_path_str, &base_ref],
        20,
    )
    .await?;

    crate::cargo_seed::seed(repo_dir, &wt_path).await;

    Ok(CreatedWorktree {
        branch: new_branch,
        path: wt_path,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeStrategy {
    #[default]
    Default,
    StashAndMerge,
    CommitWipAndMerge,
}

impl MergeStrategy {
    pub fn as_str(&self) -> &'static str {
        match self {
            MergeStrategy::Default => "default",
            MergeStrategy::StashAndMerge => "stash_and_merge",
            MergeStrategy::CommitWipAndMerge => "commit_wip_and_merge",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MergeWorktreeOptions {
    pub strategy: MergeStrategy,
    pub wip_commit_message: Option<String>,
    pub auto_push_to_origin: bool,
    pub tested: Option<TestedMerge>,
}

impl Default for MergeWorktreeOptions {
    fn default() -> Self {
        Self {
            strategy: MergeStrategy::Default,
            wip_commit_message: None,
            auto_push_to_origin: true,
            tested: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MergeBlockerCode {
    DirtyPrimary,
    MergeConflict,
    RepoInProgress,
    CheckoutFailed,
    WorktreeMissing,
    TaskRunning,
    RemoteDiverged,
    /// Conflict resolution stopped before the branch could be merged.
    ResolutionIncomplete,
    ChecksFailed,
    ChecksUnavailable,
    BaseBranchBroken,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MergeBlockerFile {
    pub path: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MergeBlockerInfo {
    pub code: MergeBlockerCode,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_progress_op: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<MergeBlockerFile>,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_strategies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Box<roger_protocol::MergeCheck>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeWorktreeResult {
    pub merged: bool,
    pub noop: bool,
    pub base_branch: String,
    pub source_branch: String,
    pub merge_commit: Option<String>,
    pub auto_committed: bool,
    pub cleaned_worktree: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_kept: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy_used: Option<String>,
    #[serde(default)]
    pub stashed_primary: bool,
    #[serde(default)]
    pub stash_restored: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stash_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wip_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default)]
    pub synced_from_origin: bool,
    #[serde(default)]
    pub pushed_to_origin: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum MergeWorktreeError {
    BadRequest(String),
    Conflict {
        message: String,
        blocker: MergeBlockerInfo,
    },
    Internal(String),
}

const MAX_BLOCKER_FILES: usize = 12;

fn parse_porcelain_blocker_files(status: &str) -> (Vec<MergeBlockerFile>, usize, bool) {
    let mut files = Vec::new();
    let mut total = 0usize;
    let mut has_unmerged = false;

    for line in status.lines() {
        if line.len() < 4 {
            continue;
        }
        let xy = &line[..2];
        if xy.contains('U') || xy == "AA" || xy == "DD" {
            has_unmerged = true;
        }
        let raw_path = line[3..].trim().trim_matches('"');
        if raw_path.is_empty() {
            continue;
        }
        total += 1;
        if files.len() < MAX_BLOCKER_FILES {
            let code = xy.trim();
            files.push(MergeBlockerFile {
                path: raw_path.to_string(),
                status: if code.is_empty() {
                    "M".to_string()
                } else {
                    code.to_string()
                },
            });
        }
    }

    (files, total, has_unmerged)
}

async fn detect_in_progress_git_op(repo_root: &Path) -> Option<&'static str> {
    let git_dir_raw = run_git(repo_root, &["rev-parse", "--git-dir"]).await.ok()?;
    let git_dir_trimmed = git_dir_raw.trim();
    if git_dir_trimmed.is_empty() {
        return None;
    }
    let git_dir = {
        let p = PathBuf::from(git_dir_trimmed);
        if p.is_absolute() {
            p
        } else {
            repo_root.join(p)
        }
    };
    if git_dir.join("MERGE_HEAD").exists() {
        Some("merge")
    } else if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some("rebase")
    } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
        Some("cherry-pick")
    } else if git_dir.join("REVERT_HEAD").exists() {
        Some("revert")
    } else if git_dir.join("BISECT_LOG").exists() {
        Some("bisect")
    } else {
        None
    }
}

/// The ref the branch will meet when it is merged: `origin/<base>` when local `<base>` is simply
/// behind it, because merging fast-forwards first.
pub async fn resolve_merge_base_ref(
    repo_dir: &Path,
    base_branch: &str,
    syncs_with_origin: bool,
    fetch: bool,
) -> String {
    if !syncs_with_origin || !has_git_remote(repo_dir, "origin").await {
        return base_branch.to_string();
    }
    if fetch {
        if let Err(e) = run_git_network(repo_dir, &["fetch", "origin", base_branch], 30).await {
            eprintln!("[git] could not fetch origin/{base_branch}, using the last known one: {e}");
        }
    }
    let local = format!("refs/heads/{base_branch}");
    let remote = format!("refs/remotes/origin/{base_branch}");
    let use_remote = run_git(repo_dir, &["merge-base", "--is-ancestor", &local, &remote])
        .await
        .is_ok()
        || (!local_branch_exists(repo_dir, base_branch).await
            && run_git(
                repo_dir,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{remote}^{{commit}}"),
                ],
            )
            .await
            .is_ok());
    if use_remote {
        format!("origin/{base_branch}")
    } else {
        base_branch.to_string()
    }
}

/// Files that would conflict if `branch` were merged into `base_ref`. Touches no checkout.
pub async fn find_merge_conflicts(
    repo_dir: &Path,
    base_ref: &str,
    branch: &str,
) -> Result<Vec<String>, String> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd.args([
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
        base_ref,
        branch,
    ])
    .current_dir(repo_dir)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .map_err(|_| "git command timed out".to_string())?
        .map_err(|e| format!("failed to run git: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(Vec::new()),
        // Git also exits 1 for some usage errors, which print no tree.
        Some(1) if !out.stdout.is_empty() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let mut files: Vec<String> = Vec::new();
            for path in stdout.split('\0').skip(1).map(str::trim) {
                if !path.is_empty() && !files.iter().any(|f| f == path) {
                    files.push(path.to_string());
                }
            }
            Ok(files)
        }
        _ => Err(format!(
            "Could not check for merge conflicts: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

pub fn merge_conflict_blocker(
    base_branch: &str,
    source_branch: &str,
    primary_branch: Option<String>,
    conflicts: &[String],
) -> MergeBlockerInfo {
    let preview: Vec<&str> = conflicts.iter().map(String::as_str).take(8).collect();
    MergeBlockerInfo {
        code: MergeBlockerCode::MergeConflict,
        summary: format!(
            "Merge conflict into '{base_branch}' in: {}. Nothing was merged and the worktree was kept intact.",
            preview.join(", ")
        ),
        primary_branch,
        base_branch: Some(base_branch.to_string()),
        source_branch: Some(source_branch.to_string()),
        in_progress_op: None,
        files: conflict_blocker_files(conflicts),
        total_files: conflicts.len(),
        suggested_strategies: vec!["rebase_in_thread".to_string()],
        checks: None,
    }
}

pub fn resolution_incomplete_blocker(
    base_branch: &str,
    source_branch: &str,
    conflicts: &[String],
    reason: String,
) -> MergeBlockerInfo {
    MergeBlockerInfo {
        code: MergeBlockerCode::ResolutionIncomplete,
        summary: reason,
        primary_branch: None,
        base_branch: Some(base_branch.to_string()),
        source_branch: Some(source_branch.to_string()),
        in_progress_op: None,
        files: conflict_blocker_files(conflicts),
        total_files: conflicts.len(),
        suggested_strategies: vec!["rebase_in_thread".to_string()],
        checks: None,
    }
}

fn conflict_blocker_files(conflicts: &[String]) -> Vec<MergeBlockerFile> {
    conflicts
        .iter()
        .take(MAX_BLOCKER_FILES)
        .map(|path| MergeBlockerFile {
            path: path.clone(),
            status: "U".to_string(),
        })
        .collect()
}

/// The git operation a worktree was left in the middle of, if any.
async fn unfinished_worktree_op(worktree_dir: &Path, status: &str) -> Option<String> {
    if let Some(op) = detect_in_progress_git_op(worktree_dir).await {
        return Some(format!("an unfinished git {op}"));
    }
    let (_, _, has_unmerged) = parse_porcelain_blocker_files(status);
    has_unmerged.then(|| "unresolved merge conflicts".to_string())
}

fn has_conflict_markers(content: &[u8]) -> bool {
    let has_line = |marker: &[u8]| {
        content
            .split(|b| *b == b'\n')
            .any(|line| line.starts_with(marker))
    };
    has_line(b"<<<<<<< ") && has_line(b">>>>>>> ")
}

/// Why a resolved worktree must not be merged as it stands, in words for the user.
pub async fn find_resolution_problem(
    worktree_dir: &Path,
    conflict_files: &[String],
) -> Result<Option<String>, String> {
    let status = run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
        .await
        .map_err(|e| format!("Failed to check worktree status: {e}"))?;
    if let Some(op) = unfinished_worktree_op(worktree_dir, &status).await {
        return Ok(Some(format!("The worktree still has {op}.")));
    }
    if !status.trim().is_empty() {
        return Ok(Some(
            "The worktree has changes that were not committed.".to_string(),
        ));
    }
    for path in conflict_files {
        match tokio::fs::read(worktree_dir.join(path)).await {
            Ok(content) if has_conflict_markers(&content) => {
                return Ok(Some(format!("Conflict markers are still in {path}.")));
            }
            Ok(_) => {}
            // Resolving a conflict may delete the file.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Failed to read {path}: {e}")),
        }
    }
    Ok(None)
}

async fn current_stash_oid(repo_root: &Path) -> Option<String> {
    run_git(repo_root, &["rev-parse", "--verify", "--quiet", "refs/stash"])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn restore_stash_safely(
    repo_root: &Path,
    orig_branch: Option<&str>,
    current_branch: &str,
    base_branch: &str,
) -> (bool, Option<String>, Option<String>) {
    // If the user started on a different branch (e.g. a feature branch), switch back before
    // popping their stash so their local WIP returns to the branch it came from.
    if let Some(orig) = orig_branch {
        if orig != current_branch {
            if let Err(err) = run_git_with_timeout(repo_root, &["checkout", orig], 15).await {
                return (
                    false,
                    Some("stash@{0}".to_string()),
                    Some(format!(
                        "Merged into '{base_branch}', but could not switch back to '{orig}' to restore your stash ({err}). Your stashed changes are preserved in stash@{{0}}."
                    )),
                );
            }
        }
    }

    match run_git_with_timeout(repo_root, &["stash", "pop"], 20).await {
        Ok(_) => (true, None, None),
        Err(_) => (
            false,
            Some("stash@{0}".to_string()),
            Some(format!(
                "Merged into '{base_branch}', but re-applying your stashed changes hit a conflict. Your stash is preserved in stash@{{0}} — resolve the conflicts or inspect with `git stash show -p stash@{{0}}`."
            )),
        ),
    }
}

async fn rollback_stash_after_failure(
    repo_root: &Path,
    orig_branch: Option<&str>,
    orig_head: Option<&str>,
    switched_branch: bool,
) -> Option<String> {
    if switched_branch {
        let target = orig_branch.or(orig_head);
        if let Some(t) = target {
            if run_git_with_timeout(repo_root, &["checkout", t], 15).await.is_err() {
                return Some(
                    "Your auto-stashed changes were kept intact in stash@{0}.".to_string(),
                );
            }
        }
    }
    if run_git_with_timeout(repo_root, &["stash", "pop"], 20).await.is_err() {
        return Some("Your auto-stashed changes were kept intact in stash@{0}.".to_string());
    }
    None
}

/// Puts the primary checkout back as it was before a merge that is not going to happen.
async fn restore_primary_after_failure(
    repo_root: &Path,
    orig_branch: Option<&str>,
    orig_head: Option<&str>,
    stashed: bool,
    switched_branch: bool,
) -> Option<String> {
    if stashed {
        return rollback_stash_after_failure(repo_root, orig_branch, orig_head, switched_branch)
            .await;
    }
    if switched_branch {
        if let Some(target) = orig_branch.or(orig_head) {
            if let Err(e) = run_git_with_timeout(repo_root, &["checkout", target], 15).await {
                return Some(format!(
                    "The primary checkout could not be switched back to '{target}': {e}."
                ));
            }
        }
    }
    None
}

fn is_missing_git_identity(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("please tell me who you are")
        || lower.contains("unable to auto-detect email")
        || lower.contains("empty ident name")
        || lower.contains("author identity unknown")
}

async fn run_git_commit_or_merge(dir: &Path, args: &[&str]) -> Result<String, String> {
    match run_git_with_timeout(dir, args, 20).await {
        Ok(out) => Ok(out),
        Err(err) if is_missing_git_identity(&err) => {
            let mut fallback = vec!["-c", "user.name=Roger", "-c", "user.email=roger@local"];
            fallback.extend_from_slice(args);
            run_git_with_timeout(dir, &fallback, 20).await
        }
        Err(err) => Err(err),
    }
}

pub async fn commit_all(worktree_dir: &Path, message: &str) -> Result<(), String> {
    if !worktree_has_uncommitted_files(worktree_dir).await? {
        return Ok(());
    }
    run_git(worktree_dir, &["add", "-A"]).await?;
    run_git_commit_or_merge(worktree_dir, &["commit", "--no-verify", "-m", message])
        .await
        .map(|_| ())
}

pub async fn resolve_commit(dir: &Path, rev: &str) -> Result<String, String> {
    let spec = format!("{rev}^{{commit}}");
    run_git(dir, &["rev-parse", "--verify", "--quiet", &spec])
        .await
        .map(|sha| sha.trim().to_string())
        .map_err(|_| format!("'{rev}' does not name a commit"))
}

pub async fn read_file_at(dir: &Path, rev: &str, path: &str) -> Result<Option<String>, String> {
    if run_git(dir, &["ls-tree", "--name-only", rev, "--", path])
        .await?
        .trim()
        .is_empty()
    {
        return Ok(None);
    }
    run_git(dir, &["show", &format!("{rev}:{path}")])
        .await
        .map(Some)
}

pub async fn files_changed_since_fork(
    dir: &Path,
    base: &str,
    head: &str,
) -> Result<Vec<String>, String> {
    let range = format!("{base}...{head}");
    let out = run_git(dir, &["diff", "--name-only", "--no-renames", "-z", &range]).await?;
    Ok(out
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

pub async fn is_ancestor(dir: &Path, ancestor: &str, of: &str) -> bool {
    run_git(dir, &["merge-base", "--is-ancestor", ancestor, of])
        .await
        .is_ok()
}

pub async fn unfinished_work(worktree_dir: &Path) -> Result<Option<String>, String> {
    let status = run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
        .await
        .map_err(|e| format!("Failed to check worktree status: {e}"))?;
    Ok(unfinished_worktree_op(worktree_dir, &status).await)
}

pub fn thread_commit_subject(title: &str, branch: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        format!("Changes from {branch}")
    } else {
        title.chars().take(120).collect()
    }
}

pub async fn commit_pending(worktree_dir: &Path, subject: &str) -> Result<(), String> {
    if !worktree_has_uncommitted_files(worktree_dir).await? {
        return Ok(());
    }
    run_git_with_timeout(worktree_dir, &["add", "-A"], 15)
        .await
        .map_err(|e| format!("Failed to stage worktree changes: {e}"))?;
    run_git_commit_or_merge(worktree_dir, &["commit", "-m", subject])
        .await
        .map(|_| ())
        .map_err(|e| format!("Failed to commit worktree changes: {e}"))
}

pub async fn add_detached_worktree(repo_dir: &Path, path: &Path, rev: &str) -> Result<(), String> {
    let path = path.to_string_lossy();
    run_git_with_timeout(repo_dir, &["worktree", "add", "--detach", &path, rev], 60)
        .await
        .map(|_| ())
}

pub async fn merge_into_worktree(worktree_dir: &Path, branch: &str) -> Result<(), String> {
    let branch = validate_branch_name(branch)?;
    if worktree_has_uncommitted_files(worktree_dir).await? {
        return Err("this thread has uncommitted changes".to_string());
    }
    if run_git_commit_or_merge(worktree_dir, &["merge", "--no-edit", "--no-verify", branch])
        .await
        .is_ok()
    {
        return Ok(());
    }
    run_git(worktree_dir, &["merge", "--abort"]).await?;
    Err("it conflicts with this thread's changes".to_string())
}

pub const TRASH_WORKTREES_DIR: &str = ".trash";

pub fn move_worktree_to_trash(worktrees_root: &Path, worktree_dir: &Path) -> Result<PathBuf, String> {
    let refuse = |why: &str| {
        Err(format!(
            "Refusing to remove {why}: {}",
            worktree_dir.display()
        ))
    };
    match (
        std::fs::canonicalize(worktrees_root),
        std::fs::canonicalize(worktree_dir),
    ) {
        (Ok(root), Ok(wt)) if wt.starts_with(&root) && wt != root => {}
        _ => return refuse("worktree outside managed worktrees root"),
    }
    if worktree_dir.join(".git").is_dir() {
        return refuse("a primary checkout");
    }
    let trash = worktrees_root.join(TRASH_WORKTREES_DIR);
    std::fs::create_dir_all(&trash).map_err(|e| format!("create {}: {e}", trash.display()))?;
    let target = trash.join(uuid::Uuid::new_v4().to_string());
    std::fs::rename(worktree_dir, &target)
        .map_err(|e| format!("Failed to remove worktree {}: {e}", worktree_dir.display()))?;
    Ok(target)
}

async fn delete_trashed(dir: &Path) {
    if let Err(e) = tokio::fs::remove_dir_all(dir).await {
        if dir.exists() {
            eprintln!("[git] failed to delete {}: {e}", dir.display());
        }
    }
}

pub fn delete_trashed_in_background(dir: PathBuf) {
    tokio::spawn(async move { delete_trashed(&dir).await });
}

pub async fn empty_worktree_trash(worktrees_root: &Path) {
    let Ok(entries) = std::fs::read_dir(worktrees_root.join(TRASH_WORKTREES_DIR)) else {
        return;
    };
    for entry in entries.flatten() {
        delete_trashed(&entry.path()).await;
    }
}

/// why: the rename is atomic, so an interrupted removal never leaves a half-deleted worktree that
/// git no longer knows.
pub async fn remove_git_worktree(
    repo_dir: &Path,
    worktrees_root: &Path,
    worktree_dir: &Path,
    wt_branch: Option<&str>,
) -> Result<(), String> {
    let trashed = if worktree_dir.exists() {
        Some(move_worktree_to_trash(worktrees_root, worktree_dir)?)
    } else {
        None
    };

    if repo_dir.is_dir() {
        let _ = run_git_with_timeout(repo_dir, &["worktree", "prune"], 10).await;
        if let Some(branch) = wt_branch.map(str::trim).filter(|b| is_thread_branch(b)) {
            let cur = current_git_branch(repo_dir).await;
            if cur.as_deref() != Some(branch) {
                let _ = run_git_with_timeout(repo_dir, &["branch", "-D", branch], 10).await;
            }
        }
    }

    if let Some(dir) = trashed {
        delete_trashed_in_background(dir);
    }
    Ok(())
}

#[expect(clippy::result_large_err, reason = "error carries structured response or conflict payload")]
pub async fn merge_worktree_to_base(
    repo_dir: &Path,
    worktrees_root: &Path,
    worktree_dir: &Path,
    wt_branch: &str,
    base_branch_hint: Option<&str>,
    commit_title: &str,
) -> Result<MergeWorktreeResult, MergeWorktreeError> {
    merge_worktree_to_base_with_options(
        repo_dir,
        worktrees_root,
        worktree_dir,
        wt_branch,
        base_branch_hint,
        commit_title,
        MergeWorktreeOptions::default(),
    )
    .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyMergedWorktreeInfo {
    pub repo_root: PathBuf,
    pub base_branch: String,
    pub source_branch: String,
    pub merge_commit: String,
}

/// Returns `true` when `git status --porcelain` output is empty OR consists solely of
/// unstaged working-tree deletions (` D ...`) — the exact signature left behind when
/// `git worktree remove --force` is killed mid-deletion. Any modified, staged, added,
/// renamed, or untracked file returns `false` so legitimate user/agent edits are never
/// mistaken for a half-deleted zombie worktree.
pub fn is_porcelain_only_unstaged_deletions_or_clean(porcelain: &str) -> bool {
    for line in porcelain.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(" D ") {
            return false;
        }
    }
    true
}

pub async fn is_half_deleted_worktree(worktree_dir: &Path) -> bool {
    run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
        .await
        .is_ok_and(|status| {
            !status.trim().is_empty() && is_porcelain_only_unstaged_deletions_or_clean(&status)
        })
}

/// Search `base_branch` for a Roger merge commit (`Merge '...' (<wt_branch>)`).
/// When `wt_branch` still exists as a local branch ref, requires the merge commit's
/// non-first parent (`^2+`) to exactly match `rev-parse refs/heads/<wt_branch>`,
/// guaranteeing that any new post-merge commits added to `wt_branch` are never
/// misclassified as already merged.
pub async fn find_roger_merge_commit(
    repo_root: &Path,
    base_branch: &str,
    wt_branch: &str,
) -> Option<String> {
    let wt_branch = validate_branch_name(wt_branch).ok()?;
    let base_branch = validate_branch_name(base_branch).ok()?;
    let suffix = format!("({wt_branch})");
    let branch_ref = format!("refs/heads/{wt_branch}^{{commit}}");
    let branch_tip = run_git(repo_root, &["rev-parse", "--verify", "--quiet", &branch_ref])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let log_out = run_git_with_timeout(
        repo_root,
        &[
            "log",
            base_branch,
            "--merges",
            "-n",
            "200",
            "--format=%H\t%P\t%s",
        ],
        10,
    )
    .await
    .ok()?;

    for line in log_out.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(commit_sha) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(parents_raw) = parts.next() else {
            continue;
        };
        let Some(subject) = parts.next().map(str::trim_end) else {
            continue;
        };
        if !subject.ends_with(&suffix) {
            continue;
        }
        let parents: Vec<&str> = parents_raw.split_whitespace().collect();
        if parents.len() < 2 {
            continue;
        }
        if let Some(ref tip) = branch_tip {
            if !parents[1..].contains(&tip.as_str()) {
                continue;
            }
        }
        let short = run_git(repo_root, &["rev-parse", "--short", commit_sha])
            .await
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| commit_sha.chars().take(7).collect());
        return Some(short);
    }
    None
}

/// Inspect whether `wt_branch` already landed in `base_branch` via a Roger merge commit
/// and `worktree_dir` is safe to finish cleaning up (missing, clean, or only unstaged
/// deletions left by an interrupted `git worktree remove` — or any state when
/// `allow_any_dirty_if_in_progress` is true during interrupted-merge reconciliation).
pub async fn detect_already_merged_zombie_worktree(
    repo_dir: &Path,
    worktree_dir: &Path,
    wt_branch: &str,
    base_branch_hint: Option<&str>,
    allow_any_dirty_if_in_progress: bool,
) -> Option<AlreadyMergedWorktreeInfo> {
    if !repo_dir.is_dir() {
        return None;
    }
    let wt_branch = validate_branch_name(wt_branch).ok()?.to_string();
    let repo_root_str = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .ok()?;
    let repo_root = PathBuf::from(repo_root_str.trim());
    let primary_cur_branch = current_git_branch(&repo_root).await;
    let base_branch = match base_branch_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => validate_branch_name(b).ok()?.to_string(),
        None => primary_cur_branch.unwrap_or_else(|| "main".to_string()),
    };
    if wt_branch == base_branch {
        return None;
    }
    let base_commit_spec = format!("{base_branch}^{{commit}}");
    run_git(&repo_root, &["rev-parse", "--verify", "--quiet", &base_commit_spec])
        .await
        .ok()?;

    let merge_commit = find_roger_merge_commit(&repo_root, &base_branch, &wt_branch).await?;

    if worktree_dir.is_dir() && !allow_any_dirty_if_in_progress {
        let wt_status =
            run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
                .await
                .ok()?;
        if !is_porcelain_only_unstaged_deletions_or_clean(&wt_status) {
            return None;
        }
    }

    Some(AlreadyMergedWorktreeInfo {
        repo_root,
        base_branch,
        source_branch: wt_branch,
        merge_commit,
    })
}

#[expect(clippy::result_large_err, reason = "error carries structured response or conflict payload")]
pub async fn merge_worktree_to_base_with_options(
    repo_dir: &Path,
    worktrees_root: &Path,
    worktree_dir: &Path,
    wt_branch: &str,
    base_branch_hint: Option<&str>,
    commit_title: &str,
    options: MergeWorktreeOptions,
) -> Result<MergeWorktreeResult, MergeWorktreeError> {
    if !repo_dir.is_dir() {
        return Err(MergeWorktreeError::BadRequest(format!(
            "Repository directory not found: {}",
            repo_dir.display()
        )));
    }
    let wt_branch = validate_branch_name(wt_branch)
        .map_err(MergeWorktreeError::BadRequest)?
        .to_string();

    let repo_root_str = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|e| MergeWorktreeError::BadRequest(format!("Not a git repository: {e}")))?;
    let repo_root = PathBuf::from(repo_root_str.trim());

    let primary_cur_branch = current_git_branch(&repo_root).await;
    let orig_head = run_git(&repo_root, &["rev-parse", "HEAD"])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let base_branch = match base_branch_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => validate_branch_name(b)
            .map_err(MergeWorktreeError::BadRequest)?
            .to_string(),
        None => primary_cur_branch
            .clone()
            .unwrap_or_else(|| "main".to_string()),
    };
    if wt_branch == base_branch {
        return Err(MergeWorktreeError::BadRequest(format!(
            "Worktree branch '{wt_branch}' is already the target base branch"
        )));
    }
    let base_commit_spec = format!("{base_branch}^{{commit}}");
    run_git(&repo_root, &["rev-parse", "--verify", "--quiet", &base_commit_spec])
        .await
        .map_err(|_| {
            MergeWorktreeError::BadRequest(format!(
                "Base branch '{base_branch}' does not exist or has no commits"
            ))
        })?;

    let strategy_used = if options.strategy == MergeStrategy::Default {
        None
    } else {
        Some(options.strategy.as_str().to_string())
    };

    let has_worktree_dir = !worktree_dir.as_os_str().is_empty();
    let branch_only_merge = !has_worktree_dir && local_branch_exists(&repo_root, &wt_branch).await;

    if !branch_only_merge && !worktree_dir.is_dir() {
        // If a prior merge already landed on base_branch and removed the directory right
        // before SQLite finalized, finish pruning/branch cleanup cleanly instead of failing.
        if let Some(existing_merge_sha) =
            find_roger_merge_commit(&repo_root, &base_branch, &wt_branch).await
        {
            let cleaned =
                remove_git_worktree(&repo_root, worktrees_root, worktree_dir, Some(&wt_branch))
                    .await
                    .is_ok();
            return Ok(MergeWorktreeResult {
                merged: true,
                noop: false,
                base_branch,
                source_branch: wt_branch,
                merge_commit: Some(existing_merge_sha),
                auto_committed: false,
                cleaned_worktree: cleaned,
                worktree_kept: None,
                strategy_used,
                stashed_primary: false,
                stash_restored: false,
                stash_ref: None,
                wip_commit: None,
                warning: None,
                synced_from_origin: false,
                pushed_to_origin: false,
                remote_name: None,
                push_error: None,
            });
        }
        let msg = format!(
            "Worktree directory no longer exists: {}",
            worktree_dir.display()
        );
        return Err(MergeWorktreeError::Conflict {
            message: msg.clone(),
            blocker: MergeBlockerInfo {
                code: MergeBlockerCode::WorktreeMissing,
                summary: msg,
                primary_branch: primary_cur_branch,
                base_branch: Some(base_branch),
                source_branch: Some(wt_branch),
                in_progress_op: None,
                files: vec![],
                total_files: 0,
                suggested_strategies: vec![],
                checks: None,
            },
        });
    }

    // Fast-path & zombie-worktree guard: inspect worktree status first.
    let early_wt_status = if branch_only_merge {
        String::new()
    } else {
        run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
            .await
            .map_err(|e| {
                MergeWorktreeError::Internal(format!("Failed to check worktree status: {e}"))
            })?
    };

    // Must run before anything commits, merges or removes the worktree: a worktree stopped
    // mid-rebase looks clean and even with its base, and staging it would commit conflict markers.
    if !branch_only_merge {
        if let Some(op) = unfinished_worktree_op(worktree_dir, &early_wt_status).await {
            let blocker = resolution_incomplete_blocker(
                &base_branch,
                &wt_branch,
                &[],
                format!("The worktree still has {op}."),
            );
            return Err(MergeWorktreeError::Conflict {
                message: blocker.summary.clone(),
                blocker,
            });
        }
    }

    // Defense-in-depth against half-deleted zombie worktrees left when an earlier
    // `git worktree remove --force` was interrupted after `git merge --no-ff` succeeded:
    // NEVER auto-commit unstaged deletions onto `base_branch`; finish cleanup instead.
    if !branch_only_merge && is_porcelain_only_unstaged_deletions_or_clean(&early_wt_status) {
        if let Some(existing_merge_sha) =
            find_roger_merge_commit(&repo_root, &base_branch, &wt_branch).await
        {
            let half_deleted = !early_wt_status.trim().is_empty();
            let cleaned = half_deleted
                && remove_git_worktree(&repo_root, worktrees_root, worktree_dir, Some(&wt_branch))
                    .await
                    .is_ok();
            return Ok(MergeWorktreeResult {
                merged: true,
                noop: false,
                base_branch,
                source_branch: wt_branch,
                merge_commit: Some(existing_merge_sha),
                auto_committed: false,
                cleaned_worktree: cleaned,
                worktree_kept: None,
                strategy_used,
                stashed_primary: false,
                stash_restored: false,
                stash_ref: None,
                wip_commit: None,
                warning: None,
                synced_from_origin: false,
                pushed_to_origin: false,
                remote_name: None,
                push_error: None,
            });
        }
    }

    // Fast-path: if the worktree has zero uncommitted/untracked changes AND zero commits ahead of
    // `base_branch`, clean up the unused worktree immediately without touching the primary checkout
    // (so local dirty edits on the primary checkout never block a no-op cleanup).
    if early_wt_status.trim().is_empty() {
        let range = format!("{base_branch}..{wt_branch}");
        let ahead_count = run_git(&repo_root, &["rev-list", "--count", &range])
            .await
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok());
        if ahead_count == Some(0) {
            return Ok(MergeWorktreeResult {
                merged: true,
                noop: true,
                base_branch,
                source_branch: wt_branch,
                merge_commit: None,
                auto_committed: false,
                cleaned_worktree: false,
                worktree_kept: None,
                strategy_used,
                stashed_primary: false,
                stash_restored: false,
                stash_ref: None,
                wip_commit: None,
                warning: None,
                synced_from_origin: false,
                pushed_to_origin: false,
                remote_name: None,
                push_error: None,
            });
        }
    }

    // Guard against merging or auto-stashing/committing while another git operation is active.
    if let Some(op) = detect_in_progress_git_op(&repo_root).await {
        let msg = format!(
            "Cannot merge yet: primary checkout has an unfinished git {op} in progress. Finish or abort it first, then retry."
        );
        return Err(MergeWorktreeError::Conflict {
            message: msg.clone(),
            blocker: MergeBlockerInfo {
                code: MergeBlockerCode::RepoInProgress,
                summary: msg,
                primary_branch: primary_cur_branch,
                base_branch: Some(base_branch),
                source_branch: Some(wt_branch),
                in_progress_op: Some(op.to_string()),
                files: vec![],
                total_files: 0,
                suggested_strategies: vec![],
                checks: None,
            },
        });
    }

    // Check primary checkout cleanliness and handle dirty primary according to the chosen strategy.
    let primary_status =
        run_git(&repo_root, &["-c", "core.quotePath=false", "status", "--porcelain"])
            .await
            .map_err(|e| MergeWorktreeError::Internal(format!("Failed to check git status: {e}")))?;
    let (primary_files, primary_total, has_unmerged) =
        parse_porcelain_blocker_files(&primary_status);

    if has_unmerged {
        let msg = "Cannot merge yet: primary checkout has unresolved merge conflicts. Resolve or abort them first, then retry.".to_string();
        return Err(MergeWorktreeError::Conflict {
            message: msg.clone(),
            blocker: MergeBlockerInfo {
                code: MergeBlockerCode::RepoInProgress,
                summary: msg,
                primary_branch: primary_cur_branch,
                base_branch: Some(base_branch),
                source_branch: Some(wt_branch),
                in_progress_op: Some("unresolved conflicts".to_string()),
                files: primary_files,
                total_files: primary_total,
                suggested_strategies: vec![],
                checks: None,
            },
        });
    }

    // Report known conflicts before asking the user to stash or commit their own changes.
    // Uncommitted worktree edits may settle them, so those wait for the check before merging.
    if early_wt_status.trim().is_empty() {
        let base_ref =
            resolve_merge_base_ref(&repo_root, &base_branch, options.auto_push_to_origin, false)
                .await;
        match find_merge_conflicts(&repo_root, &base_ref, &wt_branch).await {
            Ok(conflicts) if !conflicts.is_empty() => {
                let blocker = merge_conflict_blocker(
                    &base_branch,
                    &wt_branch,
                    primary_cur_branch,
                    &conflicts,
                );
                return Err(MergeWorktreeError::Conflict {
                    message: blocker.summary.clone(),
                    blocker,
                });
            }
            Ok(_) => {}
            // The merge itself still finds conflicts, for example on a git without `merge-tree`.
            Err(e) => eprintln!("[git] {e}"),
        }
    }

    let mut stashed_primary = false;
    let mut wip_commit: Option<String> = None;

    if primary_total > 0 {
        let on_label = primary_cur_branch.as_deref().unwrap_or("detached HEAD");
        match options.strategy {
            MergeStrategy::Default => {
                let mut suggested = vec!["stash_and_merge".to_string()];
                if primary_cur_branch.is_some() {
                    suggested.push("commit_wip_and_merge".to_string());
                }
                let file_word = if primary_total == 1 { "change" } else { "changes" };
                let msg = format!(
                    "Cannot merge yet: primary checkout on '{on_label}' has {primary_total} uncommitted {file_word}. Commit or stash them first."
                );
                return Err(MergeWorktreeError::Conflict {
                    message: msg.clone(),
                    blocker: MergeBlockerInfo {
                        code: MergeBlockerCode::DirtyPrimary,
                        summary: msg,
                        primary_branch: primary_cur_branch,
                        base_branch: Some(base_branch),
                        source_branch: Some(wt_branch),
                        in_progress_op: None,
                        files: primary_files,
                        total_files: primary_total,
                        suggested_strategies: suggested,
                        checks: None,
                    },
                });
            }
            MergeStrategy::StashAndMerge => {
                let prev_stash = current_stash_oid(&repo_root).await;
                let stash_msg = format!("roger: auto-stash before merging {wt_branch}");
                run_git_with_timeout(
                    &repo_root,
                    &["stash", "push", "--include-untracked", "-m", &stash_msg],
                    20,
                )
                .await
                .map_err(|e| {
                    MergeWorktreeError::Internal(format!(
                        "Failed to stash primary checkout changes: {e}"
                    ))
                })?;
                let next_stash = current_stash_oid(&repo_root).await;
                stashed_primary = next_stash.is_some() && next_stash != prev_stash;
            }
            MergeStrategy::CommitWipAndMerge => {
                if primary_cur_branch.is_none() {
                    let msg = "Cannot commit WIP on a detached HEAD. Use Stash & Merge instead."
                        .to_string();
                    return Err(MergeWorktreeError::Conflict {
                        message: msg.clone(),
                        blocker: MergeBlockerInfo {
                            code: MergeBlockerCode::DirtyPrimary,
                            summary: msg,
                            primary_branch: None,
                            base_branch: Some(base_branch),
                            source_branch: Some(wt_branch),
                            in_progress_op: None,
                            files: primary_files,
                            total_files: primary_total,
                            suggested_strategies: vec!["stash_and_merge".to_string()],
                            checks: None,
                        },
                    });
                }
                let wip_msg = options
                    .wip_commit_message
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        format!("WIP: save local changes on {on_label} before merging {wt_branch}")
                    });
                run_git_with_timeout(&repo_root, &["add", "-A"], 15)
                    .await
                    .map_err(|e| {
                        MergeWorktreeError::Internal(format!(
                            "Failed to stage primary checkout changes: {e}"
                        ))
                    })?;
                run_git_commit_or_merge(&repo_root, &["commit", "-m", &wip_msg])
                    .await
                    .map_err(|e| {
                        MergeWorktreeError::Internal(format!(
                            "Failed to commit WIP changes on '{on_label}': {e}"
                        ))
                    })?;
                wip_commit = run_git(&repo_root, &["rev-parse", "--short", "HEAD"])
                    .await
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
        }
    }

    // Ensure primary checkout is on `base_branch` (safe because primary tree is clean).
    let mut switched_branch = false;
    if primary_cur_branch.as_deref() != Some(base_branch.as_str()) {
        if let Err(e) = run_git_with_timeout(&repo_root, &["checkout", &base_branch], 15).await {
            let stash_note = if stashed_primary {
                rollback_stash_after_failure(
                    &repo_root,
                    primary_cur_branch.as_deref(),
                    orig_head.as_deref(),
                    false,
                )
                .await
            } else {
                None
            };
            let mut msg = format!("Failed to switch primary checkout to '{base_branch}': {e}");
            if let Some(note) = stash_note {
                msg.push(' ');
                msg.push_str(&note);
            }
            return Err(MergeWorktreeError::Conflict {
                message: msg.clone(),
                blocker: MergeBlockerInfo {
                    code: MergeBlockerCode::CheckoutFailed,
                    summary: msg,
                    primary_branch: primary_cur_branch,
                    base_branch: Some(base_branch),
                    source_branch: Some(wt_branch),
                    in_progress_op: None,
                    files: vec![],
                    total_files: 0,
                    suggested_strategies: vec![],
                    checks: None,
                },
            });
        }
        switched_branch = true;
    }

    // Pre-merge remote sync: fetch origin/<base_branch> and fast-forward when cleanly behind,
    // or pause BEFORE touching the worktree if local and remote have diverged.
    let mut has_origin = false;
    let mut synced_from_origin = false;
    let mut remote_branch_missing = false;
    let mut pre_sync_fetch_error: Option<String> = None;

    if options.auto_push_to_origin {
        match sync_base_branch_with_origin(&repo_root, &base_branch, "origin").await {
            OriginPreSync::SkippedNoRemote => {}
            OriginPreSync::UpToDate => {
                has_origin = true;
            }
            OriginPreSync::FastForwarded => {
                has_origin = true;
                synced_from_origin = true;
            }
            OriginPreSync::RemoteBranchMissing => {
                has_origin = true;
                remote_branch_missing = true;
            }
            OriginPreSync::FetchFailed(err) => {
                has_origin = true;
                pre_sync_fetch_error = Some(err);
            }
            OriginPreSync::Diverged {
                local_ahead,
                remote_ahead,
            } => {
                let stash_note = if stashed_primary {
                    rollback_stash_after_failure(
                        &repo_root,
                        primary_cur_branch.as_deref(),
                        orig_head.as_deref(),
                        switched_branch,
                    )
                    .await
                } else {
                    if switched_branch {
                        if let Some(target) = primary_cur_branch.as_deref().or(orig_head.as_deref())
                        {
                            let _ = run_git_with_timeout(&repo_root, &["checkout", target], 15)
                                .await;
                        }
                    }
                    None
                };
                let mut msg = format!(
                    "Cannot merge yet: local '{base_branch}' ({local_ahead} ahead) and 'origin/{base_branch}' ({remote_ahead} ahead) have diverged. Reconcile '{base_branch}' locally first, then retry."
                );
                if let Some(note) = stash_note {
                    msg.push(' ');
                    msg.push_str(&note);
                }
                return Err(MergeWorktreeError::Conflict {
                    message: msg.clone(),
                    blocker: MergeBlockerInfo {
                        code: MergeBlockerCode::RemoteDiverged,
                        summary: msg,
                        primary_branch: primary_cur_branch,
                        base_branch: Some(base_branch),
                        source_branch: Some(wt_branch),
                        in_progress_op: None,
                        files: vec![],
                        total_files: 0,
                        suggested_strategies: vec![],
                        checks: None,
                    },
                });
            }
        }
    }

    // Auto-stage and commit any uncommitted/untracked edits inside the worktree.
    let commit_subject = thread_commit_subject(commit_title, &wt_branch);

    let mut auto_committed = false;
    if !branch_only_merge {
        let wt_status =
            match run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
                .await
            {
                Ok(s) => s,
                Err(e) => {
                    if stashed_primary {
                        let _ = rollback_stash_after_failure(
                            &repo_root,
                            primary_cur_branch.as_deref(),
                            orig_head.as_deref(),
                            switched_branch,
                        )
                        .await;
                    } else if switched_branch {
                        if let Some(target) = primary_cur_branch.as_deref().or(orig_head.as_deref()) {
                            let _ = run_git_with_timeout(&repo_root, &["checkout", target], 15).await;
                        }
                    }
                    return Err(MergeWorktreeError::Internal(format!(
                        "Failed to check worktree status: {e}"
                    )));
                }
            };
        if !wt_status.trim().is_empty() {
            if let Err(e) = run_git_with_timeout(worktree_dir, &["add", "-A"], 15).await {
                if stashed_primary {
                    let _ = rollback_stash_after_failure(
                        &repo_root,
                        primary_cur_branch.as_deref(),
                        orig_head.as_deref(),
                        switched_branch,
                    )
                    .await;
                } else if switched_branch {
                    if let Some(target) = primary_cur_branch.as_deref().or(orig_head.as_deref()) {
                        let _ = run_git_with_timeout(&repo_root, &["checkout", target], 15).await;
                    }
                }
                return Err(MergeWorktreeError::Internal(format!(
                    "Failed to stage worktree changes: {e}"
                )));
            }
            if let Err(e) =
                run_git_commit_or_merge(worktree_dir, &["commit", "-m", &commit_subject]).await
            {
                if stashed_primary {
                    let _ = rollback_stash_after_failure(
                        &repo_root,
                        primary_cur_branch.as_deref(),
                        orig_head.as_deref(),
                        switched_branch,
                    )
                    .await;
                } else if switched_branch {
                    if let Some(target) = primary_cur_branch.as_deref().or(orig_head.as_deref()) {
                        let _ = run_git_with_timeout(&repo_root, &["checkout", target], 15).await;
                    }
                }
                return Err(MergeWorktreeError::Internal(format!(
                    "Failed to commit worktree changes: {e}"
                )));
            }
            auto_committed = true;
        }
    }

    // Check if the worktree branch actually has commits ahead of base_branch.
    let range = format!("{base_branch}..{wt_branch}");
    let ahead_count = run_git(&repo_root, &["rev-list", "--count", &range])
        .await
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if ahead_count == 0 {
        let (stash_restored, stash_ref, warning) = if stashed_primary {
            restore_stash_safely(
                &repo_root,
                primary_cur_branch.as_deref(),
                &base_branch,
                &base_branch,
            )
            .await
        } else {
            (false, None, None)
        };
        return Ok(MergeWorktreeResult {
            merged: true,
            noop: true,
            base_branch,
            source_branch: wt_branch,
            merge_commit: None,
            auto_committed,
            cleaned_worktree: false,
            worktree_kept: None,
            strategy_used,
            stashed_primary,
            stash_restored,
            stash_ref,
            wip_commit,
            warning,
            synced_from_origin,
            pushed_to_origin: false,
            remote_name: if has_origin {
                Some("origin".to_string())
            } else {
                None
            },
            push_error: None,
        });
    }

    let mut conflicts = match find_merge_conflicts(&repo_root, &base_branch, &wt_branch).await {
        Ok(conflicts) => conflicts,
        Err(e) => {
            eprintln!("[git] {e}");
            Vec::new()
        }
    };
    let mut merge_error: Option<String> = None;
    if conflicts.is_empty() {
        let merge_msg = format!("Merge '{commit_subject}' ({wt_branch})");
        if let Err(err) = run_git_commit_or_merge(
            &repo_root,
            &["merge", "--no-ff", "-m", &merge_msg, &wt_branch],
        )
        .await
        {
            conflicts = run_git(
                &repo_root,
                &["-c", "core.quotePath=false", "diff", "--name-only", "--diff-filter=U"],
            )
            .await
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
            let _ = run_git_with_timeout(&repo_root, &["merge", "--abort"], 15).await;
            merge_error = Some(err);
        }
    }
    if merge_error.is_some() || !conflicts.is_empty() {
        let restore_note = restore_primary_after_failure(
            &repo_root,
            primary_cur_branch.as_deref(),
            orig_head.as_deref(),
            stashed_primary,
            switched_branch,
        )
        .await;
        let mut blocker =
            merge_conflict_blocker(&base_branch, &wt_branch, primary_cur_branch, &conflicts);
        if conflicts.is_empty() {
            blocker.summary = format!(
                "Merge into '{base_branch}' failed ({}). Merge was aborted and the worktree was kept intact.",
                merge_error.unwrap_or_default()
            );
        }
        if let Some(note) = restore_note {
            blocker.summary.push(' ');
            blocker.summary.push_str(&note);
        }
        return Err(MergeWorktreeError::Conflict {
            message: blocker.summary.clone(),
            blocker,
        });
    }

    if let Some(tested) = options.tested {
        if let Err(e) = record_tested_merge(&repo_root, tested).await {
            eprintln!("[git] the tested merge of {wt_branch} has no receipt: {e}");
        }
    }

    let merge_commit = run_git(&repo_root, &["rev-parse", "--short", "HEAD"])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut pushed_to_origin = false;
    let mut push_error: Option<String> = None;
    let remote_name = if options.auto_push_to_origin && has_origin {
        Some("origin".to_string())
    } else {
        None
    };

    if options.auto_push_to_origin && has_origin {
        if let Some(fetch_err) = pre_sync_fetch_error {
            push_error = Some(format!(
                "Merged locally into '{base_branch}', but could not reach origin/{base_branch} to sync/push: {fetch_err}"
            ));
        } else {
            let refspec = format!("refs/heads/{base_branch}:refs/heads/{base_branch}");
            let push_args: Vec<&str> = if remote_branch_missing {
                vec!["push", "-u", "origin", &refspec]
            } else {
                vec!["push", "origin", &refspec]
            };
            match push_base(&repo_root, &base_branch, &push_args).await {
                Ok(_) => {
                    pushed_to_origin = true;
                }
                Err(err) => {
                    push_error = Some(format!(
                        "Merged locally into '{base_branch}', but `git push origin {base_branch}` failed: {err}"
                    ));
                }
            }
        }
    }

    let (stash_restored, stash_ref, warning) = if stashed_primary {
        restore_stash_safely(
            &repo_root,
            primary_cur_branch.as_deref(),
            &base_branch,
            &base_branch,
        )
        .await
    } else {
        (false, None, None)
    };

    Ok(MergeWorktreeResult {
        merged: true,
        noop: false,
        base_branch,
        source_branch: wt_branch,
        merge_commit,
        auto_committed,
        cleaned_worktree: false,
        worktree_kept: None,
        strategy_used,
        stashed_primary,
        stash_restored,
        stash_ref,
        wip_commit,
        warning,
        synced_from_origin,
        pushed_to_origin,
        remote_name,
        push_error,
    })
}

/// Moves a worktree without work of its own to the tip of its local base branch.
pub async fn fast_forward_worktree(worktree_dir: &Path, base_branch: &str) -> Result<(), String> {
    let base = validate_branch_name(base_branch)?;
    run_git(worktree_dir, &["merge", "--ff-only", base])
        .await
        .map(|_| ())
}

/// Whether the worktree's branch already includes everything on `base_branch`.
pub async fn contains_commit(worktree_dir: &Path, base_branch: &str) -> Result<bool, String> {
    let range = format!("HEAD..{}", validate_branch_name(base_branch)?);
    run_git(worktree_dir, &["rev-list", "--count", &range])
        .await
        .map(|count| count.trim() == "0")
}

pub async fn worktree_has_uncommitted_files(worktree_dir: &Path) -> Result<bool, String> {
    run_git(worktree_dir, &["status", "--porcelain"])
        .await
        .map(|status| !status.trim().is_empty())
        .map_err(|e| format!("Failed to check worktree status: {e}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeBaseSyncOutcome {
    UpToDate,
    FastForwarded { from: String, to: String },
    Merged { base_sha: String, merge_commit: String },
    SkippedDirty { base_sha: String },
    SkippedUnfinishedOp { op: String },
    SkippedDiverged { base_sha: String },
    Conflicted { base_sha: String, files: Vec<String> },
}

pub async fn rev_parse_sha(repo_dir: &Path, rev: &str) -> Result<String, String> {
    Ok(run_git(repo_dir, &["rev-parse", "--verify", rev])
        .await?
        .trim()
        .to_string())
}

pub async fn sync_worktree_with_base(
    repo_dir: &Path,
    worktree_dir: &Path,
    base_ref: &str,
    ff_only: bool,
) -> Result<WorktreeBaseSyncOutcome, String> {
    let base_sha = run_git(worktree_dir, &["rev-parse", "--verify", base_ref])
        .await?
        .trim()
        .to_string();

    if contains_commit(worktree_dir, &base_sha).await? {
        return Ok(WorktreeBaseSyncOutcome::UpToDate);
    }

    if let Some(op) = unfinished_work(worktree_dir).await? {
        return Ok(WorktreeBaseSyncOutcome::SkippedUnfinishedOp { op });
    }

    if worktree_has_uncommitted_files(worktree_dir).await? {
        return Ok(WorktreeBaseSyncOutcome::SkippedDirty { base_sha });
    }

    let head_sha = run_git(worktree_dir, &["rev-parse", "HEAD"])
        .await?
        .trim()
        .to_string();

    if is_ancestor(worktree_dir, &head_sha, &base_sha).await {
        return match run_git_with_timeout(worktree_dir, &["merge", "--ff-only", &base_sha], 20)
            .await
        {
            Ok(_) => Ok(WorktreeBaseSyncOutcome::FastForwarded {
                from: head_sha,
                to: base_sha,
            }),
            Err(_) => {
                let _ = run_git(worktree_dir, &["merge", "--abort"]).await;
                Ok(WorktreeBaseSyncOutcome::Conflicted {
                    base_sha,
                    files: Vec::new(),
                })
            }
        };
    }

    if ff_only {
        return Ok(WorktreeBaseSyncOutcome::SkippedDiverged { base_sha });
    }

    let files = find_merge_conflicts(repo_dir, &base_sha, &head_sha).await?;
    if !files.is_empty() {
        return Ok(WorktreeBaseSyncOutcome::Conflicted { base_sha, files });
    }

    match run_git_commit_or_merge(
        worktree_dir,
        &["merge", "--no-edit", "--no-verify", &base_sha],
    )
    .await
    {
        Ok(_) => {
            let merge_commit = run_git(worktree_dir, &["rev-parse", "HEAD"])
                .await?
                .trim()
                .to_string();
            Ok(WorktreeBaseSyncOutcome::Merged {
                base_sha,
                merge_commit,
            })
        }
        Err(_) => {
            let _ = run_git(worktree_dir, &["merge", "--abort"]).await;
            Ok(WorktreeBaseSyncOutcome::Conflicted {
                base_sha,
                files: Vec::new(),
            })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChangesCheck {
    pub has_changes: bool,
    pub base_ref: String,
    pub missing_base_branch: Option<String>,
}

async fn resolve_exact_base_ref(repo_root: &Path, name: &str) -> Option<String> {
    let local_spec = format!("refs/heads/{name}^{{commit}}");
    if run_git(repo_root, &["rev-parse", "--verify", "--quiet", &local_spec])
        .await
        .is_ok()
    {
        return Some(name.to_string());
    }
    let remote_spec = format!("refs/remotes/origin/{name}^{{commit}}");
    if run_git(repo_root, &["rev-parse", "--verify", "--quiet", &remote_spec])
        .await
        .is_ok()
    {
        return Some(format!("origin/{name}"));
    }
    let direct_spec = format!("{name}^{{commit}}");
    if run_git(repo_root, &["rev-parse", "--verify", "--quiet", &direct_spec])
        .await
        .is_ok()
    {
        return Some(name.to_string());
    }
    None
}

async fn resolve_freshest_branch_ref(repo_root: &Path, name: &str) -> Option<String> {
    let local_ref = format!("refs/heads/{name}");
    let remote_ref = format!("refs/remotes/origin/{name}");
    let local_sha = run_git(
        repo_root,
        &["rev-parse", "--verify", "--quiet", &format!("{local_ref}^{{commit}}")],
    )
    .await
    .ok()
    .map(|s| s.trim().to_string());
    let remote_sha = run_git(
        repo_root,
        &["rev-parse", "--verify", "--quiet", &format!("{remote_ref}^{{commit}}")],
    )
    .await
    .ok()
    .map(|s| s.trim().to_string());

    match (local_sha, remote_sha) {
        (Some(local), Some(remote)) => {
            if local != remote
                && run_git(repo_root, &["merge-base", "--is-ancestor", &local_ref, &remote_ref])
                    .await
                    .is_ok()
            {
                Some(format!("origin/{name}"))
            } else {
                Some(name.to_string())
            }
        }
        (Some(_), None) => Some(name.to_string()),
        (None, Some(_)) => Some(format!("origin/{name}")),
        (None, None) => {
            let direct_spec = format!("{name}^{{commit}}");
            run_git(repo_root, &["rev-parse", "--verify", "--quiet", &direct_spec])
                .await
                .ok()
                .map(|_| name.to_string())
        }
    }
}

async fn resolve_verification_base_ref(
    repo_root: &Path,
    base_branch: &str,
    branch: &str,
    fallback_default_branch: Option<&str>,
) -> Result<(String, Option<String>), String> {
    if let Some(resolved) = resolve_exact_base_ref(repo_root, base_branch).await {
        return Ok((resolved, None));
    }

    let mut candidates: Vec<String> = Vec::with_capacity(6);
    let mut push_candidate = |cand: String| {
        let trimmed = cand.trim();
        if !trimmed.is_empty()
            && trimmed != base_branch
            && trimmed != branch
            && !candidates.iter().any(|existing| existing == trimmed)
        {
            candidates.push(trimmed.to_string());
        }
    };

    if let Some(default_hint) = fallback_default_branch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| validate_branch_name(s).ok())
    {
        push_candidate(default_hint.to_string());
    }

    if let Ok(symref) = run_git(
        repo_root,
        &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
    {
        let trimmed = symref.trim();
        let normalized = trimmed.strip_prefix("origin/").unwrap_or(trimmed);
        push_candidate(normalized.to_string());
    }

    push_candidate("main".to_string());
    push_candidate("master".to_string());

    if let Some(current) = current_git_branch(repo_root).await {
        if !is_thread_branch(&current) {
            push_candidate(current);
        }
    }

    for candidate in candidates {
        if let Some(resolved) = resolve_freshest_branch_ref(repo_root, &candidate).await {
            return Ok((resolved, Some(base_branch.to_string())));
        }
    }

    Err(format!(
        "Base branch '{base_branch}' no longer exists and no default branch (e.g. 'main' or 'origin/main') could be found to verify against — review Diff or close without merging"
    ))
}

pub async fn branch_changes_already_in_base(repo_root: &Path, base_ref: &str, branch: &str) -> bool {
    let base_tree_spec = format!("{base_ref}^{{tree}}");
    let Ok(base_tree) = run_git(repo_root, &["rev-parse", "--verify", "--quiet", &base_tree_spec]).await else {
        return false;
    };
    let base_tree = base_tree.trim();
    if base_tree.is_empty() {
        return false;
    }
    match run_git(
        repo_root,
        &["merge-tree", "--write-tree", "--no-messages", base_ref, branch],
    )
    .await
    {
        Ok(out) => out.lines().next().map(str::trim) == Some(base_tree),
        Err(_) => false,
    }
}

pub async fn check_worktree_repo_changes(
    repo_dir: &Path,
    worktree_dir: &Path,
    wt_branch: &str,
    base_branch_hint: Option<&str>,
    fallback_default_branch: Option<&str>,
) -> Result<RepoChangesCheck, String> {
    if !repo_dir.is_dir() {
        return Err(format!(
            "Repository directory not found: {}",
            repo_dir.display()
        ));
    }
    if !worktree_dir.is_dir() {
        return Err(format!(
            "Worktree directory no longer exists: {}",
            worktree_dir.display()
        ));
    }
    let wt_branch = validate_branch_name(wt_branch)?.to_string();

    let wt_status =
        run_git(worktree_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
            .await
            .map_err(|e| format!("Failed to check worktree status: {e}"))?;
    if !wt_status.trim().is_empty() {
        return Ok(RepoChangesCheck {
            has_changes: true,
            base_ref: base_branch_hint
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("main")
                .to_string(),
            missing_base_branch: None,
        });
    }

    let repo_root_str = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|e| format!("Not a git repository: {e}"))?;
    let repo_root = PathBuf::from(repo_root_str.trim());

    let base_branch = match base_branch_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => validate_branch_name(b)?.to_string(),
        None => current_git_branch(&repo_root)
            .await
            .unwrap_or_else(|| "main".to_string()),
    };

    if wt_branch == base_branch {
        return Ok(RepoChangesCheck {
            has_changes: false,
            base_ref: base_branch,
            missing_base_branch: None,
        });
    }

    let (base_ref, missing_base_branch) = resolve_verification_base_ref(
        &repo_root,
        &base_branch,
        &wt_branch,
        fallback_default_branch,
    )
    .await?;

    if wt_branch == base_ref {
        return Ok(RepoChangesCheck {
            has_changes: false,
            base_ref,
            missing_base_branch,
        });
    }

    let range = format!("{base_ref}..{wt_branch}");
    let ahead_str = run_git(&repo_root, &["rev-list", "--count", &range])
        .await
        .map_err(|e| format!("Failed to check commits ahead of '{base_ref}': {e}"))?;
    let ahead_count = ahead_str
        .trim()
        .parse::<usize>()
        .map_err(|e| format!("Invalid commit count from git rev-list: {e}"))?;

    let has_changes = if ahead_count == 0 {
        false
    } else if missing_base_branch.is_some() {
        !branch_changes_already_in_base(&repo_root, &base_ref, &wt_branch).await
    } else {
        true
    };

    Ok(RepoChangesCheck {
        has_changes,
        base_ref,
        missing_base_branch,
    })
}

/// Returns `Ok(true)` if the worktree has any uncommitted/untracked changes OR any commits
/// ahead of its base branch; returns `Ok(false)` only when verified completely clean & even.
pub async fn worktree_has_repo_changes(
    repo_dir: &Path,
    worktree_dir: &Path,
    wt_branch: &str,
    base_branch_hint: Option<&str>,
) -> Result<bool, String> {
    check_worktree_repo_changes(repo_dir, worktree_dir, wt_branch, base_branch_hint, None)
        .await
        .map(|check| check.has_changes)
}

pub async fn check_branch_repo_changes(
    repo_dir: &Path,
    branch: &str,
    base_branch_hint: Option<&str>,
    fallback_default_branch: Option<&str>,
) -> Result<RepoChangesCheck, String> {
    if !repo_dir.is_dir() {
        return Err(format!(
            "Repository directory not found: {}",
            repo_dir.display()
        ));
    }
    let branch = validate_branch_name(branch)?.to_string();

    let repo_root_str = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|e| format!("Not a git repository: {e}"))?;
    let repo_root = PathBuf::from(repo_root_str.trim());

    let base_branch = match base_branch_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => validate_branch_name(b)?.to_string(),
        None => current_git_branch(&repo_root)
            .await
            .unwrap_or_else(|| "main".to_string()),
    };

    let branch_spec = format!("refs/heads/{branch}^{{commit}}");
    if run_git(&repo_root, &["rev-parse", "--verify", "--quiet", &branch_spec])
        .await
        .is_err()
    {
        return Ok(RepoChangesCheck {
            has_changes: false,
            base_ref: base_branch,
            missing_base_branch: None,
        });
    }

    if branch == base_branch {
        return Ok(RepoChangesCheck {
            has_changes: false,
            base_ref: base_branch,
            missing_base_branch: None,
        });
    }

    let (base_ref, missing_base_branch) = resolve_verification_base_ref(
        &repo_root,
        &base_branch,
        &branch,
        fallback_default_branch,
    )
    .await?;

    if branch == base_ref {
        return Ok(RepoChangesCheck {
            has_changes: false,
            base_ref,
            missing_base_branch,
        });
    }

    let range = format!("{base_ref}..{branch}");
    let ahead_str = run_git(&repo_root, &["rev-list", "--count", &range])
        .await
        .map_err(|e| format!("Failed to check commits ahead of '{base_ref}': {e}"))?;
    let ahead_count = ahead_str
        .trim()
        .parse::<usize>()
        .map_err(|e| format!("Invalid commit count from git rev-list: {e}"))?;

    let has_changes = if ahead_count == 0 {
        false
    } else if missing_base_branch.is_some() {
        !branch_changes_already_in_base(&repo_root, &base_ref, &branch).await
    } else {
        true
    };

    Ok(RepoChangesCheck {
        has_changes,
        base_ref,
        missing_base_branch,
    })
}

pub async fn branch_has_repo_changes(
    repo_dir: &Path,
    branch: &str,
    base_branch_hint: Option<&str>,
) -> Result<bool, String> {
    check_branch_repo_changes(repo_dir, branch, base_branch_hint, None)
        .await
        .map(|check| check.has_changes)
}

pub async fn capture_git_diff(workspace_dir: &Path) -> GitDiffResponse {
    if !workspace_dir.is_dir() {
        return GitDiffResponse {
            available: false,
            repo_root: None,
            branch: None,
            files: vec![],
            raw_diff: String::new(),
            truncated: false,
            summary: "Workspace directory does not exist".to_string(),
            error: Some(format!("Directory not found: {}", workspace_dir.display())),
            commits_ahead: 0,
        };
    }

    let repo_root = match run_git(workspace_dir, &["rev-parse", "--show-toplevel"]).await {
        Ok(s) => s.trim().to_string(),
        Err(e) => {
            return GitDiffResponse {
                available: false,
                repo_root: None,
                branch: None,
                files: vec![],
                raw_diff: String::new(),
                truncated: false,
                summary: "Not a git repository".to_string(),
                error: Some(e),
                commits_ahead: 0,
            };
        }
    };

    let branch = run_git(workspace_dir, &["branch", "--show-current"])
        .await
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let status_out = run_git(workspace_dir, &["-c", "core.quotePath=false", "status", "--porcelain"])
        .await
        .unwrap_or_default();

    // Try `git diff HEAD` first; fall back to `git diff` if repo has no commits yet.
    // Force canonical a/b prefixes, no external diff, no ANSI color, and unquoted UTF-8 paths.
    let raw_diff_full = match run_git_diff_cmd(
        workspace_dir,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "HEAD",
        ],
    )
    .await
    {
        Ok(d) => d,
        Err(_) => run_git_diff_cmd(
            workspace_dir,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--src-prefix=a/",
                "--dst-prefix=b/",
            ],
        )
        .await
        .unwrap_or_default(),
    };
    let numstat_out = match run_git(
        workspace_dir,
        &["-c", "core.quotePath=false", "diff", "HEAD", "--numstat"],
    )
    .await
    {
        Ok(d) => d,
        Err(_) => run_git(
            workspace_dir,
            &["-c", "core.quotePath=false", "diff", "--numstat"],
        )
        .await
        .unwrap_or_default(),
    };

    let mut stats: HashMap<String, (usize, usize)> = HashMap::new();
    for line in numstat_out.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 3 {
            let add = parts[0].parse::<usize>().unwrap_or(0);
            let del = parts[1].parse::<usize>().unwrap_or(0);
            stats.insert(parts[2].to_string(), (add, del));
        }
    }

    let mut files: Vec<GitDiffFile> = Vec::new();
    for line in status_out.lines() {
        if line.len() < 4 {
            continue;
        }
        let code = line[..2].trim().to_string();
        let file_path = line[3..].trim().trim_matches('"').to_string();
        let (additions, deletions) = stats.get(&file_path).copied().unwrap_or((0, 0));
        files.push(GitDiffFile {
            path: file_path,
            status: if code.is_empty() { "M".to_string() } else { code },
            additions,
            deletions,
            truncated: false,
        });
    }

    let (raw_diff, truncated) =
        truncate_git_diff_with_files(raw_diff_full, &mut files, MAX_DIFF_BYTES);

    let total_add: usize = files.iter().map(|f| f.additions).sum();
    let total_del: usize = files.iter().map(|f| f.deletions).sum();
    let summary = if files.is_empty() {
        "Working tree clean".to_string()
    } else {
        format!(
            "{} file{} changed (+{} / -{})",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            total_add,
            total_del
        )
    };

    GitDiffResponse {
        available: true,
        repo_root: Some(repo_root),
        branch,
        files,
        raw_diff,
        truncated,
        summary,
        error: None,
        commits_ahead: 0,
    }
}

fn parse_diff_section_path(section: &str) -> Option<String> {
    let mut first_line: Option<&str> = None;
    let mut from_minus: Option<&str> = None;

    for line in section.lines() {
        if first_line.is_none() {
            first_line = Some(line);
            continue;
        }
        if line.starts_with("@@ ") {
            break;
        }
        if let Some(p) = line.strip_prefix("+++ b/") {
            if !p.is_empty() {
                return Some(p.to_string());
            }
        }
        if let Some(p) = line.strip_prefix("rename to ") {
            if !p.is_empty() {
                return Some(p.to_string());
            }
        }
        if let Some(p) = line.strip_prefix("--- a/") {
            if !p.is_empty() {
                from_minus = Some(p);
            }
        }
    }

    if let Some(p) = from_minus {
        return Some(p.to_string());
    }

    let header = first_line?;
    let rest = header.strip_prefix("diff --git a/")?;
    let mut search_from = 0;
    let mut last_rhs: Option<&str> = None;
    while let Some(rel_idx) = rest[search_from..].find(" b/") {
        let idx = search_from + rel_idx;
        let lhs = &rest[..idx];
        let rhs = &rest[idx + 3..];
        if lhs == rhs && !rhs.is_empty() {
            return Some(rhs.to_string());
        }
        last_rhs = Some(rhs);
        search_from = idx + 3;
    }
    last_rhs.filter(|s| !s.is_empty()).map(str::to_string)
}

fn find_truncated_diff_paths(raw_diff_full: &str, kept_end: usize) -> HashSet<String> {
    let mut starts: Vec<usize> = Vec::new();
    let mut offset = 0;
    for line in raw_diff_full.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(offset);
        }
        offset += line.len();
    }

    let mut truncated_paths = HashSet::new();
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(raw_diff_full.len());
        if end > kept_end {
            if let Some(path) = parse_diff_section_path(&raw_diff_full[start..end]) {
                truncated_paths.insert(path);
            }
        }
    }
    truncated_paths
}

fn normalize_status_path_for_diff(status_path: &str) -> &str {
    status_path
        .rsplit_once(" -> ")
        .map(|(_, new_p)| new_p.trim_matches('"'))
        .unwrap_or(status_path)
}

fn truncate_git_diff_with_files(
    raw_diff_full: String,
    files: &mut [GitDiffFile],
    max_bytes: usize,
) -> (String, bool) {
    if raw_diff_full.len() <= max_bytes {
        return (raw_diff_full, false);
    }
    let mut end = max_bytes;
    while end > 0 && !raw_diff_full.is_char_boundary(end) {
        end -= 1;
    }
    let truncated_paths = find_truncated_diff_paths(&raw_diff_full, end);
    for f in files.iter_mut() {
        let lookup = normalize_status_path_for_diff(&f.path);
        if truncated_paths.contains(lookup) || truncated_paths.contains(&f.path) {
            f.truncated = true;
        }
    }
    (
        format!(
            "{}\n\n... [diff truncated at {} bytes] ...",
            &raw_diff_full[..end],
            max_bytes
        ),
        true,
    )
}

// ============================================================================
// Scoped Git Diff (for Change Guide: auto | branch | uncommitted)
// ============================================================================

#[derive(Debug, Clone)]
pub struct ScopedDiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub is_rename_only: bool,
    pub is_whitespace_only: bool,
    pub is_binary: bool,
}

#[derive(Debug, Clone)]
pub struct ScopedGitDiff {
    pub available: bool,
    pub error: Option<String>,
    pub scope: String,           // "branch" | "uncommitted"
    pub requested_scope: String, // "auto" | "branch" | "uncommitted"
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub commit_subjects: Vec<String>,
    pub files: Vec<ScopedDiffFile>,
    /// Truncated diff for UI / HTTP payload (capped at `MAX_DIFF_BYTES`).
    pub raw_diff: String,
    /// Full diff retained for hunk-level Stage 1 classification before truncation.
    pub full_diff: String,
    pub truncated: bool,
    pub diff_fingerprint: String,
}

fn is_indentation_sensitive_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if matches!(base, "makefile" | "gnumakefile" | "justfile") {
        return true;
    }
    [
        ".py", ".pyi", ".yaml", ".yml", ".pug", ".jade", ".haml", ".coffee", ".sass", ".nim",
        ".hs", ".lhs", ".mk",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

pub fn normalize_guide_scope(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).unwrap_or("auto").to_ascii_lowercase().as_str() {
        "branch" => "branch",
        "uncommitted" => "uncommitted",
        _ => "auto",
    }
}

#[derive(Debug, Clone, Default)]
struct NumstatEntry {
    additions: usize,
    deletions: usize,
    is_binary: bool,
}

/// Parses `git diff -M --numstat -z` output into a map keyed by destination path.
fn parse_numstat_z(raw: &str) -> HashMap<String, NumstatEntry> {
    let mut map = HashMap::new();
    let tokens: Vec<&str> = raw.split('\0').collect();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        if tok.is_empty() {
            i += 1;
            continue;
        }
        let mut parts = tok.splitn(3, '\t');
        let add_s = parts.next().unwrap_or("");
        let del_s = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("");

        let is_binary = add_s == "-" && del_s == "-";
        let additions = add_s.parse::<usize>().unwrap_or(0);
        let deletions = del_s.parse::<usize>().unwrap_or(0);

        if rest.is_empty() {
            // Rename format under `-z`: "<add>\t<del>\t\0<old_path>\0<new_path>\0"
            if i + 2 < tokens.len() {
                let new_path = tokens[i + 2].to_string();
                if !new_path.is_empty() {
                    map.insert(
                        new_path,
                        NumstatEntry {
                            additions,
                            deletions,
                            is_binary,
                        },
                    );
                }
                i += 3;
                continue;
            }
        } else {
            map.insert(
                rest.to_string(),
                NumstatEntry {
                    additions,
                    deletions,
                    is_binary,
                },
            );
        }
        i += 1;
    }
    map
}

#[derive(Debug, Clone)]
struct NameStatusEntry {
    path: String,
    old_path: Option<String>,
    status: String,
    is_rename_only: bool,
}

/// Parses `git diff -M --name-status -z` output.
fn parse_name_status_z(raw: &str) -> Vec<NameStatusEntry> {
    let mut out = Vec::new();
    let tokens: Vec<&str> = raw.split('\0').collect();
    let mut i = 0;
    while i < tokens.len() {
        let status_tok = tokens[i].trim();
        if status_tok.is_empty() {
            i += 1;
            continue;
        }
        let first = status_tok.chars().next().unwrap_or('M');
        if first == 'R' || first == 'C' {
            if i + 2 < tokens.len() {
                let old_path = tokens[i + 1].to_string();
                let new_path = tokens[i + 2].to_string();
                let is_rename_only = status_tok == "R100";
                out.push(NameStatusEntry {
                    path: new_path,
                    old_path: Some(old_path),
                    status: first.to_string(),
                    is_rename_only,
                });
                i += 3;
                continue;
            }
            break;
        } else if i + 1 < tokens.len() {
            let path = tokens[i + 1].to_string();
            if !path.is_empty() {
                out.push(NameStatusEntry {
                    path,
                    old_path: None,
                    status: first.to_string(),
                    is_rename_only: false,
                });
            }
            i += 2;
        } else {
            break;
        }
    }
    out
}

fn sha256_hex(parts: &[&[u8]]) -> String {
    let mut ctx = Context::new(&SHA256);
    for p in parts {
        ctx.update(p);
    }
    let digest = ctx.finish();
    let mut hex = String::with_capacity(digest.as_ref().len() * 2);
    for b in digest.as_ref() {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

fn compute_diff_fingerprint(
    scope: &str,
    branch: Option<&str>,
    base_ref: Option<&str>,
    files: &[ScopedDiffFile],
    raw_diff: &str,
) -> String {
    let mut sorted: Vec<&ScopedDiffFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut meta = String::new();
    meta.push_str("scope=");
    meta.push_str(scope);
    meta.push('\n');
    meta.push_str("branch=");
    meta.push_str(branch.unwrap_or(""));
    meta.push('\n');
    meta.push_str("base_ref=");
    meta.push_str(base_ref.unwrap_or(""));
    meta.push('\n');
    for f in sorted {
        meta.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            f.path, f.status, f.additions, f.deletions, f.is_rename_only, f.is_whitespace_only
        ));
    }
    sha256_hex(&[meta.as_bytes(), b"\n---\n", raw_diff.as_bytes()])
}

fn truncate_diff_utf8(raw_diff_full: String) -> (String, bool) {
    if raw_diff_full.len() <= MAX_DIFF_BYTES {
        return (raw_diff_full, false);
    }
    let mut end = MAX_DIFF_BYTES;
    while end > 0 && !raw_diff_full.is_char_boundary(end) {
        end -= 1;
    }
    (
        format!(
            "{}\n\n... [diff truncated at {} bytes] ...",
            &raw_diff_full[..end],
            MAX_DIFF_BYTES
        ),
        true,
    )
}

async fn detect_base_ref_and_merge_base_inner(
    repo_dir: &Path,
    base_branch_hint: Option<&str>,
    prefer_local_first: bool,
) -> Option<(String, String, usize)> {
    detect_base_ref_and_merge_base_for_rev(repo_dir, "HEAD", base_branch_hint, prefer_local_first)
        .await
}

async fn detect_base_ref_and_merge_base_for_rev(
    repo_dir: &Path,
    target_rev: &str,
    base_branch_hint: Option<&str>,
    prefer_local_first: bool,
) -> Option<(String, String, usize)> {
    let mut candidates: Vec<String> = Vec::with_capacity(5);
    if let Some(hint) = base_branch_hint.map(str::trim).filter(|s| !s.is_empty()) {
        if validate_branch_name(hint).is_ok() {
            candidates.push(hint.to_string());
        }
    }
    let defaults: [&str; 4] = if prefer_local_first {
        ["main", "master", "origin/main", "origin/master"]
    } else {
        ["origin/main", "main", "origin/master", "master"]
    };
    for cand in defaults {
        if !candidates.iter().any(|c| c == cand) {
            candidates.push(cand.to_string());
        }
    }
    for cand in candidates {
        let verify_spec = format!("{cand}^{{commit}}");
        if run_git(repo_dir, &["rev-parse", "--verify", "--quiet", &verify_spec])
            .await
            .is_err()
        {
            continue;
        }
        let Ok(mb) = run_git(repo_dir, &["merge-base", &cand, target_rev]).await else {
            continue;
        };
        let mb = mb.trim().to_string();
        if mb.is_empty() {
            continue;
        }
        let range = format!("{mb}..{target_rev}");
        let commits_ahead = run_git(repo_dir, &["rev-list", "--count", &range])
            .await
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(0);
        return Some((cand, mb, commits_ahead));
    }
    None
}

async fn synthesize_untracked_file(
    repo_dir: &Path,
    rel_path: &str,
    remaining_budget: usize,
) -> Option<(ScopedDiffFile, String, bool)> {
    let full_path = repo_dir.join(rel_path);
    // Use symlink_metadata so untracked symlinks (e.g. pointing to ~/.ssh/id_rsa) are NEVER followed or read.
    let meta = tokio::fs::symlink_metadata(&full_path).await.ok()?;
    if meta.file_type().is_symlink() {
        let target = tokio::fs::read_link(&full_path)
            .await
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "<unreadable symlink target>".to_string());
        let hunk = format!(
            "diff --git a/{rel_path} b/{rel_path}\nnew file mode 120000\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,1 @@\n+{target}\n"
        );
        let file = ScopedDiffFile {
            path: rel_path.to_string(),
            old_path: None,
            status: "??".to_string(),
            additions: 1,
            deletions: 0,
            is_rename_only: false,
            is_whitespace_only: false,
            is_binary: false,
        };
        return Some((file, hunk, false));
    }
    if !meta.is_file() {
        return None;
    }

    if meta.len() > MAX_UNTRACKED_FILE_BYTES {
        let header = format!(
            "diff --git a/{rel_path} b/{rel_path}\nnew file mode 100644\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,0 @@\n+... [untracked file exceeds {} bytes; omitted] ...\n",
            MAX_UNTRACKED_FILE_BYTES
        );
        let file = ScopedDiffFile {
            path: rel_path.to_string(),
            old_path: None,
            status: "??".to_string(),
            additions: 0,
            deletions: 0,
            is_rename_only: false,
            is_whitespace_only: false,
            is_binary: false,
        };
        return Some((file, header, true));
    }

    let bytes = tokio::fs::read(&full_path).await.ok()?;
    let check_len = bytes.len().min(8192);
    let is_binary = bytes[..check_len].contains(&0u8);
    if is_binary {
        let hunk = format!(
            "diff --git a/{rel_path} b/{rel_path}\nnew file mode 100644\nBinary files /dev/null and b/{rel_path} differ\n"
        );
        let file = ScopedDiffFile {
            path: rel_path.to_string(),
            old_path: None,
            status: "??".to_string(),
            additions: 0,
            deletions: 0,
            is_rename_only: false,
            is_whitespace_only: false,
            is_binary: true,
        };
        return Some((file, hunk, false));
    }

    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let additions = lines.len();

    let file = ScopedDiffFile {
        path: rel_path.to_string(),
        old_path: None,
        status: "??".to_string(),
        additions,
        deletions: 0,
        is_rename_only: false,
        is_whitespace_only: false,
        is_binary: false,
    };

    if remaining_budget == 0 {
        return Some((file, String::new(), true));
    }

    let mut hunk = String::new();
    hunk.push_str(&format!("diff --git a/{rel_path} b/{rel_path}\n"));
    hunk.push_str("new file mode 100644\n");
    hunk.push_str("--- /dev/null\n");
    hunk.push_str(&format!("+++ b/{rel_path}\n"));
    if additions == 0 {
        hunk.push_str("@@ -0,0 +0,0 @@\n");
        return Some((file, hunk, false));
    }
    hunk.push_str(&format!("@@ -0,0 +1,{additions} @@\n"));

    let mut hit_budget = false;
    for line in lines {
        if hunk.len() + line.len() + 2 > remaining_budget {
            hit_budget = true;
            break;
        }
        hunk.push('+');
        hunk.push_str(line);
        hunk.push('\n');
    }

    Some((file, hunk, hit_budget))
}

pub async fn capture_scoped_git_diff(workspace_dir: &Path, requested_scope_raw: &str) -> ScopedGitDiff {
    capture_scoped_git_diff_inner(workspace_dir, requested_scope_raw, None, false).await
}

pub async fn capture_scoped_git_diff_with_base_hint(
    workspace_dir: &Path,
    requested_scope_raw: &str,
    base_branch_hint: Option<&str>,
) -> ScopedGitDiff {
    capture_scoped_git_diff_inner(workspace_dir, requested_scope_raw, base_branch_hint, true).await
}

pub async fn capture_scoped_branch_diff(
    repo_dir: &Path,
    branch: &str,
    base_branch_hint: Option<&str>,
) -> ScopedGitDiff {
    let make_err = |msg: String| ScopedGitDiff {
        available: false,
        error: Some(msg),
        scope: "branch".to_string(),
        requested_scope: "branch".to_string(),
        branch: Some(branch.to_string()),
        base_ref: None,
        commit_subjects: vec![],
        files: vec![],
        raw_diff: String::new(),
        full_diff: String::new(),
        truncated: false,
        diff_fingerprint: String::new(),
    };
    if !repo_dir.is_dir() {
        return make_err(format!("Directory not found: {}", repo_dir.display()));
    }
    let valid_branch = match validate_branch_name(branch) {
        Ok(valid) => valid.to_string(),
        Err(e) => return make_err(e),
    };
    let repo_root = match run_git(repo_dir, &["rev-parse", "--show-toplevel"]).await {
        Ok(s) => PathBuf::from(s.trim()),
        Err(e) => return make_err(e),
    };
    let branch_spec = format!("refs/heads/{valid_branch}^{{commit}}");
    if let Err(e) = run_git(&repo_root, &["rev-parse", "--verify", "--quiet", &branch_spec]).await {
        return make_err(format!("Branch '{valid_branch}' does not exist locally: {e}"));
    }

    let detected = detect_base_ref_and_merge_base_for_rev(
        &repo_root,
        &valid_branch,
        base_branch_hint,
        true,
    )
    .await;
    let Some((base_ref, mb, commits_ahead)) = detected else {
        return ScopedGitDiff {
            available: true,
            error: None,
            scope: "branch".to_string(),
            requested_scope: "branch".to_string(),
            branch: Some(valid_branch),
            base_ref: None,
            commit_subjects: vec![],
            files: vec![],
            raw_diff: String::new(),
            full_diff: String::new(),
            truncated: false,
            diff_fingerprint: String::new(),
        };
    };

    if commits_ahead == 0 {
        let diff_fingerprint = compute_diff_fingerprint(
            "branch",
            Some(&valid_branch),
            Some(&base_ref),
            &[],
            "",
        );
        return ScopedGitDiff {
            available: true,
            error: None,
            scope: "branch".to_string(),
            requested_scope: "branch".to_string(),
            branch: Some(valid_branch),
            base_ref: Some(base_ref),
            commit_subjects: vec![],
            files: vec![],
            raw_diff: String::new(),
            full_diff: String::new(),
            truncated: false,
            diff_fingerprint,
        };
    }

    let range = format!("{mb}..{valid_branch}");
    let commit_subjects: Vec<String> = run_git(&repo_root, &["log", "--format=%s", &range])
        .await
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let raw_diff_full = match run_git_diff_cmd(
        &repo_root,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "-M",
            &mb,
            &valid_branch,
        ],
    )
    .await
    {
        Ok(d) => d,
        Err(e) => return make_err(format!("git diff failed: {e}")),
    };

    let ns_out = match run_git_diff_cmd(
        &repo_root,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "--name-status",
            "-z",
            &mb,
            &valid_branch,
        ],
    )
    .await
    {
        Ok(d) => d,
        Err(e) => return make_err(format!("git diff --name-status failed: {e}")),
    };
    let name_status_entries = parse_name_status_z(&ns_out);

    let numstat_out = match run_git_diff_cmd(
        &repo_root,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "--numstat",
            "-z",
            &mb,
            &valid_branch,
        ],
    )
    .await
    {
        Ok(d) => d,
        Err(e) => return make_err(format!("git diff --numstat failed: {e}")),
    };
    let normal_numstat = parse_numstat_z(&numstat_out);

    let ws_out = run_git_diff_cmd(
        &repo_root,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-w",
            "-M",
            "--numstat",
            "-z",
            &mb,
            &valid_branch,
        ],
    )
    .await
    .unwrap_or_default();
    let ws_numstat = parse_numstat_z(&ws_out);

    let mut files: Vec<ScopedDiffFile> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    for entry in name_status_entries {
        if !seen_paths.insert(entry.path.clone()) {
            continue;
        }
        let normal = normal_numstat.get(&entry.path).cloned().unwrap_or_default();
        let ws = ws_numstat.get(&entry.path).cloned().unwrap_or_default();
        let is_whitespace_only = !normal.is_binary
            && !entry.is_rename_only
            && !is_indentation_sensitive_path(&entry.path)
            && (normal.additions > 0 || normal.deletions > 0)
            && ws.additions == 0
            && ws.deletions == 0;
        let is_rename_only = entry.is_rename_only && normal.additions == 0 && normal.deletions == 0;
        files.push(ScopedDiffFile {
            path: entry.path,
            old_path: entry.old_path,
            status: entry.status,
            additions: normal.additions,
            deletions: normal.deletions,
            is_rename_only,
            is_whitespace_only,
            is_binary: normal.is_binary,
        });
    }

    let diff_fingerprint = compute_diff_fingerprint(
        "branch",
        Some(&valid_branch),
        Some(&base_ref),
        &files,
        &raw_diff_full,
    );
    let (raw_diff, truncated) = truncate_diff_utf8(raw_diff_full.clone());

    ScopedGitDiff {
        available: true,
        error: None,
        scope: "branch".to_string(),
        requested_scope: "branch".to_string(),
        branch: Some(valid_branch),
        base_ref: Some(base_ref),
        commit_subjects,
        files,
        raw_diff,
        full_diff: raw_diff_full,
        truncated,
        diff_fingerprint,
    }
}

pub async fn capture_branch_diff(
    repo_dir: &Path,
    branch: &str,
    base_branch_hint: Option<&str>,
) -> GitDiffResponse {
    let repo_root = run_git(repo_dir, &["rev-parse", "--show-toplevel"])
        .await
        .ok()
        .map(|s| s.trim().to_string());
    let scoped = capture_scoped_branch_diff(repo_dir, branch, base_branch_hint).await;
    if !scoped.available {
        return GitDiffResponse {
            available: false,
            repo_root,
            branch: scoped.branch,
            files: vec![],
            raw_diff: String::new(),
            truncated: false,
            summary: "Not a git repository".to_string(),
            error: scoped.error,
            commits_ahead: 0,
        };
    }

    let commits_ahead = scoped.commit_subjects.len();
    let mut files: Vec<GitDiffFile> = scoped
        .files
        .into_iter()
        .map(|f| GitDiffFile {
            path: f.path,
            status: f.status,
            additions: f.additions,
            deletions: f.deletions,
            truncated: false,
        })
        .collect();

    let (raw_diff, size_truncated) =
        truncate_git_diff_with_files(scoped.full_diff, &mut files, MAX_DIFF_BYTES);
    let truncated = size_truncated || scoped.truncated;

    let total_add: usize = files.iter().map(|f| f.additions).sum();
    let total_del: usize = files.iter().map(|f| f.deletions).sum();
    let summary = if files.is_empty() {
        "Working tree clean".to_string()
    } else {
        format!(
            "{} file{} changed (+{} / -{})",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            total_add,
            total_del
        )
    };

    GitDiffResponse {
        available: true,
        repo_root,
        branch: scoped.branch,
        files,
        raw_diff,
        truncated,
        summary,
        error: None,
        commits_ahead,
    }
}

pub async fn capture_worktree_diff(
    worktree_dir: &Path,
    base_branch_hint: Option<&str>,
) -> GitDiffResponse {
    if !worktree_dir.is_dir() {
        return GitDiffResponse {
            available: false,
            repo_root: None,
            branch: None,
            files: vec![],
            raw_diff: String::new(),
            truncated: false,
            summary: "Worktree directory does not exist".to_string(),
            error: Some(format!("Directory not found: {}", worktree_dir.display())),
            commits_ahead: 0,
        };
    }

    let repo_root = run_git(worktree_dir, &["rev-parse", "--show-toplevel"])
        .await
        .ok()
        .map(|s| s.trim().to_string());

    let scoped = capture_scoped_git_diff_inner(worktree_dir, "auto", base_branch_hint, true).await;
    if !scoped.available {
        return GitDiffResponse {
            available: false,
            repo_root,
            branch: scoped.branch,
            files: vec![],
            raw_diff: String::new(),
            truncated: false,
            summary: "Not a git repository".to_string(),
            error: scoped.error,
            commits_ahead: 0,
        };
    }

    let commits_ahead = scoped.commit_subjects.len();

    let mut files: Vec<GitDiffFile> = scoped
        .files
        .into_iter()
        .map(|f| GitDiffFile {
            path: f.path,
            status: f.status,
            additions: f.additions,
            deletions: f.deletions,
            truncated: false,
        })
        .collect();

    let (raw_diff, size_truncated) =
        truncate_git_diff_with_files(scoped.full_diff, &mut files, MAX_DIFF_BYTES);
    let truncated = size_truncated || scoped.truncated;

    let total_add: usize = files.iter().map(|f| f.additions).sum();
    let total_del: usize = files.iter().map(|f| f.deletions).sum();
    let summary = if files.is_empty() {
        "Working tree clean".to_string()
    } else {
        format!(
            "{} file{} changed (+{} / -{})",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            total_add,
            total_del
        )
    };

    GitDiffResponse {
        available: true,
        repo_root,
        branch: scoped.branch,
        files,
        raw_diff,
        truncated,
        summary,
        error: None,
        commits_ahead,
    }
}

async fn capture_scoped_git_diff_inner(
    workspace_dir: &Path,
    requested_scope_raw: &str,
    base_branch_hint: Option<&str>,
    prefer_local_base: bool,
) -> ScopedGitDiff {
    let requested_scope = normalize_guide_scope(Some(requested_scope_raw)).to_string();

    if !workspace_dir.is_dir() {
        return ScopedGitDiff {
            available: false,
            error: Some(format!("Directory not found: {}", workspace_dir.display())),
            scope: "uncommitted".to_string(),
            requested_scope,
            branch: None,
            base_ref: None,
            commit_subjects: vec![],
            files: vec![],
            raw_diff: String::new(),
            full_diff: String::new(),
            truncated: false,
            diff_fingerprint: String::new(),
        };
    }

    let repo_root = match run_git(workspace_dir, &["rev-parse", "--show-toplevel"]).await {
        Ok(s) => s.trim().to_string(),
        Err(e) => {
            return ScopedGitDiff {
                available: false,
                error: Some(e),
                scope: "uncommitted".to_string(),
                requested_scope,
                branch: None,
                base_ref: None,
                commit_subjects: vec![],
                files: vec![],
                raw_diff: String::new(),
                full_diff: String::new(),
                truncated: false,
                diff_fingerprint: String::new(),
            };
        }
    };

    let repo_dir = PathBuf::from(&repo_root);
    let branch = current_git_branch(&repo_dir).await;
    let has_head = run_git(&repo_dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .await
        .is_ok();

    let is_base_branch = matches!(branch.as_deref(), Some("main" | "master"))
        || base_branch_hint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|hint| branch.as_deref() == Some(hint));
    let detected_base = if has_head {
        detect_base_ref_and_merge_base_inner(&repo_dir, base_branch_hint, prefer_local_base).await
    } else {
        None
    };

    let (resolved_scope, base_ref, diff_base_commit, commit_subjects) = match requested_scope.as_str() {
        "branch" => {
            if let Some((cand, mb, commits_ahead)) = detected_base {
                let subjects = if commits_ahead > 0 {
                    let range = format!("{mb}..HEAD");
                    run_git(&repo_dir, &["log", "--format=%s", &range])
                        .await
                        .unwrap_or_default()
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                } else {
                    vec![]
                };
                ("branch".to_string(), Some(cand), Some(mb), subjects)
            } else {
                (
                    "branch".to_string(),
                    None,
                    if has_head { Some("HEAD".to_string()) } else { None },
                    vec![],
                )
            }
        }
        "uncommitted" => (
            "uncommitted".to_string(),
            None,
            if has_head { Some("HEAD".to_string()) } else { None },
            vec![],
        ),
        _ => {
            // "auto": if on a non-base branch with commits ahead of base, use branch; else uncommitted.
            if !is_base_branch && branch.is_some() {
                if let Some((cand, mb, commits_ahead)) = detected_base {
                    if commits_ahead > 0 {
                        let range = format!("{mb}..HEAD");
                        let subjects = run_git(&repo_dir, &["log", "--format=%s", &range])
                            .await
                            .unwrap_or_default()
                            .lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        ("branch".to_string(), Some(cand), Some(mb), subjects)
                    } else {
                        (
                            "uncommitted".to_string(),
                            None,
                            if has_head { Some("HEAD".to_string()) } else { None },
                            vec![],
                        )
                    }
                } else {
                    (
                        "uncommitted".to_string(),
                        None,
                        if has_head { Some("HEAD".to_string()) } else { None },
                        vec![],
                    )
                }
            } else {
                (
                    "uncommitted".to_string(),
                    None,
                    if has_head { Some("HEAD".to_string()) } else { None },
                    vec![],
                )
            }
        }
    };

    let make_err_diff = |msg: String| ScopedGitDiff {
        available: false,
        error: Some(msg),
        scope: resolved_scope.clone(),
        requested_scope: requested_scope.clone(),
        branch: branch.clone(),
        base_ref: base_ref.clone(),
        commit_subjects: commit_subjects.clone(),
        files: vec![],
        raw_diff: String::new(),
        full_diff: String::new(),
        truncated: false,
        diff_fingerprint: String::new(),
    };

    let (mut raw_diff_full, name_status_entries, normal_numstat, ws_numstat) =
        if let Some(ref base_commit) = diff_base_commit {
            let raw_diff_full = match run_git_diff_cmd(
                &repo_dir,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    "-M",
                    base_commit,
                ],
            )
            .await
            {
                Ok(d) => d,
                Err(e) => return make_err_diff(format!("git diff failed: {e}")),
            };

            let ns_out = match run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-M", "--name-status", "-z", base_commit],
            )
            .await
            {
                Ok(d) => d,
                Err(e) => return make_err_diff(format!("git diff --name-status failed: {e}")),
            };
            let name_status_entries = parse_name_status_z(&ns_out);

            let numstat_out = match run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-M", "--numstat", "-z", base_commit],
            )
            .await
            {
                Ok(d) => d,
                Err(e) => return make_err_diff(format!("git diff --numstat failed: {e}")),
            };
            let normal_numstat = parse_numstat_z(&numstat_out);

            let ws_out = run_git_diff_cmd(
                &repo_dir,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "-w",
                    "-M",
                    "--numstat",
                    "-z",
                    base_commit,
                ],
            )
            .await
            .unwrap_or_default();
            let ws_numstat = parse_numstat_z(&ws_out);
            (raw_diff_full, name_status_entries, normal_numstat, ws_numstat)
        } else {
            // Fresh repository with no commits yet: inspect staged + unstaged diffs.
            let cached_diff = match run_git_diff_cmd(
                &repo_dir,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    "-M",
                    "--cached",
                ],
            )
            .await
            {
                Ok(d) => d,
                Err(e) => return make_err_diff(format!("git diff --cached failed: {e}")),
            };
            let wt_diff = match run_git_diff_cmd(
                &repo_dir,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    "-M",
                ],
            )
            .await
            {
                Ok(d) => d,
                Err(e) => return make_err_diff(format!("git diff failed: {e}")),
            };
            let mut raw_diff_full = String::new();
            raw_diff_full.push_str(&cached_diff);
            if !raw_diff_full.is_empty() && !raw_diff_full.ends_with('\n') && !wt_diff.is_empty() {
                raw_diff_full.push('\n');
            }
            raw_diff_full.push_str(&wt_diff);

            let ns_cached = run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-M", "--cached", "--name-status", "-z"],
            )
            .await
            .unwrap_or_default();
            let ns_wt = run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-M", "--name-status", "-z"],
            )
            .await
            .unwrap_or_default();
            let mut seen = HashSet::new();
            let mut name_status_entries = Vec::new();
            for e in parse_name_status_z(&ns_cached)
                .into_iter()
                .chain(parse_name_status_z(&ns_wt))
            {
                if seen.insert(e.path.clone()) {
                    name_status_entries.push(e);
                }
            }

            let num_cached = run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-M", "--cached", "--numstat", "-z"],
            )
            .await
            .unwrap_or_default();
            let num_wt = run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-M", "--numstat", "-z"],
            )
            .await
            .unwrap_or_default();
            let mut normal_numstat = parse_numstat_z(&num_cached);
            for (k, v) in parse_numstat_z(&num_wt) {
                let entry = normal_numstat.entry(k).or_default();
                entry.additions += v.additions;
                entry.deletions += v.deletions;
                entry.is_binary |= v.is_binary;
            }

            let ws_cached = run_git_diff_cmd(
                &repo_dir,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "-w",
                    "-M",
                    "--cached",
                    "--numstat",
                    "-z",
                ],
            )
            .await
            .unwrap_or_default();
            let ws_wt = run_git_diff_cmd(
                &repo_dir,
                &["diff", "--no-color", "--no-ext-diff", "-w", "-M", "--numstat", "-z"],
            )
            .await
            .unwrap_or_default();
            let mut ws_numstat = parse_numstat_z(&ws_cached);
            for (k, v) in parse_numstat_z(&ws_wt) {
                let entry = ws_numstat.entry(k).or_default();
                entry.additions += v.additions;
                entry.deletions += v.deletions;
                entry.is_binary |= v.is_binary;
            }
            (raw_diff_full, name_status_entries, normal_numstat, ws_numstat)
        };

    let mut files: Vec<ScopedDiffFile> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    for entry in name_status_entries {
        if !seen_paths.insert(entry.path.clone()) {
            continue;
        }
        let normal = normal_numstat.get(&entry.path).cloned().unwrap_or_default();
        let ws = ws_numstat.get(&entry.path).cloned().unwrap_or_default();
        // Never mark indentation-sensitive languages (.py, .yaml, Makefile, etc.) as whitespace-only
        // via `-w`, because indentation changes alter control flow / semantics.
        let is_whitespace_only = !normal.is_binary
            && !entry.is_rename_only
            && !is_indentation_sensitive_path(&entry.path)
            && (normal.additions > 0 || normal.deletions > 0)
            && ws.additions == 0
            && ws.deletions == 0;
        let is_rename_only = entry.is_rename_only && normal.additions == 0 && normal.deletions == 0;

        files.push(ScopedDiffFile {
            path: entry.path,
            old_path: entry.old_path,
            status: entry.status,
            additions: normal.additions,
            deletions: normal.deletions,
            is_rename_only,
            is_whitespace_only,
            is_binary: normal.is_binary,
        });
    }

    // Synthesize untracked files as unified diff hunks (using full classifier budget so lockfiles
    // don't starve untracked files from Stage 1 hunk inspection; wire `raw_diff` is still capped at MAX_DIFF_BYTES).
    let untracked_out = match run_git_diff_cmd(
        &repo_dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .await
    {
        Ok(out) => out,
        Err(e) => return make_err_diff(format!("git ls-files failed: {e}")),
    };
    let mut extra_truncated = false;
    for rel_path in untracked_out.split('\0').filter(|s| !s.is_empty()) {
        if !seen_paths.insert(rel_path.to_string()) {
            continue;
        }
        let remaining = MAX_CLASSIFIER_DIFF_BYTES.saturating_sub(raw_diff_full.len());
        if let Some((file, hunk, hit_cap)) =
            synthesize_untracked_file(&repo_dir, rel_path, remaining).await
        {
            if hit_cap {
                extra_truncated = true;
            }
            if !hunk.is_empty() {
                if !raw_diff_full.is_empty() && !raw_diff_full.ends_with('\n') {
                    raw_diff_full.push('\n');
                }
                raw_diff_full.push_str(&hunk);
            }
            files.push(file);
        }
    }

    let diff_fingerprint = compute_diff_fingerprint(
        &resolved_scope,
        branch.as_deref(),
        base_ref.as_deref(),
        &files,
        &raw_diff_full,
    );
    let (raw_diff, size_truncated) = truncate_diff_utf8(raw_diff_full.clone());
    let truncated = size_truncated || extra_truncated;

    ScopedGitDiff {
        available: true,
        error: None,
        scope: resolved_scope,
        requested_scope,
        branch,
        base_ref,
        commit_subjects,
        files,
        raw_diff,
        full_diff: raw_diff_full,
        truncated,
        diff_fingerprint,
    }
}

// ============================================================================
// Chat Git Merge / Open PR Status
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn thread_branches_include_the_legacy_prefix() {
        assert!(is_thread_branch("roger/fix-thing-123"));
        assert!(is_thread_branch("clankers/fix-thing-123"));
        assert!(!is_thread_branch("feature/x"));
    }

    #[tokio::test]
    async fn test_capture_git_diff_on_temp_repo() {
        let dir = std::env::temp_dir().join(format!("roger-git-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let _ = run_git(&dir, &["init"]).await.unwrap();
        let _ = run_git(&dir, &["config", "user.email", "test@roger.local"]).await;
        let _ = run_git(&dir, &["config", "user.name", "Roger Test"]).await;

        fs::write(dir.join("hello.txt"), "line 1\nline 2\n").unwrap();
        let _ = run_git(&dir, &["add", "."]).await.unwrap();
        let _ = run_git(&dir, &["commit", "-m", "init"]).await.unwrap();

        fs::write(dir.join("hello.txt"), "line 1\nline 2 updated\nline 3\n").unwrap();
        fs::write(dir.join("new.txt"), "untracked\n").unwrap();

        let diff = capture_git_diff(&dir).await;
        assert!(diff.available);
        assert_eq!(diff.files.len(), 2);
        assert!(diff.raw_diff.contains("+line 2 updated"));
        assert!(diff.raw_diff.contains("+line 3"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_branch_name_and_slugify() {
        assert_eq!(validate_branch_name("main").unwrap(), "main");
        assert_eq!(
            validate_branch_name("roger/fix-thing-123").unwrap(),
            "roger/fix-thing-123"
        );
        assert!(validate_branch_name("").is_err());
        assert!(validate_branch_name("-flag").is_err());
        assert!(validate_branch_name("a..b").is_err());
        assert!(validate_branch_name("bad name").is_err());
        assert!(validate_branch_name("foo.lock").is_err());

        assert_eq!(
            slugify_worktree_segment("Add Branch Selector!", "chat", 36),
            "add-branch-selector"
        );
        assert_eq!(slugify_worktree_segment("!!!", "chat", 36), "chat");
    }

    #[tokio::test]
    async fn test_create_worktree_leaves_the_main_checkout_alone() {
        let base = std::env::temp_dir().join(format!("roger-wt-test-{}", Uuid::new_v4()));
        let repo_dir = base.join("repo");
        let wt_root = base.join("worktrees");
        fs::create_dir_all(&repo_dir).unwrap();
        fs::create_dir_all(&wt_root).unwrap();

        run_git(&repo_dir, &["init", "-b", "main"]).await.unwrap();
        run_git(&repo_dir, &["config", "user.email", "test@roger.local"])
            .await
            .unwrap();
        run_git(&repo_dir, &["config", "user.name", "Roger Test"])
            .await
            .unwrap();

        fs::write(repo_dir.join("file.txt"), "main content\n").unwrap();
        run_git(&repo_dir, &["add", "."]).await.unwrap();
        run_git(&repo_dir, &["commit", "-m", "initial on main"])
            .await
            .unwrap();

        run_git(&repo_dir, &["checkout", "-b", "feature/demo"])
            .await
            .unwrap();
        fs::write(repo_dir.join("feature.txt"), "feature content\n").unwrap();
        run_git(&repo_dir, &["add", "."]).await.unwrap();
        run_git(&repo_dir, &["commit", "-m", "feature commit"])
            .await
            .unwrap();

        run_git(&repo_dir, &["checkout", "main"]).await.unwrap();

        // Creating a worktree from feature/demo keeps main checkout untouched on main
        let wt = create_git_worktree(
            &repo_dir,
            &wt_root,
            "Roger",
            Some("feature/demo"),
            Some("Add branch picker"),
        )
        .await
        .unwrap();
        assert!(wt.path.is_dir());
        assert!(wt.branch.starts_with("roger/add-branch-picker-"));
        assert!(wt.path.join("feature.txt").is_file());
        assert_eq!(current_git_branch(&repo_dir).await.as_deref(), Some("main"));
        assert!(!repo_dir.join("feature.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_capture_scoped_git_diff_branch_uncommitted_rename_whitespace_untracked() {
        let dir = std::env::temp_dir().join(format!("roger-scoped-diff-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        run_git(&dir, &["init", "-b", "main"]).await.unwrap();
        run_git(&dir, &["config", "user.email", "test@roger.local"])
            .await
            .unwrap();
        run_git(&dir, &["config", "user.name", "Roger Test"])
            .await
            .unwrap();

        fs::write(dir.join("app.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
        fs::write(dir.join("old_name.txt"), "unchanged rename content\n").unwrap();
        fs::write(dir.join("fmt.rs"), "fn a() {\n  let x = 1;\n}\n").unwrap();
        run_git(&dir, &["add", "."]).await.unwrap();
        run_git(&dir, &["commit", "-m", "initial commit"])
            .await
            .unwrap();

        // On main with no uncommitted changes: auto -> uncommitted, clean
        let clean = capture_scoped_git_diff(&dir, "auto").await;
        assert!(clean.available);
        assert_eq!(clean.scope, "uncommitted");
        assert!(clean.files.is_empty());

        // Create feature branch with a committed change + pure rename + whitespace-only edit
        run_git(&dir, &["checkout", "-b", "feat/change-guide"])
            .await
            .unwrap();
        fs::write(
            dir.join("app.rs"),
            "fn main() {\n    println!(\"hello guide\");\n}\n",
        )
        .unwrap();
        run_git(&dir, &["mv", "old_name.txt", "new_name.txt"])
            .await
            .unwrap();
        fs::write(dir.join("fmt.rs"), "fn a() {\n    let x = 1;\n}\n").unwrap();
        run_git(&dir, &["add", "."]).await.unwrap();
        run_git(&dir, &["commit", "-m", "Add guide logic and rename file"])
            .await
            .unwrap();

        // Also add an uncommitted untracked file
        fs::write(dir.join("untracked.rs"), "pub fn extra() -> i32 { 42 }\n").unwrap();

        // Auto on feature branch with commits ahead -> resolves to branch
        let auto_diff = capture_scoped_git_diff(&dir, "auto").await;
        assert!(auto_diff.available);
        assert_eq!(auto_diff.scope, "branch");
        assert_eq!(auto_diff.requested_scope, "auto");
        assert_eq!(auto_diff.branch.as_deref(), Some("feat/change-guide"));
        assert_eq!(auto_diff.base_ref.as_deref(), Some("main"));
        assert_eq!(
            auto_diff.commit_subjects,
            vec!["Add guide logic and rename file".to_string()]
        );
        assert_eq!(auto_diff.diff_fingerprint.len(), 64);

        let app_f = auto_diff.files.iter().find(|f| f.path == "app.rs").unwrap();
        assert!(!app_f.is_rename_only);
        assert!(!app_f.is_whitespace_only);

        let ren_f = auto_diff
            .files
            .iter()
            .find(|f| f.path == "new_name.txt")
            .unwrap();
        assert!(ren_f.is_rename_only);
        assert_eq!(ren_f.status, "R");
        assert_eq!(ren_f.old_path.as_deref(), Some("old_name.txt"));

        let fmt_f = auto_diff.files.iter().find(|f| f.path == "fmt.rs").unwrap();
        assert!(fmt_f.is_whitespace_only);

        let unt_f = auto_diff
            .files
            .iter()
            .find(|f| f.path == "untracked.rs")
            .unwrap();
        assert_eq!(unt_f.status, "??");
        assert_eq!(unt_f.additions, 1);
        assert!(auto_diff.raw_diff.contains("+++ b/untracked.rs"));
        assert!(auto_diff.raw_diff.contains("+pub fn extra() -> i32 { 42 }"));

        // Fingerprint stability
        let auto_diff_2 = capture_scoped_git_diff(&dir, "auto").await;
        assert_eq!(auto_diff.diff_fingerprint, auto_diff_2.diff_fingerprint);

        // Even with diff.mnemonicPrefix=true and diff.noprefix=true in git config, raw_diff uses canonical a/ b/
        run_git(&dir, &["config", "diff.mnemonicPrefix", "true"])
            .await
            .unwrap();
        let mnemonic_diff = capture_scoped_git_diff(&dir, "auto").await;
        assert!(mnemonic_diff.raw_diff.contains("diff --git a/app.rs b/app.rs"));
        assert!(mnemonic_diff.raw_diff.contains("+++ b/app.rs"));
        assert!(!mnemonic_diff.raw_diff.contains("diff --git c/app.rs w/app.rs"));

        // Explicit uncommitted scope only shows untracked.rs
        let unc_diff = capture_scoped_git_diff(&dir, "uncommitted").await;
        assert_eq!(unc_diff.scope, "uncommitted");
        assert_eq!(unc_diff.files.len(), 1);
        assert_eq!(unc_diff.files[0].path, "untracked.rs");
        assert_ne!(auto_diff.diff_fingerprint, unc_diff.diff_fingerprint);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_scoped_diff_python_indent_symlink_non_ascii_and_full_diff() {
        let dir = std::env::temp_dir().join(format!("roger-scoped-sec-{}", Uuid::new_v4()));
        let outside = std::env::temp_dir().join(format!("roger-secret-{}.txt", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(&outside, "SUPER_SECRET_PRIVATE_KEY_MATERIAL\n").unwrap();

        run_git(&dir, &["init", "-b", "main"]).await.unwrap();
        run_git(&dir, &["config", "user.email", "test@roger.local"])
            .await
            .unwrap();
        run_git(&dir, &["config", "user.name", "Roger Test"])
            .await
            .unwrap();
        // Enable hostile git config options to verify our diff pinning overrides all of them
        run_git(&dir, &["config", "diff.mnemonicPrefix", "true"])
            .await
            .unwrap();
        run_git(&dir, &["config", "core.quotePath", "true"])
            .await
            .unwrap();
        run_git(&dir, &["config", "color.ui", "always"])
            .await
            .unwrap();

        fs::write(
            dir.join("guard.py"),
            "def check(ok):\n    if not ok:\n        return False\n    return True\n",
        )
        .unwrap();
        fs::write(dir.join("café.rs"), "pub fn hi() -> i32 { 1 }\n").unwrap();
        run_git(&dir, &["add", "."]).await.unwrap();
        run_git(&dir, &["commit", "-m", "init"]).await.unwrap();

        // Indentation-only edit in Python that moves `return False` out of `if` block!
        fs::write(
            dir.join("guard.py"),
            "def check(ok):\n    if not ok:\n        pass\n    return False\n",
        )
        .unwrap();
        // Better: pure dedent of `return False` (identical non-whitespace tokens under -w)
        fs::write(
            dir.join("guard.py"),
            "def check(ok):\n    if not ok:\n    return False\n    return True\n",
        )
        .unwrap();
        // Edit non-ASCII filename
        fs::write(dir.join("café.rs"), "pub fn hi() -> i32 { 2 }\n").unwrap();

        // Untracked symlink pointing outside the repo
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("leak_link")).unwrap();

        let scoped = capture_scoped_git_diff(&dir, "uncommitted").await;
        assert!(scoped.available);

        // 1. Python indentation change MUST NOT be marked whitespace-only!
        let py = scoped.files.iter().find(|f| f.path == "guard.py").unwrap();
        assert!(!py.is_whitespace_only);

        // 2. Non-ASCII filename MUST match unquoted UTF-8 in raw_diff & full_diff (no octal escapes!)
        assert!(scoped.files.iter().any(|f| f.path == "café.rs"));
        assert!(scoped.full_diff.contains("+++ b/café.rs"));
        assert!(!scoped.full_diff.contains("\\303\\251"));
        // No ANSI color escape sequences
        assert!(!scoped.raw_diff.contains("\x1b["));

        // 3. Untracked symlink MUST NOT leak target file contents!
        #[cfg(unix)]
        {
            assert!(scoped.files.iter().any(|f| f.path == "leak_link"));
            assert!(!scoped.full_diff.contains("SUPER_SECRET_PRIVATE_KEY_MATERIAL"));
            assert!(!scoped.raw_diff.contains("SUPER_SECRET_PRIVATE_KEY_MATERIAL"));
            assert!(scoped.full_diff.contains("new file mode 120000"));
        }

        let _ = fs::remove_file(&outside);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_truncate_git_diff_marks_only_affected_files_and_preserves_json_compat() {
        let sec1 = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let sec2 = "diff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-x\n+yyyyyyyyyyyyyyyyyyyy\n";
        let sec3 = "diff --git a/c.rs b/c.rs\n--- a/c.rs\n+++ b/c.rs\n@@ -1 +1 @@\n-foo\n+bar\n";
        let full = format!("{sec1}{sec2}{sec3}");

        let mut files = vec![
            GitDiffFile {
                path: "a.rs".into(),
                status: "M".into(),
                additions: 1,
                deletions: 1,
                truncated: false,
            },
            GitDiffFile {
                path: "b.rs".into(),
                status: "M".into(),
                additions: 1,
                deletions: 1,
                truncated: false,
            },
            GitDiffFile {
                path: "c.rs".into(),
                status: "M".into(),
                additions: 1,
                deletions: 1,
                truncated: false,
            },
        ];

        // Cap right in the middle of sec2: sec1 fits completely, sec2 is cut off, sec3 is omitted.
        let cap = sec1.len() + 20;
        let (out, truncated) = truncate_git_diff_with_files(full, &mut files, cap);
        assert!(truncated);
        assert!(out.contains("[diff truncated at"));
        assert!(!files[0].truncated, "a.rs fit completely before cap");
        assert!(files[1].truncated, "b.rs was cut mid-patch");
        assert!(files[2].truncated, "c.rs was completely omitted");

        // JSON serialization omits `truncated` when false (backward compatible) and includes true when truncated.
        let j0 = serde_json::to_value(&files[0]).unwrap();
        let j1 = serde_json::to_value(&files[1]).unwrap();
        let j2 = serde_json::to_value(&files[2]).unwrap();
        assert!(j0.get("truncated").is_none());
        assert_eq!(j1["truncated"], true);
        assert_eq!(j2["truncated"], true);

        // Deserializing legacy JSON without `truncated` defaults to false.
        let legacy: GitDiffFile = serde_json::from_value(serde_json::json!({
            "path": "legacy.rs",
            "status": "M",
            "additions": 3,
            "deletions": 1
        }))
        .unwrap();
        assert!(!legacy.truncated);
    }

    #[tokio::test]
    async fn test_capture_git_diff_marks_truncated_files_beyond_200kb() {
        let dir = std::env::temp_dir().join(format!("roger-git-trunc-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        run_git(&dir, &["init", "-b", "main"]).await.unwrap();
        run_git(&dir, &["config", "user.email", "test@roger.local"])
            .await
            .unwrap();
        run_git(&dir, &["config", "user.name", "Roger Test"])
            .await
            .unwrap();

        fs::write(dir.join("01_small.txt"), "small v1\n").unwrap();
        fs::write(dir.join("02_huge.txt"), "huge v1\n").unwrap();
        fs::write(dir.join("03_after.txt"), "after v1\n").unwrap();
        run_git(&dir, &["add", "."]).await.unwrap();
        run_git(&dir, &["commit", "-m", "init"]).await.unwrap();

        fs::write(dir.join("01_small.txt"), "small v2\n").unwrap();
        let huge_payload = "0123456789abcdef".repeat(16_000); // ~256 KB
        fs::write(dir.join("02_huge.txt"), format!("{huge_payload}\n")).unwrap();
        fs::write(dir.join("03_after.txt"), "after v2\n").unwrap();

        let diff = capture_git_diff(&dir).await;
        assert!(diff.available);
        assert!(diff.truncated);

        let f_small = diff.files.iter().find(|f| f.path == "01_small.txt").unwrap();
        let f_huge = diff.files.iter().find(|f| f.path == "02_huge.txt").unwrap();
        let f_after = diff.files.iter().find(|f| f.path == "03_after.txt").unwrap();

        assert!(!f_small.truncated, "01_small.txt should not be truncated");
        assert!(f_huge.truncated, "02_huge.txt should be marked truncated");
        assert!(f_after.truncated, "03_after.txt should be marked truncated");

        let _ = fs::remove_dir_all(&dir);
    }

    async fn init_test_repo(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        run_git(dir, &["init", "-b", "main"]).await.unwrap();
        run_git(dir, &["config", "user.email", "test@roger.local"])
            .await
            .unwrap();
        run_git(dir, &["config", "user.name", "Roger Test"])
            .await
            .unwrap();
    }

    async fn commit_file(dir: &Path, name: &str, content: &str, message: &str) -> String {
        fs::write(dir.join(name), content).unwrap();
        run_git(dir, &["add", name]).await.unwrap();
        run_git(dir, &["commit", "-m", message]).await.unwrap();
        run_git(dir, &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .trim()
            .to_string()
    }

    async fn setup_origin_and_clones(prefix: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf, String) {
        let base = std::env::temp_dir().join(format!("roger-sync-{prefix}-{}", Uuid::new_v4()));
        let origin = base.join("origin.git");
        let hub = base.join("hub");
        let peer = base.join("peer");
        fs::create_dir_all(&origin).unwrap();
        run_git(&origin, &["init", "--bare", "-b", "main"])
            .await
            .unwrap();

        init_test_repo(&hub).await;
        let initial_sha = commit_file(&hub, "README.md", "v1\n", "initial").await;
        let origin_str = origin.to_string_lossy().to_string();
        run_git(&hub, &["remote", "add", "origin", &origin_str])
            .await
            .unwrap();
        run_git(&hub, &["push", "-u", "origin", "main"])
            .await
            .unwrap();

        run_git(
            &base,
            &["clone", &origin_str, peer.to_str().unwrap()],
        )
        .await
        .unwrap();
        run_git(&peer, &["config", "user.email", "peer@roger.local"])
            .await
            .unwrap();
        run_git(&peer, &["config", "user.name", "Peer Test"])
            .await
            .unwrap();

        (base, origin, hub, peer, initial_sha)
    }

    #[tokio::test]
    async fn test_sync_primary_base_clean_fast_forward_on_main() {
        let (base, _origin, hub, peer, initial_sha) = setup_origin_and_clones("ff-main").await;

        let new_sha = commit_file(&peer, "remote.txt", "from origin\n", "remote update").await;
        run_git(&peer, &["push", "origin", "main"]).await.unwrap();

        let outcome = sync_primary_base_with_origin(&hub, "main").await;
        assert_eq!(
            outcome,
            BaseSyncOutcome::FastForwarded {
                from: initial_sha,
                to: new_sha.clone(),
            }
        );
        assert_eq!(
            run_git(&hub, &["rev-parse", "HEAD"]).await.unwrap().trim(),
            new_sha
        );
        assert_eq!(
            fs::read_to_string(hub.join("remote.txt")).unwrap(),
            "from origin\n"
        );
        assert_eq!(
            sync_primary_base_with_origin(&hub, "main").await,
            BaseSyncOutcome::UpToDate
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_primary_base_other_branch_ref_only_fast_forward() {
        let (base, _origin, hub, peer, initial_sha) =
            setup_origin_and_clones("ff-other-branch").await;

        run_git(&hub, &["checkout", "-b", "feature/work"])
            .await
            .unwrap();

        let new_sha = commit_file(&peer, "remote.txt", "from origin\n", "remote update").await;
        run_git(&peer, &["push", "origin", "main"]).await.unwrap();

        let outcome = sync_primary_base_with_origin(&hub, "main").await;
        assert_eq!(
            outcome,
            BaseSyncOutcome::FastForwarded {
                from: initial_sha,
                to: new_sha.clone(),
            }
        );
        assert_eq!(
            current_git_branch(&hub).await.as_deref(),
            Some("feature/work")
        );
        assert_eq!(
            run_git(&hub, &["rev-parse", "refs/heads/main"])
                .await
                .unwrap()
                .trim(),
            new_sha
        );
        assert!(!hub.join("remote.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_primary_base_dirty_skip_reports_behind_count() {
        let (base, _origin, hub, peer, initial_sha) = setup_origin_and_clones("dirty").await;

        commit_file(&peer, "r1.txt", "1\n", "remote 1").await;
        commit_file(&peer, "r2.txt", "2\n", "remote 2").await;
        run_git(&peer, &["push", "origin", "main"]).await.unwrap();

        fs::write(hub.join("README.md"), "dirty local edit\n").unwrap();

        let outcome = sync_primary_base_with_origin(&hub, "main").await;
        assert_eq!(outcome, BaseSyncOutcome::SkippedDirty { behind: 2 });
        assert_eq!(
            run_git(&hub, &["rev-parse", "HEAD"]).await.unwrap().trim(),
            initial_sha
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_primary_base_diverged_skip_reports_ahead_and_behind() {
        let (base, _origin, hub, peer, _initial_sha) = setup_origin_and_clones("diverged").await;

        commit_file(&hub, "local.txt", "local\n", "local commit").await;

        commit_file(&peer, "r1.txt", "1\n", "remote 1").await;
        commit_file(&peer, "r2.txt", "2\n", "remote 2").await;
        run_git(&peer, &["push", "origin", "main"]).await.unwrap();

        let outcome = sync_primary_base_with_origin(&hub, "main").await;
        assert_eq!(
            outcome,
            BaseSyncOutcome::SkippedDiverged {
                ahead: 1,
                behind: 2,
            }
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_primary_base_no_origin() {
        let base = std::env::temp_dir().join(format!("roger-sync-no-origin-{}", Uuid::new_v4()));
        let hub = base.join("hub");
        init_test_repo(&hub).await;
        commit_file(&hub, "README.md", "v1\n", "initial").await;

        assert_eq!(get_origin_url(&hub).await, None);
        assert_eq!(
            sync_primary_base_with_origin(&hub, "main").await,
            BaseSyncOutcome::NoOrigin
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_primary_base_unreachable_origin_returns_fetch_failed() {
        let base = std::env::temp_dir().join(format!("roger-sync-unreach-{}", Uuid::new_v4()));
        let hub = base.join("hub");
        init_test_repo(&hub).await;
        commit_file(&hub, "README.md", "v1\n", "initial").await;

        let missing = base.join("does-not-exist.git");
        run_git(
            &hub,
            &["remote", "add", "origin", missing.to_str().unwrap()],
        )
        .await
        .unwrap();

        let outcome = sync_primary_base_with_origin(&hub, "main").await;
        match outcome {
            BaseSyncOutcome::FetchFailed { error } => assert!(!error.is_empty()),
            other => panic!("expected FetchFailed, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_add_and_verify_origin_success_and_failure_without_mutating_config() {
        let base = std::env::temp_dir().join(format!("roger-add-origin-{}", Uuid::new_v4()));
        let hub = base.join("hub");
        let origin_a = base.join("origin-a.git");
        let origin_b = base.join("origin-b.git");
        let missing = base.join("missing.git");

        init_test_repo(&hub).await;
        commit_file(&hub, "README.md", "v1\n", "initial").await;

        fs::create_dir_all(&origin_a).unwrap();
        run_git(&origin_a, &["init", "--bare", "-b", "main"])
            .await
            .unwrap();
        fs::create_dir_all(&origin_b).unwrap();
        run_git(&origin_b, &["init", "--bare", "-b", "main"])
            .await
            .unwrap();

        assert!(add_and_verify_origin(&hub, "   ").await.is_err());
        assert!(add_and_verify_origin(&hub, "-u=evil").await.is_err());
        assert!(add_and_verify_origin(&hub, missing.to_str().unwrap())
            .await
            .is_err());
        assert_eq!(get_origin_url(&hub).await, None);

        let origin_a_str = origin_a.to_string_lossy().to_string();
        let added = add_and_verify_origin(&hub, &format!("  {origin_a_str}  "))
            .await
            .unwrap();
        assert_eq!(added, origin_a_str);
        assert_eq!(get_origin_url(&hub).await.as_deref(), Some(origin_a_str.as_str()));

        assert!(add_and_verify_origin(&hub, missing.to_str().unwrap())
            .await
            .is_err());
        assert_eq!(get_origin_url(&hub).await.as_deref(), Some(origin_a_str.as_str()));

        let origin_b_str = origin_b.to_string_lossy().to_string();
        let updated = add_and_verify_origin(&hub, &origin_b_str).await.unwrap();
        assert_eq!(updated, origin_b_str);
        assert_eq!(get_origin_url(&hub).await.as_deref(), Some(origin_b_str.as_str()));

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_delete_remote_branch_deletes_thread_branch_and_refuses_main() {
        let (base, origin, hub, _peer, _initial_sha) =
            setup_origin_and_clones("delete-branch").await;

        run_git(&hub, &["checkout", "-b", "roger/test-branch"])
            .await
            .unwrap();
        commit_file(&hub, "thread.txt", "work\n", "thread commit").await;
        run_git(&hub, &["push", "origin", "roger/test-branch"])
            .await
            .unwrap();

        assert!(delete_remote_branch(&hub, "origin", "main").await.is_err());
        assert!(run_git(&origin, &["rev-parse", "--verify", "refs/heads/main"])
            .await
            .is_ok());

        delete_remote_branch(&hub, "origin", "roger/test-branch")
            .await
            .unwrap();
        assert!(run_git(
            &origin,
            &["rev-parse", "--verify", "refs/heads/roger/test-branch"]
        )
        .await
        .is_err());

        delete_remote_branch(&hub, "origin", "roger/test-branch")
            .await
            .unwrap();

        let _ = fs::remove_dir_all(&base);
    }

    async fn setup_repo_and_worktree(prefix: &str) -> (PathBuf, PathBuf, CreatedWorktree, String) {
        let base = std::env::temp_dir().join(format!("roger-wt-sync-{prefix}-{}", Uuid::new_v4()));
        let repo_dir = base.join("repo");
        let wt_root = base.join("worktrees");
        init_test_repo(&repo_dir).await;
        let initial_sha = commit_file(&repo_dir, "shared.txt", "base\n", "initial").await;
        let wt = create_git_worktree(&repo_dir, &wt_root, "repo", Some("main"), Some(prefix))
            .await
            .unwrap();
        (base, repo_dir, wt, initial_sha)
    }

    #[tokio::test]
    async fn test_sync_worktree_with_base_up_to_date() {
        let (base, repo_dir, wt, _initial_sha) = setup_repo_and_worktree("up-to-date").await;

        let outcome = sync_worktree_with_base(&repo_dir, &wt.path, "main", false)
            .await
            .unwrap();
        assert_eq!(outcome, WorktreeBaseSyncOutcome::UpToDate);

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_worktree_with_base_fast_forwarded() {
        let (base, repo_dir, wt, initial_sha) = setup_repo_and_worktree("ff").await;
        let main_sha = commit_file(&repo_dir, "main.txt", "from main\n", "main advance").await;

        let outcome = sync_worktree_with_base(&repo_dir, &wt.path, "main", false)
            .await
            .unwrap();
        assert_eq!(
            outcome,
            WorktreeBaseSyncOutcome::FastForwarded {
                from: initial_sha,
                to: main_sha.clone(),
            }
        );
        let wt_head = run_git(&wt.path, &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(wt_head, main_sha);
        assert_eq!(
            fs::read_to_string(wt.path.join("main.txt")).unwrap(),
            "from main\n"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_worktree_with_base_merged() {
        let (base, repo_dir, wt, _initial_sha) = setup_repo_and_worktree("merged").await;
        let main_sha = commit_file(&repo_dir, "main.txt", "from main\n", "main change").await;
        let wt_sha = commit_file(&wt.path, "wt.txt", "from wt\n", "wt change").await;

        let outcome = sync_worktree_with_base(&repo_dir, &wt.path, "main", false)
            .await
            .unwrap();
        let merge_commit = match outcome {
            WorktreeBaseSyncOutcome::Merged {
                base_sha,
                merge_commit,
            } => {
                assert_eq!(base_sha, main_sha);
                merge_commit
            }
            other => panic!("expected Merged, got {other:?}"),
        };

        let wt_head = run_git(&wt.path, &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(wt_head, merge_commit);
        assert!(is_ancestor(&wt.path, &main_sha, &merge_commit).await);
        assert!(is_ancestor(&wt.path, &wt_sha, &merge_commit).await);
        assert_eq!(
            fs::read_to_string(wt.path.join("main.txt")).unwrap(),
            "from main\n"
        );
        assert_eq!(
            fs::read_to_string(wt.path.join("wt.txt")).unwrap(),
            "from wt\n"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_worktree_with_base_conflicted() {
        let (base, repo_dir, wt, _initial_sha) = setup_repo_and_worktree("conflicted").await;
        let main_sha = commit_file(&repo_dir, "shared.txt", "main version\n", "main edit").await;
        let wt_sha = commit_file(&wt.path, "shared.txt", "wt version\n", "wt edit").await;

        let outcome = sync_worktree_with_base(&repo_dir, &wt.path, "main", false)
            .await
            .unwrap();
        assert_eq!(
            outcome,
            WorktreeBaseSyncOutcome::Conflicted {
                base_sha: main_sha,
                files: vec!["shared.txt".to_string()],
            }
        );

        assert!(!worktree_has_uncommitted_files(&wt.path).await.unwrap());
        assert!(
            run_git(&wt.path, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])
                .await
                .is_err()
        );
        let wt_head = run_git(&wt.path, &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(wt_head, wt_sha);

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_worktree_with_base_skipped_dirty() {
        let (base, repo_dir, wt, initial_sha) = setup_repo_and_worktree("dirty").await;
        let main_sha = commit_file(&repo_dir, "main.txt", "from main\n", "main change").await;
        fs::write(wt.path.join("shared.txt"), "uncommitted edit\n").unwrap();

        let outcome = sync_worktree_with_base(&repo_dir, &wt.path, "main", false)
            .await
            .unwrap();
        assert_eq!(
            outcome,
            WorktreeBaseSyncOutcome::SkippedDirty { base_sha: main_sha }
        );
        assert_eq!(
            fs::read_to_string(wt.path.join("shared.txt")).unwrap(),
            "uncommitted edit\n"
        );
        let wt_head = run_git(&wt.path, &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(wt_head, initial_sha);

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_sync_worktree_with_base_skipped_diverged() {
        let (base, repo_dir, wt, _initial_sha) = setup_repo_and_worktree("diverged").await;
        let main_sha = commit_file(&repo_dir, "main.txt", "from main\n", "main change").await;
        let wt_sha = commit_file(&wt.path, "wt.txt", "from wt\n", "wt change").await;

        let outcome = sync_worktree_with_base(&repo_dir, &wt.path, "main", true)
            .await
            .unwrap();
        assert_eq!(
            outcome,
            WorktreeBaseSyncOutcome::SkippedDiverged { base_sha: main_sha }
        );
        let wt_head = run_git(&wt.path, &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(wt_head, wt_sha);

        let _ = fs::remove_dir_all(&base);
    }
}
