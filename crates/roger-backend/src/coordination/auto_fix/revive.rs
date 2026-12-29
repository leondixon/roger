use super::git_output;
use crate::coordination::state::AppState;
use crate::coordination::orchestrator::bus::has_remaining_pending_gates;
use crate::coordination::orchestrator::home;
use crate::coordination::orchestrator::merging::{
    resolve_task_merge_base, resolve_task_primary_repo_dir,
};
use crate::coordination::orchestrator::runner::continue_task_turn;
use crate::coordination::orchestrator::settle::has_unmerged_changes;
use crate::coordination::orchestrator::store::{self, QueuedStart, UpdateOrchTaskParams};
use crate::coordination::orchestrator::turbo;
use crate::coordination::orchestrator::types::{
    compact_single_line, OrchEvent, OrchTask, OrchTaskStatus,
};
use crate::coordination::orchestrator::waits::{self, AutofixClaim, Wait, WaitRule};
use crate::worker::protocol::WorkerMismatchKind;
use crate::workspace::git_diff;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

const MAX_AUTOFIX_REVIVES_PER_THREAD: i64 = 2;
const MAX_REVIVAL_SUMMARY_CHARS: usize = 600;
const WORKER_UPDATE_POLL: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(5)
};

fn is_backend_reloaded_path(path: &str) -> bool {
    let p = path.trim();
    matches!(p, "Cargo.toml" | "Cargo.lock")
        || [
            "crates/roger-backend/",
            "crates/roger-db/",
            "crates/roger-workspace/",
            "crates/roger-runtime/",
            "crates/roger-sync/",
            "crates/roger-integrations/",
            "crates/roger-creator/",
            "crates/roger-backend-models/",
            "crates/roger-protocol/",
        ]
        .iter()
        .any(|prefix| p.starts_with(prefix))
}

fn publish_task(state: &AppState, task_id: &str) {
    match store::get_task(&state.db, task_id) {
        Ok(Some(task)) => {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task });
        }
        Ok(None) => {}
        Err(e) => eprintln!("[auto-fix] failed to reload {task_id}: {e}"),
    }
}

fn skip_and_publish(state: &AppState, broken_id: &str, autofix_id: &str) {
    if let Err(e) = waits::set_autofix_outcome(&state.db, broken_id, autofix_id, "skipped") {
        eprintln!(
            "[auto-fix] failed to mark autofix wait skipped for {broken_id} -> {autofix_id}: {e}"
        );
    }
    publish_task(state, broken_id);
}

async fn merge_needs_backend_reload(state: &AppState, autofix: &OrchTask) -> bool {
    let Some(dev_root) = state.auto_fix.dev_root.as_deref() else {
        return false;
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, autofix) else {
        return false;
    };
    let in_dev_root = std::fs::canonicalize(&repo_dir)
        .ok()
        .zip(std::fs::canonicalize(dev_root).ok())
        .is_some_and(|(a, b)| a == b);
    if !in_dev_root {
        return false;
    }
    match git_output(
        dev_root,
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "-m",
            "--first-parent",
            "HEAD",
        ],
    )
    .await
    {
        Ok(out) => out.lines().any(is_backend_reloaded_path),
        Err(e) => {
            eprintln!(
                "[auto-fix] failed to inspect merged files for {}, waiting for reload: {e}",
                autofix.id
            );
            true
        }
    }
}

pub async fn on_task_merged(state: &AppState, autofix: &OrchTask, merged_base_branch: &str) {
    let waiting = match waits::waits_on(&state.db, &autofix.id, WaitRule::AutofixMerged) {
        Ok(w) if !w.is_empty() => w,
        Ok(_) => return,
        Err(e) => {
            eprintln!(
                "[auto-fix] failed to list autofix waits for {}: {e}",
                autofix.id
            );
            return;
        }
    };

    if merge_needs_backend_reload(state, autofix).await {
        match waits::mark_autofix_pending_reload(&state.db, &autofix.id) {
            Ok(affected) => {
                for broken_id in affected {
                    publish_task(state, &broken_id);
                }
            }
            Err(e) => {
                eprintln!(
                    "[auto-fix] failed to mark autofix waits pending reload for {}: {e}",
                    autofix.id
                );
            }
        }
        return;
    }

    let base = merged_base_branch.trim();
    let base_opt = (!base.is_empty()).then(|| base.to_string());
    for wait in waiting {
        tokio::spawn(revive_broken_thread(
            state.clone(),
            wait.task_id,
            autofix.id.clone(),
            base_opt.clone(),
        ));
    }
}

pub async fn sweep_pending_revivals(state: &AppState) {
    let pending = match waits::pending_reload_autofix_waits(&state.db) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[auto-fix] failed to query pending autofix revivals: {e}");
            return;
        }
    };
    for wait in pending {
        let state = state.clone();
        tokio::spawn(async move {
            match wait_for_worker_update(&state, &wait).await {
                Ok(true) => {
                    revive_broken_thread(state, wait.task_id, wait.waits_for_id, None).await;
                }
                Ok(false) => {}
                Err(e) => eprintln!(
                    "[auto-fix] failed to check the worker for {}: {e}",
                    wait.task_id
                ),
            }
        });
    }
}

fn outdated_worker_name(state: &AppState, task_id: &str) -> Result<Option<String>, String> {
    let Some(node_id) = store::get_task(&state.db, task_id)?.and_then(|t| t.node_id) else {
        return Ok(None);
    };
    Ok(state
        .db
        .get_worker_node(node_id.trim())?
        .filter(|node| {
            state
                .workers
                .classify_capabilities_mismatch(&node.capabilities)
                .is_some_and(WorkerMismatchKind::allows_auto_update)
        })
        .map(|node| node.name))
}

// why: reloading this backend does not update its workers. A thread revived on a worker that still
// runs the old build fails with the error that was just fixed.
async fn wait_for_worker_update(state: &AppState, wait: &Wait) -> Result<bool, String> {
    let mut announced = false;
    while let Some(worker) = outdated_worker_name(state, &wait.task_id)? {
        if !announced {
            eprintln!(
                "[auto-fix] {} resumes once {worker} runs this build",
                wait.task_id
            );
            announced = true;
        }
        tokio::time::sleep(WORKER_UPDATE_POLL).await;
        let still_pending = waits::pending_reload_autofix_waits(&state.db)?
            .iter()
            .any(|w| w.task_id == wait.task_id && w.waits_for_id == wait.waits_for_id);
        if !still_pending {
            return Ok(false);
        }
    }
    Ok(true)
}

fn revive_broken_thread(
    state: AppState,
    broken_id: String,
    autofix_id: String,
    merged_base_branch: Option<String>,
) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        revive_broken_thread_inner(state, broken_id, autofix_id, merged_base_branch).await;
    })
}

async fn revive_broken_thread_inner(
    state: AppState,
    broken_id: String,
    autofix_id: String,
    merged_base_branch: Option<String>,
) {
    if home::must_run_here(&state.db, &broken_id).is_err() {
        return;
    }

    let broken = match store::get_task(&state.db, &broken_id) {
        Ok(Some(task)) => task,
        Ok(None) => {
            let _ = waits::set_autofix_outcome(&state.db, &broken_id, &autofix_id, "skipped");
            return;
        }
        Err(e) => {
            eprintln!("[auto-fix] failed to load broken thread {broken_id}: {e}");
            return;
        }
    };

    let pending_decisions = match store::count_pending_decisions_for_task(&state.db, &broken_id) {
        Ok(count) => count,
        Err(e) => {
            eprintln!("[auto-fix] failed to count decisions for {broken_id}: {e}");
            return;
        }
    };

    if broken.status != OrchTaskStatus::Failed
        || state.orchestrator.is_task_busy(&broken_id).await
        || state.orchestrator.is_merge_active(&broken_id).await
        || broken.is_blocked()
        || pending_decisions > 0
        || has_remaining_pending_gates(&state, &broken_id).await
    {
        skip_and_publish(&state, &broken_id, &autofix_id);
        return;
    }

    match waits::claim_autofix_revival(
        &state.db,
        &broken_id,
        &autofix_id,
        MAX_AUTOFIX_REVIVES_PER_THREAD,
    ) {
        Ok(AutofixClaim::Claimed) => {}
        Ok(AutofixClaim::OverCap | AutofixClaim::AlreadyHandled) => {
            publish_task(&state, &broken_id);
            return;
        }
        Err(e) => {
            eprintln!(
                "[auto-fix] failed to claim revival for {broken_id} <- {autofix_id}: {e}"
            );
            return;
        }
    }

    let autofix = store::get_task(&state.db, &autofix_id).ok().flatten();
    let base_branch = merged_base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            autofix
                .as_ref()
                .and_then(|a| a.base_branch.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "main".to_string());

    let mut needs_rebase_note = false;
    let mut rebase_base = base_branch.clone();
    let autofix_project_id = autofix.as_ref().and_then(|a| a.project_id.as_deref());
    if autofix_project_id.is_some() && broken.project_id.as_deref() == autofix_project_id {
        if let (Some(wt), Some(repo_dir)) = (
            broken
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && Path::new(s).is_dir()),
            resolve_task_primary_repo_dir(&state, &broken),
        ) {
            let broken_base = resolve_task_merge_base(&state, &broken, &repo_dir).await;
            rebase_base = broken_base.clone();
            if !has_unmerged_changes(&state, &broken).await {
                if let Err(e) =
                    git_diff::fast_forward_worktree(Path::new(wt), &broken_base).await
                {
                    eprintln!(
                        "[auto-fix] could not fast-forward worktree for {}: {e}",
                        broken.id
                    );
                }
            }
            if matches!(
                git_diff::contains_commit(Path::new(wt), &broken_base).await,
                Ok(false)
            ) {
                needs_rebase_note = true;
            }
        }
    }

    let fix_title = autofix
        .as_ref()
        .map(|a| a.title.as_str())
        .unwrap_or("Auto-fix");
    let mut parts = vec![format!(
        "Auto-fix thread “[{}](status:{})” merged into `{}` to resolve the error that stopped this thread.",
        fix_title, autofix_id, base_branch
    )];
    if let Some(summary) = autofix
        .as_ref()
        .map(|a| compact_single_line(&a.latest_summary, MAX_REVIVAL_SUMMARY_CHARS))
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("Fix summary: {summary}"));
    }
    if needs_rebase_note {
        parts.push(format!(
            "Before continuing, commit any pending changes and run `git rebase {rebase_base}` if your work depends on the landed fix."
        ));
    }
    parts.push(
        "Check your workspace and recent steps, then continue from where this thread left off."
            .to_string(),
    );
    let prompt = parts.join("\n\n");

    let _starts = state.orchestrator.lock_starts().await;
    let settings = state.db.get_settings().unwrap_or_default();
    if let Err(reason) = state
        .compute
        .evaluate_admission(&settings, turbo::running_here(&state), false)
    {
        if let Err(e) = store::hold_prompt(&state.db, &broken_id, &prompt) {
            eprintln!("[auto-fix] failed to hold revival prompt for {broken_id}: {e}");
        }
        if let Err(e) = store::set_queued_start(
            &state.db,
            &broken_id,
            &QueuedStart {
                attachments: Vec::new(),
                restart_resume: false,
            },
        ) {
            eprintln!("[auto-fix] failed to queue revival start for {broken_id}: {e}");
        }
        if let Err(e) = store::set_queue_reason(&state.db, &broken_id, Some(&reason)) {
            eprintln!("[auto-fix] failed to set queue reason for {broken_id}: {e}");
        }
        match store::update_task(
            &state.db,
            &broken_id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Queued),
                error: Some(None),
                current_activity: Some(None),
                ..Default::default()
            },
        ) {
            Ok(Some(task)) => {
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task });
            }
            Ok(None) => {}
            Err(e) => eprintln!("[auto-fix] failed to queue {broken_id}: {e}"),
        }
        return;
    }

    let _ = store::set_queue_reason(&state.db, &broken_id, None);
    state.compute.record_spawn();
    if let Err(e) =
        continue_task_turn(state.clone(), broken_id.clone(), prompt, Vec::new()).await
    {
        eprintln!("[auto-fix] failed to revive broken thread {broken_id}: {e}");
        publish_task(&state, &broken_id);
    }
}
