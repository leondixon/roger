use super::store;
use super::types::{compact_single_line, AutonomyMode, OrchTask, OrchTaskStatus};
use crate::db::Database;
use crate::state::AppState;
use std::path::Path;

pub(super) const MAX_OPEN_SLICES: usize = 12;

const CONTRACT: &str = "### Turbo
This thread runs in Turbo: you lead, and Roger runs the work in parallel on every machine it has. These rules replace any other way of splitting work.
1. **Split:** Find the slices that do not share files and can finish without each other. Shared files (such as types, routes and lockfiles) are yours: settle them first and commit them.
2. **Start:** Commit your changes, then call `task_run_writers` with one item (`title`, `prompt`) for every slice that can start now. Each runs in its own thread on a branch from yours, possibly on another machine, and sees only its prompt and the repository, so give it the files it owns, the exact requirements and the checks to run. At most 12 can be open at once, and Roger queues the ones with no free slot. Then END YOUR TURN.
3. **Next:** Each time slices finish, Roger merges their branches into yours and resumes you. Look at what came in, merge anything it could not, restart what failed, start the slices that were waiting on those with `task_run_writers`, then end your turn.
4. **Finish:** Once none are open, read the full diff, run the project's checks and call `task_complete`. Its `summary` says which checks passed and names every slice that failed or was left out.
Never write an open slice's code yourself, and do not use your own sub-agents to write code.";

pub fn contract() -> &'static str {
    CONTRACT
}

pub(super) fn leads(db: &Database, task: &OrchTask) -> bool {
    task.parent_task_id
        .as_deref()
        .and_then(|id| store::get_task(db, id).ok().flatten())
        .is_some_and(|parent| parent.is_turbo_lead())
}

const LEAD_NEEDS_PROJECT_WORK: &str = "A Turbo thread leads from the machine that starts it, and this one is set to machine actions only (no project work). Allow project work in Settings, Workers, Hub, or start the thread without Turbo.";

/// why: a lead that is not sent to a worker would otherwise wait in line for good.
pub fn lead_refusal(
    state: &AppState,
    project_id: Option<&str>,
    leads_on_worker: bool,
) -> Option<&'static str> {
    let has_project = project_id.is_some_and(|id| !id.trim().is_empty());
    (has_project
        && !leads_on_worker
        && state.db.get_settings().is_ok_and(|s| s.local_no_project_work))
    .then_some(LEAD_NEEDS_PROJECT_WORK)
}

pub fn switch_refusal(state: &AppState, task: &OrchTask) -> Option<String> {
    if let Some(node_id) = task.node_id.as_deref() {
        let node = state.db.get_worker_node(node_id).ok().flatten()?;
        return (!node.capabilities.supports_turbo_leads)
            .then(|| super::nodes::turbo_needs_update(&node.name));
    }
    lead_refusal(
        state,
        task.project_id.as_deref(),
        super::nodes::hub_keeps_off(state, task),
    )
    .map(str::to_string)
}

const UNATTENDED: &str = "No one is watching this Turbo work, so nothing asks for permission and nothing goes out in the user's name. Read Slack and Linear when you need context, but never post, comment, create or update anything there, by any tool, script or MCP server. If something should be said there, put it in your summary for the user.";

pub(super) fn unattended_rules() -> &'static str {
    UNATTENDED
}

/// why: nobody is there to answer a Turbo thread, so a permission request would only time out.
pub(super) fn is_unattended(db: &Database, task: &OrchTask) -> bool {
    task.is_turbo_lead() || leads(db, task)
}

pub fn refuses_outside_actions(db: &Database, chat_id: &str) -> Result<bool, String> {
    Ok(store::get_task(db, chat_id)?.is_some_and(|task| is_unattended(db, &task)))
}

/// why: The thread cap is about this machine's load, so turns running on workers do not count.
pub fn running_here(state: &AppState) -> usize {
    let elsewhere: usize = store::running_by_node(&state.db)
        .unwrap_or_default()
        .values()
        .sum();
    state.orchestrator.active_task_count().saturating_sub(elsewhere)
}

/// why: closing a slice resets its status, so what went wrong is kept on it for the final summary.
pub(super) fn record_problem(state: &AppState, slice: &OrchTask, note: &str) -> Result<(), String> {
    let outcome = match slice.status {
        OrchTaskStatus::Failed => "failed",
        OrchTaskStatus::Paused => "stopped",
        OrchTaskStatus::Cancelled => "cancelled",
        _ if note.starts_with("NOT merged") => "not merged",
        _ => return Ok(()),
    };
    let detail = match slice.error.as_deref() {
        Some(error) => format!("{outcome}: {}", compact_single_line(error, 300)),
        None if outcome == "not merged" => compact_single_line(note, 300),
        None => outcome.to_string(),
    };
    store::update_task(
        &state.db,
        &slice.id,
        store::UpdateOrchTaskParams {
            error: Some(Some(detail)),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// why: a Turbo thread must not finish with work missing without saying so.
pub async fn missing_slices_note(
    state: &AppState,
    lead: &OrchTask,
) -> Result<Option<String>, String> {
    let slices = store::list_subthreads(&state.db, &lead.id)?;
    let has_unmerged = slices
        .iter()
        .any(|s| s.error.as_deref().is_some_and(|e| e.starts_with("NOT merged")));
    if has_unmerged {
        // why: a lead on a worker may have merged them there since.
        super::subthreads::sync_remote_parent_branch_to_hub(state, lead).await?;
    }
    let lead_dir = lead.worktree_path.as_deref().map(Path::new);
    let mut lines = Vec::new();
    for slice in &slices {
        let Some(error) = slice.error.as_deref() else {
            continue;
        };
        let redone = slices.iter().any(|other| {
            other.id != slice.id && other.title == slice.title && other.error.is_none()
        });
        let merged_since = match (lead_dir, slice.branch.as_deref()) {
            (Some(dir), Some(branch)) if error.starts_with("NOT merged") => {
                contains_branch(dir, branch).await
            }
            _ => false,
        };
        if !redone && !merged_since {
            lines.push(format!("- {}: {error}", slice.title));
        }
    }
    Ok((!lines.is_empty()).then(|| {
        format!(
            "Slices that did not finish or were not merged:\n{}",
            lines.join("\n")
        )
    }))
}

async fn contains_branch(dir: &Path, branch: &str) -> bool {
    tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["merge-base", "--is-ancestor", branch, "HEAD"])
        .output()
        .await
        .is_ok_and(|out| out.status.success())
}

impl OrchTask {
    pub fn is_turbo_lead(&self) -> bool {
        self.autonomy_mode == AutonomyMode::Turbo && self.parent_task_id.is_none()
    }
}
