use super::checkout_queue::{resolve_task_repo_default_branch, resolve_task_repo_path};
use super::media_snapshot;
use super::store::{self, UpdateOrchTaskParams};
use super::types::{OrchEvent, OrchTask, OrchTaskStatus};
use crate::db::Database;
use crate::state::AppState;
use crate::models::Project;
use crate::workspace::git_diff::{
    self, is_thread_branch, run_git_with_timeout, TRASH_WORKTREES_DIR,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const STARTUP_DELAY: Duration = Duration::from_secs(5 * 60);
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const UNOWNED_IDLE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const GIT_TIMEOUT_SECS: u64 = 60;
#[cfg(not(target_os = "linux"))]
const LSOF_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(target_os = "macos")]
const LSOF: &str = "/usr/sbin/lsof";
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const LSOF: &str = "lsof";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OrphanWorktreeEntry {
    pub path: String,
    pub project_dir: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OrphanWorktreeReport {
    pub worktrees_dir: String,
    pub referenced_count: usize,
    pub orphans: Vec<OrphanWorktreeEntry>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PruneOrphanWorktreesReport {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
    pub remaining_orphans: usize,
    pub kept: Vec<KeptWorktree>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct KeptWorktree {
    pub path: String,
    pub reason: &'static str,
}

fn collect_referenced_worktrees(db: &Database) -> Result<HashSet<PathBuf>, String> {
    let mut raw_paths: Vec<String> = Vec::new();
    db.with_conn(|conn| {
        for sql in [
            "SELECT worktree_path FROM orch_tasks WHERE worktree_path IS NOT NULL AND trim(worktree_path) != '' AND home_machine_id IS NULL",
            "SELECT worktree_path FROM chats WHERE worktree_path IS NOT NULL AND trim(worktree_path) != ''",
        ] {
            let mut stmt = conn
                .prepare(sql)
                .map_err(|e| format!("prepare worktree ref query: {e}"))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| format!("query worktree refs: {e}"))?;
            for row in rows {
                let value = row.map_err(|e| format!("read worktree ref: {e}"))?;
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    raw_paths.push(trimmed.to_string());
                }
            }
        }
        Ok(())
    })?;

    let mut refs = HashSet::new();
    for raw in raw_paths {
        let p = PathBuf::from(&raw);
        if let Ok(canon) = std::fs::canonicalize(&p) {
            refs.insert(canon);
        }
        refs.insert(p);
    }
    Ok(refs)
}

fn is_referenced(path: &Path, refs: &HashSet<PathBuf>) -> bool {
    if refs.contains(path) {
        return true;
    }
    std::fs::canonicalize(path)
        .ok()
        .is_some_and(|canon| refs.contains(&canon))
}

pub fn find_orphan_worktrees(db: &Database) -> Result<OrphanWorktreeReport, String> {
    let refs = collect_referenced_worktrees(db)?;
    let root = &db.worktrees_dir;
    let mut orphans = Vec::new();

    if root.is_dir() {
        let project_entries =
            std::fs::read_dir(root).map_err(|e| format!("read worktrees dir: {e}"))?;
        for project_entry in project_entries.flatten() {
            let project_path = project_entry.path();
            if !project_path.is_dir() {
                continue;
            }
            let project_dir = project_entry.file_name().to_string_lossy().to_string();
            if is_reserved_dir(&project_dir) {
                continue;
            }
            if project_path.join(".git").exists() {
                if !is_referenced(&project_path, &refs) {
                    orphans.push(OrphanWorktreeEntry {
                        path: project_path.to_string_lossy().to_string(),
                        project_dir: String::new(),
                        name: project_dir,
                    });
                }
                continue;
            }
            let Ok(wt_entries) = std::fs::read_dir(&project_path) else {
                continue;
            };
            for wt_entry in wt_entries.flatten() {
                let wt_path = wt_entry.path();
                if !wt_path.is_dir() {
                    continue;
                }
                if !is_referenced(&wt_path, &refs) {
                    orphans.push(OrphanWorktreeEntry {
                        path: wt_path.to_string_lossy().to_string(),
                        project_dir: project_dir.clone(),
                        name: wt_entry.file_name().to_string_lossy().to_string(),
                    });
                }
            }
        }
    }

    orphans.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(OrphanWorktreeReport {
        worktrees_dir: root.to_string_lossy().to_string(),
        referenced_count: refs.len(),
        orphans,
    })
}

pub fn spawn_sweeper(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        git_diff::empty_worktree_trash(&state.db.worktrees_dir).await;
        tokio::time::sleep(STARTUP_DELAY).await;
        loop {
            match sweep(&state, SystemTime::now()).await {
                Ok(report) => eprintln!("{}", report.log_line()),
                Err(e) => eprintln!("[worktree_gc] sweep failed: {e}"),
            }
            tokio::time::sleep(SWEEP_INTERVAL).await;
        }
    })
}

#[derive(Default)]
pub(super) struct SweepReport {
    pub(super) removed: Vec<String>,
    failed: Vec<String>,
    kept: Vec<KeptWorktree>,
}

impl SweepReport {
    fn log_line(&self) -> String {
        let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
        for kept in &self.kept {
            *reasons.entry(kept.reason).or_default() += 1;
        }
        let reasons: Vec<String> = reasons
            .into_iter()
            .map(|(reason, count)| format!("{reason}: {count}"))
            .collect();
        format!(
            "[worktree_gc] removed {} [{}], failed {} [{}], kept {} [{}]",
            self.removed.len(),
            self.removed.join(", "),
            self.failed.len(),
            self.failed.join(", "),
            self.kept.len(),
            reasons.join(", ")
        )
    }
}

enum Skip {
    Kept(&'static str),
    Failed(String),
}

pub(super) async fn sweep(state: &AppState, now: SystemTime) -> Result<SweepReport, String> {
    let mut report = SweepReport::default();
    git_diff::empty_worktree_trash(&state.db.worktrees_dir).await;
    for worktree in managed_worktrees(&state.db.worktrees_dir)? {
        let path = worktree.to_string_lossy().to_string();
        match sweep_one(state, &worktree, now).await {
            Ok(()) => report.removed.push(path),
            Err(Skip::Kept(reason)) => report.kept.push(KeptWorktree { path, reason }),
            Err(Skip::Failed(e)) => report.failed.push(format!("{path}: {e}")),
        }
    }
    sweep_readonly_worktrees(state, &mut report).await;
    Ok(report)
}

async fn sweep_readonly_worktrees(state: &AppState, report: &mut SweepReport) {
    let ro_root = state
        .db
        .worktrees_dir
        .join(crate::worker::server::READONLY_WORKTREES_DIR);
    if !ro_root.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&ro_root) else {
        return;
    };
    for entry in entries.flatten() {
        let task_dir = entry.path();
        if !is_real_dir(&task_dir) {
            continue;
        }
        let task_id = entry.file_name().to_string_lossy().to_string();
        if state.orchestrator.is_task_active(&task_id).await
            || state.orchestrator.is_merge_active(&task_id).await
        {
            continue;
        }
        let removable = match store::get_task(&state.db, &task_id) {
            Ok(None) => true,
            Ok(Some(task)) => is_finished(&task),
            Err(_) => false,
        };
        if !removable {
            continue;
        }
        let path = task_dir.to_string_lossy().to_string();
        match crate::worker::server::cleanup_readonly_worktrees_for_task(
            &state.db.worktrees_dir,
            &task_id,
        )
        .await
        {
            Ok(()) => report.removed.push(path),
            Err(e) => report.failed.push(format!("{path}: {e}")),
        }
    }
}

fn managed_worktrees(root: &Path) -> Result<Vec<PathBuf>, String> {
    let folders = |dir: &Path| -> Result<Vec<PathBuf>, String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
            let path = entry
                .map_err(|e| format!("read {}: {e}", dir.display()))?
                .path();
            if is_real_dir(&path) {
                found.push(path);
            }
        }
        Ok(found)
    };
    let mut worktrees = Vec::new();
    for project in folders(root)? {
        if project
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_reserved_dir)
        {
            continue;
        }
        if !project.join(".git").exists() {
            worktrees.extend(folders(&project)?);
        }
    }
    worktrees.sort();
    Ok(worktrees)
}

fn is_reserved_dir(name: &str) -> bool {
    name == crate::worker::server::READONLY_WORKTREES_DIR || name == TRASH_WORKTREES_DIR
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

pub(super) async fn remove_after_merge(
    state: &AppState,
    task: &OrchTask,
    repo: &Path,
    worktree: &Path,
) -> Result<(), String> {
    if !worktree.is_dir() {
        return delete_merged_branch(state, task, repo).await;
    }
    let worktree = as_managed_path(&state.db.worktrees_dir, worktree);
    let mut claimed = Vec::new();
    let result = remove_claimed(
        state,
        &worktree,
        SystemTime::now(),
        std::slice::from_ref(task),
        &mut claimed,
    )
    .await;
    for id in claimed {
        state.orchestrator.release_active_merge(&id).await;
    }
    result.map_err(|skip| match skip {
        Skip::Kept(reason) => reason.to_string(),
        Skip::Failed(e) => e,
    })
}

/// why: git reports resolved paths, while the worktrees folder may be reached through a symlink.
fn as_managed_path(root: &Path, worktree: &Path) -> PathBuf {
    match (std::fs::canonicalize(root), std::fs::canonicalize(worktree)) {
        (Ok(real_root), Ok(real)) => real
            .strip_prefix(&real_root)
            .map(|inside| root.join(inside))
            .unwrap_or_else(|_| worktree.to_path_buf()),
        _ => worktree.to_path_buf(),
    }
}

async fn delete_merged_branch(
    state: &AppState,
    task: &OrchTask,
    repo: &Path,
) -> Result<(), String> {
    let Some(branch) = task.branch.as_deref().filter(|b| is_thread_branch(b)) else {
        return Ok(());
    };
    let Some(tip) = resolve_branch(repo, branch).await else {
        return Ok(());
    };
    let Some((_, bases)) = resolve_base(repo, task.base_branch.as_deref()).await else {
        return Ok(());
    };
    let tasks = store::list_tasks_here(&state.db)?;
    if is_base_of_open_thread(branch, &tasks) || !is_contained(repo, &tip, &bases, false).await {
        return Ok(());
    }
    git_diff::remove_git_worktree(repo, &state.db.worktrees_dir, Path::new(""), Some(branch)).await
}

fn is_base_of_open_thread(branch: &str, tasks: &[OrchTask]) -> bool {
    tasks
        .iter()
        .any(|t| !is_finished(t) && t.base_branch.as_deref() == Some(branch))
}

async fn is_contained(repo: &Path, tip: &str, bases: &[String], accept_squash: bool) -> bool {
    for base in bases {
        if git_answer(repo, &["merge-base", "--is-ancestor", tip, base])
            .await
            .is_some()
            || (accept_squash && git_diff::branch_changes_already_in_base(repo, base, tip).await)
        {
            return true;
        }
    }
    false
}

async fn sweep_one(state: &AppState, worktree: &Path, now: SystemTime) -> Result<(), Skip> {
    let found = assess(&state.db, worktree, now).await.map_err(Skip::Kept)?;
    let mut claimed = Vec::new();
    let result = remove_claimed(state, worktree, now, &found.owners, &mut claimed).await;
    for id in claimed {
        state.orchestrator.release_active_merge(&id).await;
    }
    result
}

/// why: a claimed merge stops new turns from starting while the folder is checked and removed.
async fn remove_claimed(
    state: &AppState,
    worktree: &Path,
    now: SystemTime,
    owners: &[OrchTask],
    claimed: &mut Vec<String>,
) -> Result<(), Skip> {
    for task in owners {
        if !state.orchestrator.try_claim_active_merge(&task.id).await {
            return Err(Skip::Kept("thread is merging"));
        }
        claimed.push(task.id.clone());
        if state.orchestrator.is_task_active(&task.id).await {
            return Err(Skip::Kept("thread is running"));
        }
    }
    for task in owners {
        media_snapshot::refresh(&state.db, &task.id);
    }
    let confirmed = assess(&state.db, worktree, now).await.map_err(Skip::Kept)?;
    if confirmed.owners.iter().any(|t| !claimed.contains(&t.id)) {
        return Err(Skip::Kept("changed while being checked"));
    }
    git_diff::remove_git_worktree(
        &confirmed.repo,
        &state.db.worktrees_dir,
        worktree,
        confirmed.branch.as_deref(),
    )
    .await
    .map_err(Skip::Failed)?;

    for task in &confirmed.owners {
        let _ = crate::worker::server::cleanup_readonly_worktrees_for_task(
            &state.db.worktrees_dir,
            &task.id,
        )
        .await;
        let _ = state.acp_manager.evict_chat_sessions(&task.id).await;
        let patch = UpdateOrchTaskParams {
            worktree_path: Some(None),
            preserve_updated_at: true,
            ..Default::default()
        };
        match store::update_task(&state.db, &task.id, patch) {
            Ok(Some(task)) => state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task }),
            Ok(None) => {}
            Err(e) => eprintln!(
                "[worktree_gc] failed to clear the removed worktree of {}: {e}",
                task.id
            ),
        }
    }
    Ok(())
}

struct Removable {
    repo: PathBuf,
    branch: Option<String>,
    owners: Vec<OrchTask>,
}

async fn assess(
    db: &Database,
    worktree: &Path,
    now: SystemTime,
) -> Result<Removable, &'static str> {
    let in_project_folder = worktree.parent().is_some_and(|project| {
        project.parent() == Some(db.worktrees_dir.as_path())
            && is_real_dir(project)
            && is_real_dir(worktree)
    });
    if !in_project_folder {
        return Err("not inside a project folder");
    }
    let link = read_worktree_link(worktree).ok_or("not a readable git worktree")?;
    let real = std::fs::canonicalize(worktree).map_err(|_| "not a readable git worktree")?;

    let unreadable = |e: String| {
        eprintln!(
            "[worktree_gc] failed to read what uses {}: {e}",
            real.display()
        );
        "could not tell what uses it"
    };
    let tasks = store::list_tasks_here(db).map_err(unreadable)?;
    let projects = db.list_projects().map_err(unreadable)?;
    let settings = db.get_settings().map_err(unreadable)?;
    if chat_worktrees(db)
        .map_err(unreadable)?
        .iter()
        .any(|path| is_inside(path, &real))
    {
        return Err("used by a chat");
    }
    if projects.iter().any(|p| is_inside(&p.path, &real))
        || is_inside(&settings.antigravity_working_dir, &real)
    {
        return Err("used as a project folder");
    }
    let owners: Vec<OrchTask> = tasks
        .iter()
        .filter(|t| {
            t.worktree_path
                .as_deref()
                .is_some_and(|p| is_inside(p, &real))
        })
        .cloned()
        .collect();
    for task in &owners {
        check_finished_with(db, task, &tasks)?;
        if !can_get_worktree_back(
            task,
            &projects,
            &settings.antigravity_working_dir,
            &link.repo,
        ) {
            return Err("thread could not get a worktree back");
        }
    }

    if owners.is_empty() && !is_idle(&real, &link.admin, now).await? {
        return Err("changed in the last 7 days");
    }
    check_git_state(&real, &link.admin).await?;
    let branch = merged_branch(&real, &link.repo, &owners, &tasks, &projects).await?;
    if has_live_process(&real).await {
        return Err("a process is running in it");
    }
    ensure_clean(&real).await?;
    Ok(Removable {
        repo: link.repo,
        branch,
        owners,
    })
}

fn chat_worktrees(db: &Database) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare("SELECT worktree_path FROM chats WHERE worktree_path IS NOT NULL")
            .map_err(|e| format!("prepare chat worktree query: {e}"))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("query chat worktrees: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("read chat worktrees: {e}"))
    })
}

fn is_inside(path: &str, worktree: &Path) -> bool {
    let path = Path::new(path.trim());
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .starts_with(worktree)
}

fn is_finished(task: &OrchTask) -> bool {
    matches!(
        task.status,
        OrchTaskStatus::Completed | OrchTaskStatus::Cancelled
    )
}

fn check_finished_with(
    db: &Database,
    task: &OrchTask,
    tasks: &[OrchTask],
) -> Result<(), &'static str> {
    if !is_finished(task) {
        return Err("thread not finished");
    }
    if task.is_blocked() {
        return Err("thread is on hold");
    }
    if task.merge_queued || task.merge_in_progress || task.conflict_resolution.is_some() {
        return Err("merge pending");
    }
    if !task.queued_messages.is_empty() {
        return Err("messages waiting to be sent");
    }
    let decisions = store::list_decisions(db, Some(&task.id)).map_err(|e| {
        eprintln!("[worktree_gc] failed to read decisions of {}: {e}", task.id);
        "could not tell what uses it"
    })?;
    if decisions.iter().any(|d| d.status == "pending") {
        return Err("question waiting for an answer");
    }
    if tasks
        .iter()
        .any(|t| t.parent_task_id.as_deref() == Some(task.id.as_str()) && !is_finished(t))
    {
        return Err("open sub-threads");
    }
    if tasks
        .iter()
        .any(|t| task.parent_task_id.as_deref() == Some(t.id.as_str()) && !is_finished(t))
    {
        return Err("parent thread still open");
    }
    Ok(())
}

/// why: without this a follow-up message would run the agent in the main checkout.
fn can_get_worktree_back(
    task: &OrchTask,
    projects: &[Project],
    working_dir: &str,
    repo: &Path,
) -> bool {
    let is_in_repo = |dir: &str| {
        let dir = dir.trim();
        !dir.is_empty()
            && matches!(
                (std::fs::canonicalize(dir), std::fs::canonicalize(repo)),
                (Ok(dir), Ok(repo)) if dir.starts_with(&repo)
            )
    };
    match task
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => projects.iter().any(|p| {
            p.id == id
                && (p.default_use_worktree || task.merged_at.is_some())
                && is_in_repo(resolve_task_repo_path(p, task.repo_id.as_deref()))
        }),
        None => is_in_repo(working_dir),
    }
}

struct WorktreeLink {
    repo: PathBuf,
    admin: PathBuf,
}

fn read_worktree_link(worktree: &Path) -> Option<WorktreeLink> {
    let gitlink = worktree.join(".git");
    let link = std::fs::read_to_string(&gitlink).ok()?;
    let admin =
        std::fs::canonicalize(worktree.join(link.trim().strip_prefix("gitdir:")?.trim())).ok()?;
    let admins = admin.parent()?;
    let common = admins.parent()?;
    if admins.file_name()? != "worktrees" || common.file_name()? != ".git" {
        return None;
    }
    let back = std::fs::read_to_string(admin.join("gitdir")).ok()?;
    if std::fs::canonicalize(admin.join(back.trim())).ok()?
        != std::fs::canonicalize(&gitlink).ok()?
    {
        return None;
    }
    let repo = common.parent()?.to_path_buf();
    Some(WorktreeLink { repo, admin })
}

async fn is_idle(worktree: &Path, admin: &Path, now: SystemTime) -> Result<bool, &'static str> {
    let listed = git(
        worktree,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )
    .await?;
    let mut paths = vec![
        worktree.to_path_buf(),
        admin.join("HEAD"),
        admin.join("index"),
        admin.join("logs/HEAD"),
    ];
    paths.extend(
        listed
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(|p| worktree.join(p)),
    );
    tokio::task::spawn_blocking(move || {
        for path in paths {
            match std::fs::symlink_metadata(&path).and_then(|m| m.modified()) {
                Ok(modified) => {
                    if !now
                        .duration_since(modified)
                        .is_ok_and(|age| age >= UNOWNED_IDLE)
                    {
                        return Ok(false);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    eprintln!("[worktree_gc] failed to read {}: {e}", path.display());
                    return Err("could not read file times");
                }
            }
        }
        Ok(true)
    })
    .await
    .map_err(|e| {
        eprintln!("[worktree_gc] file time task failed: {e}");
        "could not read file times"
    })?
}

async fn git(dir: &Path, args: &[&str]) -> Result<String, &'static str> {
    let mut full = vec!["--no-optional-locks"];
    full.extend_from_slice(args);
    run_git_with_timeout(dir, &full, GIT_TIMEOUT_SECS)
        .await
        .map_err(|e| {
            eprintln!(
                "[worktree_gc] git {} failed in {}: {e}",
                args.join(" "),
                dir.display()
            );
            "git check failed"
        })
}

async fn git_answer(dir: &Path, args: &[&str]) -> Option<String> {
    run_git_with_timeout(dir, args, GIT_TIMEOUT_SECS)
        .await
        .ok()
        .map(|out| out.trim().to_string())
}

async fn ensure_clean(worktree: &Path) -> Result<(), &'static str> {
    let status = git(
        worktree,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )
    .await?;
    if status.trim().is_empty() {
        Ok(())
    } else {
        Err("uncommitted changes")
    }
}

async fn check_git_state(worktree: &Path, admin: &Path) -> Result<(), &'static str> {
    for (marker, reason) in [
        ("locked", "locked"),
        ("index.lock", "git is busy in it"),
        ("MERGE_HEAD", "merge in progress"),
        ("rebase-merge", "rebase in progress"),
        ("rebase-apply", "rebase in progress"),
        ("CHERRY_PICK_HEAD", "cherry-pick in progress"),
        ("REVERT_HEAD", "revert in progress"),
        ("sequencer", "cherry-pick or revert in progress"),
        ("BISECT_LOG", "bisect in progress"),
        ("modules", "has submodules"),
    ] {
        if admin.join(marker).try_exists().unwrap_or(true) {
            return Err(reason);
        }
    }
    ensure_clean(worktree).await?;

    let tags = git(worktree, &["ls-files", "-v"]).await?;
    if tags
        .lines()
        .any(|line| line.starts_with(|tag: char| tag == 'S' || tag.is_ascii_lowercase()))
    {
        return Err("has files hidden from git status");
    }
    let index = git(worktree, &["ls-files", "-s", "-z"]).await?;
    let has_populated_submodule = index
        .split('\0')
        .filter(|entry| entry.starts_with("160000 "))
        .filter_map(|entry| entry.split_once('\t'))
        .any(|(_, path)| worktree.join(path).join(".git").exists());
    if has_populated_submodule {
        return Err("has submodules");
    }
    let listed = git(worktree, &["worktree", "list", "--porcelain"]).await?;
    let holds_worktree = listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .any(|path| path != worktree && path.starts_with(worktree));
    if holds_worktree {
        return Err("holds another worktree");
    }
    Ok(())
}

async fn resolve_branch(repo: &Path, name: &str) -> Option<String> {
    for prefix in ["refs/heads/", "refs/remotes/"] {
        let spec = format!("{prefix}{name}^{{commit}}");
        if let Some(commit) = git_answer(repo, &["rev-parse", "--verify", "--quiet", &spec]).await {
            return Some(commit);
        }
    }
    None
}

async fn resolve_base(repo: &Path, wanted: Option<&str>) -> Option<(String, Vec<String>)> {
    let candidates = match wanted {
        Some(name) => vec![name.to_string()],
        None => git_answer(
            repo,
            &[
                "symbolic-ref",
                "--quiet",
                "--short",
                "refs/remotes/origin/HEAD",
            ],
        )
        .await
        .into_iter()
        .chain(["main".to_string(), "master".to_string()])
        .collect(),
    };
    for name in candidates {
        let mut commits: Vec<String> = resolve_branch(repo, &name).await.into_iter().collect();
        commits.extend(resolve_branch(repo, &format!("origin/{name}")).await);
        if !commits.is_empty() {
            return Some((name, commits));
        }
    }
    None
}

async fn merged_branch(
    worktree: &Path,
    repo: &Path,
    owners: &[OrchTask],
    tasks: &[OrchTask],
    projects: &[Project],
) -> Result<Option<String>, &'static str> {
    let head = git(worktree, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    let mut tips = vec![head.trim().to_string()];
    let mut branches: Vec<String> =
        git_answer(worktree, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .await
            .into_iter()
            .collect();
    for branch in owners.iter().filter_map(|t| t.branch.as_ref()) {
        if is_thread_branch(branch)
            && !branches.contains(branch)
            && resolve_branch(repo, branch).await.is_some()
        {
            branches.push(branch.clone());
        }
    }
    for branch in &branches {
        tips.push(
            resolve_branch(repo, branch)
                .await
                .ok_or("unmerged commits")?,
        );
    }

    let repo_path = std::fs::canonicalize(repo).map_err(|_| "base branch not found")?;
    let wanted: Vec<Option<&str>> = if owners.is_empty() {
        vec![projects
            .iter()
            .filter(|p| std::fs::canonicalize(&p.path).is_ok_and(|path| path == repo_path))
            .find_map(|p| p.default_branch.as_deref())]
    } else {
        owners
            .iter()
            .map(|task| {
                task.base_branch.as_deref().or_else(|| {
                    projects
                        .iter()
                        .find(|p| task.project_id.as_deref() == Some(p.id.as_str()))
                        .and_then(|p| resolve_task_repo_default_branch(p, task.repo_id.as_deref()))
                })
            })
            .collect()
    };
    for wanted in wanted {
        let wanted = wanted.map(str::trim).filter(|name| !name.is_empty());
        let (name, bases) = resolve_base(repo, wanted)
            .await
            .ok_or("base branch not found")?;
        if branches.contains(&name) && is_thread_branch(&name) {
            return Err("base branch is its own branch");
        }
        for tip in &tips {
            if !is_contained(repo, tip, &bases, !owners.is_empty()).await {
                return Err("unmerged commits");
            }
        }
    }

    Ok(branches.into_iter().find(|branch| {
        is_thread_branch(branch) && !is_base_of_open_thread(branch, tasks)
    }))
}

#[cfg(any(target_os = "linux", test))]
fn has_live_process_procfs(proc_root: &Path, worktree: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return true;
    };
    for entry in entries.flatten() {
        let is_pid = entry
            .file_name()
            .to_str()
            .is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()));
        if !is_pid {
            continue;
        }
        if let Ok(cwd) = std::fs::read_link(entry.path().join("cwd")) {
            if cwd.starts_with(worktree) {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
async fn has_live_process(worktree: &Path) -> bool {
    let worktree = worktree.to_path_buf();
    tokio::task::spawn_blocking(move || has_live_process_procfs(Path::new("/proc"), &worktree))
        .await
        .unwrap_or(true)
}

#[cfg(not(target_os = "linux"))]
async fn has_live_process(worktree: &Path) -> bool {
    let mut command = tokio::process::Command::new(LSOF);
    command
        .args(["-a", "-d", "cwd", "-w", "-F", "pn"])
        // why: in other locales lsof escapes non-ASCII paths, which would then not match.
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = match tokio::time::timeout(LSOF_TIMEOUT, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => {
            eprintln!("[worktree_gc] failed to run lsof: {e}");
            return true;
        }
        Err(_) => {
            eprintln!("[worktree_gc] lsof timed out");
            return true;
        }
    };
    let listing = String::from_utf8_lossy(&output.stdout);
    let own = format!("p{}", std::process::id());
    if !listing.lines().any(|line| line == own) {
        eprintln!("[worktree_gc] lsof did not list this process, so its answer is not trusted");
        return true;
    }
    listing
        .lines()
        .filter_map(|line| line.strip_prefix('n'))
        .any(|dir| Path::new(dir).starts_with(worktree))
}

pub async fn prune_orphan_worktrees(db: &Database) -> Result<PruneOrphanWorktreesReport, String> {
    prune_orphan_worktrees_at(db, SystemTime::now()).await
}

async fn prune_orphan_worktrees_at(
    db: &Database,
    now: SystemTime,
) -> Result<PruneOrphanWorktreesReport, String> {
    let report = find_orphan_worktrees(db)?;
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    let mut kept = Vec::new();

    for entry in report.orphans {
        let worktree = PathBuf::from(&entry.path);
        let outcome = if is_empty_dir(&worktree) {
            std::fs::remove_dir(&worktree).map_err(|e| Skip::Failed(e.to_string()))
        } else {
            prune_one(db, &worktree, now).await
        };
        match outcome {
            Ok(()) => removed.push(entry.path),
            Err(Skip::Kept(reason)) => kept.push(KeptWorktree {
                path: entry.path,
                reason,
            }),
            Err(Skip::Failed(e)) => failed.push(format!("{}: {e}", entry.path)),
        }
    }

    let ro_root = db
        .worktrees_dir
        .join(crate::worker::server::READONLY_WORKTREES_DIR);
    if ro_root.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&ro_root) {
            for entry in entries.flatten() {
                let task_dir = entry.path();
                if !is_real_dir(&task_dir) {
                    continue;
                }
                let task_id = entry.file_name().to_string_lossy().to_string();
                let removable = match store::get_task(db, &task_id) {
                    Ok(None) => true,
                    Ok(Some(task)) => is_finished(&task),
                    Err(_) => false,
                };
                if removable {
                    let path = task_dir.to_string_lossy().to_string();
                    match crate::worker::server::cleanup_readonly_worktrees_for_task(
                        &db.worktrees_dir,
                        &task_id,
                    )
                    .await
                    {
                        Ok(()) => removed.push(path),
                        Err(e) => failed.push(format!("{path}: {e}")),
                    }
                }
            }
        }
    }

    if db.worktrees_dir.is_dir() {
        let entries =
            std::fs::read_dir(&db.worktrees_dir).map_err(|e| format!("read worktrees dir: {e}"))?;
        for entry in entries.flatten() {
            let dir = entry.path();
            if is_empty_dir(&dir) {
                if let Err(e) = std::fs::remove_dir(&dir) {
                    eprintln!("[worktree_gc] failed to remove {}: {e}", dir.display());
                }
            }
        }
    }

    let remaining_orphans = find_orphan_worktrees(db)?.orphans.len();
    Ok(PruneOrphanWorktreesReport {
        removed,
        failed,
        remaining_orphans,
        kept,
    })
}

fn is_empty_dir(dir: &Path) -> bool {
    is_real_dir(dir) && std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
}

async fn prune_one(db: &Database, worktree: &Path, now: SystemTime) -> Result<(), Skip> {
    let found = assess(db, worktree, now).await.map_err(Skip::Kept)?;
    if !found.owners.is_empty() {
        return Err(Skip::Kept("used by a thread"));
    }
    git_diff::remove_git_worktree(
        &found.repo,
        &db.worktrees_dir,
        worktree,
        found.branch.as_deref(),
    )
    .await
    .map_err(Skip::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::store::{
        CreateOrchDecisionParams, CreateOrchTaskParams,
    };
    use crate::models::CreateChatReq;
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::json;
    use uuid::Uuid;

    struct Fixture {
        tmp: PathBuf,
        repo: PathBuf,
        state: AppState,
        project_id: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    async fn run(dir: &Path, args: &[&str]) -> String {
        run_git_with_timeout(dir, args, GIT_TIMEOUT_SECS)
            .await
            .unwrap()
    }

    async fn commit(dir: &Path, file: &str) {
        std::fs::write(dir.join(file), file).unwrap();
        run(dir, &["add", "-A"]).await;
        run(dir, &["commit", "-qm", file]).await;
    }

    impl Fixture {
        async fn new() -> Self {
            let tmp = std::env::temp_dir().join(format!("roger-gc-{}", Uuid::new_v4()));
            let repo = tmp.join("repo");
            std::fs::create_dir_all(&repo).unwrap();
            run(&repo, &["init", "-q", "-b", "main"]).await;
            run(&repo, &["config", "user.email", "test@example.invalid"]).await;
            run(&repo, &["config", "user.name", "Test"]).await;
            std::fs::write(repo.join(".gitignore"), "ignored/\n").unwrap();
            commit(&repo, "README.md").await;

            let data = tmp.join("data");
            let db = Database::open(&data).unwrap();
            db.with_conn(store::init_orchestrator_tables).unwrap();
            let agents = AgentRegistry::open_in_temp().unwrap();
            let state = AppState::new_with_data_dir(db, agents, data, 0);
            let project = state
                .db
                .create_project(
                    serde_json::from_value(json!({
                        "name": "repo",
                        "path": repo.to_string_lossy(),
                    }))
                    .unwrap(),
                )
                .unwrap();
            Self {
                tmp,
                repo,
                state,
                project_id: project.id,
            }
        }

        async fn worktree(&self, name: &str) -> PathBuf {
            git_diff::create_git_worktree(
                &self.repo,
                &self.state.db.worktrees_dir,
                "repo",
                Some("main"),
                Some(name),
            )
            .await
            .unwrap()
            .path
        }

        async fn task(&self, worktree: &Path, status: OrchTaskStatus) -> OrchTask {
            let branch = run(worktree, &["branch", "--show-current"]).await;
            let task = store::create_task(
                &self.state.db,
                CreateOrchTaskParams {
                    title: "Thread".to_string(),
                    goal: "Goal".to_string(),
                    project_id: Some(self.project_id.clone()),
                    branch: Some(branch.trim().to_string()),
                    base_branch: Some("main".to_string()),
                    worktree_path: Some(worktree.to_string_lossy().to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
            store::update_task(
                &self.state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(status),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap()
        }

        async fn finished(&self, name: &str) -> (PathBuf, OrchTask) {
            let worktree = self.worktree(name).await;
            let task = self.task(&worktree, OrchTaskStatus::Completed).await;
            (worktree, task)
        }

        fn reload(&self, task: &OrchTask) -> OrchTask {
            store::get_task(&self.state.db, &task.id).unwrap().unwrap()
        }
    }

    fn reason_for<'a>(kept: &'a [KeptWorktree], worktree: &Path) -> &'a str {
        kept.iter()
            .find(|k| Path::new(&k.path) == worktree)
            .map(|k| k.reason)
            .unwrap_or("not kept")
    }

    fn later() -> SystemTime {
        SystemTime::now() + UNOWNED_IDLE + Duration::from_secs(60)
    }

    #[tokio::test]
    async fn finished_clean_and_merged_worktree_goes_at_once() {
        let f = Fixture::new().await;
        let (worktree, task) = f.finished("done").await;
        commit(&worktree, "work.txt").await;
        let branch = task.branch.clone().unwrap();
        run(&f.repo, &["merge", "-q", "--no-ff", &branch]).await;
        std::fs::create_dir_all(worktree.join("ignored")).unwrap();
        std::fs::write(worktree.join("ignored/build"), "x").unwrap();
        let old_ts = "2026-01-05T12:00:00Z";
        f.state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE orch_tasks SET created_at = ?1, updated_at = ?1 WHERE id = ?2",
                    rusqlite::params![old_ts, task.id],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();

        let report = sweep(&f.state, SystemTime::now()).await.unwrap();

        assert_eq!(report.removed, [worktree.to_string_lossy().to_string()]);
        assert!(report.failed.is_empty());
        assert!(!worktree.exists());
        assert_eq!(run(&f.repo, &["branch", "--list", &branch]).await, "");
        let reloaded = f.reload(&task);
        assert_eq!(reloaded.worktree_path, None);
        assert_eq!(reloaded.updated_at, old_ts);
        assert!(!f.state.orchestrator.is_merge_active(&task.id).await);

        let reopened = crate::orchestrator::runner::ensure_task_worktree(
            &f.state,
            &f.reload(&task),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(Path::new(&reopened.worktree_path.unwrap())
            .join("work.txt")
            .is_file());
    }

    #[tokio::test]
    async fn a_cancelled_thread_gets_a_new_worktree_when_reopened() {
        let f = Fixture::new().await;
        let (worktree, task) = f.finished("cancelled").await;
        store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Cancelled),
                ..Default::default()
            },
        )
        .unwrap();

        sweep(&f.state, SystemTime::now()).await.unwrap();
        assert!(!worktree.exists());

        let reopened = crate::orchestrator::runner::ensure_task_worktree(
            &f.state,
            &f.reload(&task),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(Path::new(&reopened.worktree_path.unwrap()).is_dir());
    }

    #[tokio::test]
    async fn anything_still_wanted_is_kept() {
        let f = Fixture::new().await;

        let (modified, _) = f.finished("modified").await;
        std::fs::write(modified.join("README.md"), "changed").unwrap();
        let (untracked, _) = f.finished("untracked").await;
        std::fs::write(untracked.join("new.txt"), "new").unwrap();
        let (unmerged, _) = f.finished("unmerged").await;
        commit(&unmerged, "unmerged.txt").await;
        let (hidden, _) = f.finished("hidden").await;
        run(
            &hidden,
            &["update-index", "--assume-unchanged", "README.md"],
        )
        .await;
        std::fs::write(hidden.join("README.md"), "changed").unwrap();

        let running = f.worktree("running").await;
        f.task(&running, OrchTaskStatus::Running).await;
        let (active, active_task) = f.finished("active").await;
        let _registration = f
            .state
            .orchestrator
            .try_register_active_task(&active_task.id)
            .await
            .unwrap();
        let (asked, asked_task) = f.finished("asked").await;
        store::create_decision(
            &f.state.db,
            CreateOrchDecisionParams {
                task_id: asked_task.id,
                kind: None,
                title: "Question".to_string(),
                question: "Which?".to_string(),
                summary: String::new(),
                options: Vec::new(),
                questions: Vec::new(),
            },
        )
        .unwrap();

        let chat = f.worktree("chat").await;
        f.state
            .db
            .create_chat(CreateChatReq {
                title: None,
                agent_id: None,
                model: None,
                project_id: None,
                branch: None,
                worktree_path: Some(chat.to_string_lossy().to_string()),
            })
            .unwrap();
        let broken = f.worktree("broken").await;
        std::fs::write(broken.join(".git"), "gitdir: /nowhere\n").unwrap();
        let (locked, _) = f.finished("locked").await;
        run(&f.repo, &["worktree", "lock", &locked.to_string_lossy()]).await;
        let (rebasing, _) = f.finished("rebasing").await;
        commit(&rebasing, "picked.txt").await;
        assert!(run_git_with_timeout(
            &rebasing,
            &["rebase", "--force-rebase", "-x", "false", "HEAD~1"],
            GIT_TIMEOUT_SECS
        )
        .await
        .is_err());
        let (occupied, _) = f.finished("occupied").await;
        let mut sleeper = tokio::process::Command::new("sleep")
            .arg("600")
            .current_dir(&occupied)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let recent = f.worktree("recent").await;

        let report = sweep(&f.state, SystemTime::now()).await.unwrap();
        sleeper.kill().await.unwrap();

        assert_eq!(report.removed, Vec::<String>::new());
        assert_eq!(report.failed, Vec::<String>::new());
        for (worktree, reason) in [
            (&modified, "uncommitted changes"),
            (&untracked, "uncommitted changes"),
            (&unmerged, "unmerged commits"),
            (&hidden, "has files hidden from git status"),
            (&running, "thread not finished"),
            (&active, "thread is running"),
            (&asked, "question waiting for an answer"),
            (&chat, "used by a chat"),
            (&broken, "not a readable git worktree"),
            (&locked, "locked"),
            (&rebasing, "rebase in progress"),
            (&occupied, "a process is running in it"),
            (&recent, "changed in the last 7 days"),
        ] {
            assert_eq!(reason_for(&report.kept, worktree), reason, "{worktree:?}");
            assert!(worktree.is_dir(), "{worktree:?}");
        }
        assert!(report.log_line().contains("uncommitted changes: 2"));
    }

    #[tokio::test]
    async fn unowned_worktree_goes_only_after_seven_idle_days() {
        let f = Fixture::new().await;
        let old = f.worktree("old").await;
        let dirty = f.worktree("dirty").await;
        std::fs::write(dirty.join("new.txt"), "new").unwrap();

        let early = sweep(&f.state, SystemTime::now()).await.unwrap();
        assert_eq!(early.removed, Vec::<String>::new());

        let report = sweep(&f.state, later()).await.unwrap();

        assert_eq!(report.removed, [old.to_string_lossy().to_string()]);
        assert!(!old.exists());
        assert_eq!(reason_for(&report.kept, &dirty), "uncommitted changes");
        assert!(dirty.is_dir());
    }

    #[tokio::test]
    async fn a_closed_thread_squash_merged_elsewhere_goes_even_before_main_is_pulled() {
        let f = Fixture::new().await;
        let (worktree, _) = f.finished("squashed").await;
        commit(&worktree, "one.txt").await;
        commit(&worktree, "two.txt").await;
        let (partly, _) = f.finished("partly").await;
        commit(&partly, "one.txt").await;
        commit(&partly, "never-merged.txt").await;
        run(&f.repo, &["checkout", "-qb", "pr"]).await;
        std::fs::write(f.repo.join("one.txt"), "one.txt").unwrap();
        commit(&f.repo, "two.txt").await;
        run(&f.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]).await;
        run(&f.repo, &["checkout", "-q", "main"]).await;

        let report = sweep(&f.state, SystemTime::now()).await.unwrap();

        assert_eq!(report.removed, [worktree.to_string_lossy().to_string()]);
        assert_eq!(reason_for(&report.kept, &partly), "unmerged commits");
        assert!(partly.join("never-merged.txt").is_file());
    }

    #[tokio::test]
    async fn the_branch_stays_while_an_open_thread_builds_on_it_and_leftover_trash_goes() {
        let f = Fixture::new().await;
        let (worktree, task) = f.finished("lower").await;
        let branch = task.branch.clone().unwrap();
        let upper = f.worktree("upper").await;
        let open = f.task(&upper, OrchTaskStatus::Paused).await;
        store::update_task(
            &f.state.db,
            &open.id,
            UpdateOrchTaskParams {
                base_branch: Some(Some(branch.clone())),
                ..Default::default()
            },
        )
        .unwrap();
        let trashed = f
            .state
            .db
            .worktrees_dir
            .join(TRASH_WORKTREES_DIR)
            .join("interrupted/target");
        std::fs::create_dir_all(&trashed).unwrap();

        let report = sweep(&f.state, SystemTime::now()).await.unwrap();

        assert_eq!(report.removed, [worktree.to_string_lossy().to_string()]);
        assert_ne!(run(&f.repo, &["branch", "--list", &branch]).await, "");
        assert!(upper.is_dir());
        assert!(!trashed.exists());
    }

    #[tokio::test]
    async fn the_primary_checkout_is_never_removed() {
        let f = Fixture::new().await;
        let inside = f.state.db.worktrees_dir.join("repo/primary");
        std::fs::create_dir_all(&inside).unwrap();
        run(&inside, &["init", "-q", "-b", "main"]).await;
        for checkout in [&f.repo, &inside] {
            let task = f.task(&f.worktree("any").await, OrchTaskStatus::Completed).await;
            assert!(remove_after_merge(&f.state, &task, &f.repo, checkout)
                .await
                .is_err());
            assert!(git_diff::remove_git_worktree(
                &f.repo,
                &f.state.db.worktrees_dir,
                checkout,
                None
            )
            .await
            .is_err());
            assert!(checkout.join(".git").is_dir());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_that_cannot_be_removed_is_reported_and_stays_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new().await;
        let (worktree, task) = f.finished("stuck").await;
        let stuck = worktree.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o500)).unwrap();

        let report = sweep(&f.state, SystemTime::now()).await.unwrap();
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(report.removed, Vec::<String>::new());
        assert_eq!(report.failed.len(), 1);
        assert!(worktree.join("README.md").is_file());
        assert!(f.reload(&task).worktree_path.is_some());

        let report = sweep(&f.state, SystemTime::now()).await.unwrap();
        assert_eq!(report.removed.len(), 1);
        assert_eq!(f.reload(&task).worktree_path, None);
    }

    #[tokio::test]
    async fn prune_keeps_dirty_recent_and_unknown_folders() {
        let f = Fixture::new().await;
        let old = f.worktree("old").await;
        let dirty = f.worktree("dirty").await;
        std::fs::write(dirty.join("new.txt"), "new").unwrap();
        let unknown = f.state.db.worktrees_dir.join("repo/unknown");
        std::fs::create_dir_all(&unknown).unwrap();
        std::fs::write(unknown.join("notes"), "keep me").unwrap();

        let early = prune_orphan_worktrees(&f.state.db).await.unwrap();
        assert_eq!(early.removed, Vec::<String>::new());
        assert_eq!(reason_for(&early.kept, &old), "changed in the last 7 days");

        let report = prune_orphan_worktrees_at(&f.state.db, later())
            .await
            .unwrap();

        assert_eq!(report.removed, [old.to_string_lossy().to_string()]);
        assert_eq!(reason_for(&report.kept, &dirty), "uncommitted changes");
        assert_eq!(
            reason_for(&report.kept, &unknown),
            "not a readable git worktree"
        );
        assert_eq!(report.remaining_orphans, 2);
        assert!(dirty.join("new.txt").is_file());
        assert!(unknown.join("notes").is_file());
    }

    #[tokio::test]
    async fn orphan_worktree_audit_and_prune_preserves_task_and_chat_refs() {
        let tmp = std::env::temp_dir().join(format!("roger-wt-gc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        db.with_conn(store::init_orchestrator_tables).unwrap();

        let proj_wt_root = db.worktrees_dir.join("roger");
        let task_wt = proj_wt_root.join("active-task-wt");
        let chat_wt = proj_wt_root.join("active-chat-wt");
        let orphan_wt = proj_wt_root.join("orphan-task-wt");
        std::fs::create_dir_all(&task_wt).unwrap();
        std::fs::create_dir_all(&chat_wt).unwrap();
        std::fs::create_dir_all(&orphan_wt).unwrap();

        store::create_task(
            &db,
            CreateOrchTaskParams {
                title: "Active thread".to_string(),
                goal: "Keep worktree".to_string(),
                worktree_path: Some(task_wt.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        db.create_chat(CreateChatReq {
            title: Some("Active chat".to_string()),
            agent_id: Some("claude".to_string()),
            model: Some("opus-high".to_string()),
            project_id: None,
            branch: None,
            worktree_path: Some(chat_wt.to_string_lossy().to_string()),
        })
        .unwrap();

        let report = find_orphan_worktrees(&db).unwrap();
        assert_eq!(report.orphans.len(), 1);
        assert_eq!(report.orphans[0].name, "orphan-task-wt");

        let pruned = prune_orphan_worktrees(&db).await.unwrap();
        assert_eq!(pruned.removed.len(), 1);
        assert!(pruned.failed.is_empty());
        assert_eq!(pruned.remaining_orphans, 0);
        assert!(task_wt.is_dir());
        assert!(chat_wt.is_dir());
        assert!(!orphan_wt.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn procfs_live_process_detects_cwd_inside_worktree() {
        let tmp = std::env::temp_dir().join(format!("roger-procfs-{}", Uuid::new_v4()));
        let proc_root = tmp.join("proc");
        let worktree = tmp.join("wt");
        let subdir = worktree.join("nested");
        let other = tmp.join("other");
        std::fs::create_dir_all(proc_root.join("1234")).unwrap();
        std::fs::create_dir_all(proc_root.join("self")).unwrap();
        std::fs::create_dir_all(&subdir).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(&other, proc_root.join("1234/cwd")).unwrap();
        std::os::unix::fs::symlink(&subdir, proc_root.join("self/cwd")).unwrap();

        assert!(!has_live_process_procfs(&proc_root, &worktree));

        std::fs::create_dir_all(proc_root.join("5678")).unwrap();
        std::os::unix::fs::symlink(&subdir, proc_root.join("5678/cwd")).unwrap();
        assert!(has_live_process_procfs(&proc_root, &worktree));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn multi_repo_readonly_worktree_isolates_and_detects_edits() {
        let f = Fixture::new().await;
        let repo_b = f.tmp.join("repo-b");
        std::fs::create_dir_all(&repo_b).unwrap();
        run(&repo_b, &["init", "-b", "main"]).await;
        run(&repo_b, &["config", "user.email", "test@roger.local"]).await;
        run(&repo_b, &["config", "user.name", "Roger Test"]).await;
        std::fs::write(repo_b.join("companion.txt"), "original\n").unwrap();
        run(&repo_b, &["add", "."]).await;
        run(&repo_b, &["commit", "-m", "init companion"]).await;

        let added_b = f
            .state
            .db
            .add_workspace_repo(
                &f.project_id,
                crate::models::WorkspaceRepo {
                    project_id: f.project_id.clone(),
                    repo_id: "wrepo_companion".to_string(),
                    github_repo: Some("acme/companion-repo".to_string()),
                    remote_url: None,
                    default_branch: Some("main".to_string()),
                    is_main: false,
                    position: 1,
                    path: repo_b.to_string_lossy().to_string(),
                },
            )
            .unwrap();
        let project = f.state.db.get_project(&f.project_id).unwrap().unwrap();
        let repo_a_id = project
            .repos
            .iter()
            .find(|r| r.repo_id != added_b.repo_id)
            .unwrap()
            .repo_id
            .clone();

        let task = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                project_id: Some(f.project_id.clone()),
                repo_id: Some(repo_a_id),
                title: "Two-repo thread".to_string(),
                goal: "Inspect companion repo".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let companions = crate::orchestrator::runner::prepare_readonly_companion_worktrees(
            &f.state.db.worktrees_dir,
            &task,
            Some(&project),
        )
        .await;
        assert_eq!(companions.len(), 1);
        assert_eq!(companions[0].name, "acme/companion-repo");
        let ro_path = companions[0].path.clone();
        assert_eq!(
            ro_path,
            f.state
                .db
                .worktrees_dir
                .join("readonly")
                .join(&task.id)
                .join(&added_b.repo_id)
        );
        assert!(ro_path.join(".git").exists());
        assert_eq!(
            std::fs::read_to_string(ro_path.join("companion.txt")).unwrap(),
            "original\n"
        );

        let head_ref = git_diff::run_git_with_timeout(
            &ro_path,
            &["rev-parse", "--abbrev-ref", "HEAD"],
            10,
        )
        .await
        .unwrap();
        assert_eq!(head_ref.trim(), "HEAD");

        let reused = crate::orchestrator::runner::prepare_readonly_companion_worktrees(
            &f.state.db.worktrees_dir,
            &task,
            Some(&project),
        )
        .await;
        assert_eq!(reused.len(), 1);
        assert_eq!(reused[0].path, ro_path);

        let ctx_note = crate::worker::server::format_readonly_repos_context_note(&companions)
            .expect("companion note should be formatted");
        assert!(ctx_note.contains("acme/companion-repo"));
        assert!(ctx_note.contains(&ro_path.display().to_string()));
        assert!(ctx_note.contains("not kept"));

        std::fs::write(ro_path.join("companion.txt"), "modified in ro\n").unwrap();
        std::fs::write(ro_path.join("scratch.txt"), "untracked\n").unwrap();

        assert_eq!(
            std::fs::read_to_string(repo_b.join("companion.txt")).unwrap(),
            "original\n"
        );
        assert!(!repo_b.join("scratch.txt").exists());
        let orig_status = git_diff::run_git_with_timeout(&repo_b, &["status", "--porcelain"], 10)
            .await
            .unwrap();
        assert!(orig_status.trim().is_empty());

        let dirty = crate::worker::server::check_and_reset_readonly_worktrees(&companions).await;
        assert_eq!(dirty, vec!["acme/companion-repo".to_string()]);
        let dirty_note = crate::worker::server::format_dirty_readonly_note(&dirty)
            .expect("dirty note should be generated");
        assert!(dirty_note.contains("acme/companion-repo"));
        assert!(dirty_note.contains("not kept"));

        let ro_status_after =
            git_diff::run_git_with_timeout(&ro_path, &["status", "--porcelain"], 10)
                .await
                .unwrap();
        assert!(ro_status_after.trim().is_empty());
        assert!(!ro_path.join("scratch.txt").exists());

        assert!(find_orphan_worktrees(&f.state.db).unwrap().orphans.is_empty());

        store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        let pruned = prune_orphan_worktrees(&f.state.db).await.unwrap();
        assert!(pruned.failed.is_empty());
        assert!(!ro_path.exists());
    }
}
