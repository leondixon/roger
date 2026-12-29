//! Dev-mode auto-fix: clients report errors and the backend decides whether each one starts a
//! fix thread in its own worktree. Threads are marked only by `work_key = autofix/<signature>`.

mod prompt;
mod report;
mod revive;
#[cfg(test)]
mod tests;

pub use revive::{on_task_merged, sweep_pending_revivals};

use crate::coordination::orchestrator::waits::{self, WaitRule};
use crate::coordination::orchestrator::work_types::resolve_work_type_routing;
use crate::coordination::orchestrator::routes::discard_unstarted_task;
use crate::coordination::orchestrator::runner::{
    promote_task_worktree, spawn_task_turn_with_attachments,
};
use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams};
use crate::coordination::orchestrator::types::{compact_single_line, OrchTask, OrchTaskStatus};
use crate::coordination::orchestrator::OrchEvent;
use crate::workspace::attachments::write_attachment;
use crate::coordination::state::AppState;
use crate::models::Attachment;
use crate::runtime::engine_errors::OPEN_SETUP_SUFFIX;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{DateTime, TimeDelta, Utc};
use prompt::{build_prompt_with_broken, PromptContext, Screenshot};
use report::ErrorReport;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub const WORK_KEY_PREFIX: &str = "autofix/";

const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 8 * 1024 * 1024;
const MAX_RUNNING: usize = 2;
const MAX_STARTS_PER_HOUR: usize = 5;
const HOUR: Duration = Duration::from_secs(60 * 60);
const MUTE_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const COOLDOWN_MINUTES: i64 = 10;
const GIVE_UP_DAYS: i64 = 7;
const GIVE_UP_ATTEMPTS: usize = 2;
const MAX_TITLE_ERROR_CHARS: usize = 85;
const MAX_UNCOMMITTED_FILES: usize = 50;
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
const GOAL: &str = "Find and fix the cause of an error Roger detected while running in dev mode.";

#[derive(Default)]
struct Memory {
    occurrences: HashMap<String, u64>,
    /// Signatures whose thread the user deleted, which leaves no row to read the mute from.
    muted: HashMap<String, Instant>,
    failed_starts: Vec<Instant>,
}

#[derive(Clone, Default)]
pub struct AutoFix {
    /// The checkout the running app was built from; `None` outside dev mode.
    dev_root: Option<PathBuf>,
    /// Held across decide and create, because several windows report the same error at once.
    memory: Arc<Mutex<Memory>>,
}

impl AutoFix {
    pub fn dev(root: PathBuf) -> Self {
        Self {
            dev_root: Some(root),
            memory: Arc::default(),
        }
    }

    pub fn from_env() -> Self {
        if std::env::var("ROGER_DEV").as_deref() != Ok("1") {
            return Self::default();
        }
        let root = std::env::var_os("ROGER_DEV_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .expect("ROGER_DEV needs ROGER_DEV_ROOT or a readable working directory")
            });
        Self::dev(root)
    }

    /// Deleting a fix thread means the user does not want this error fixed right now.
    pub async fn mute_deleted(&self, work_key: &str) {
        if let Some(signature) = work_key.strip_prefix(WORK_KEY_PREFIX) {
            let mut memory = self.memory.lock().await;
            memory.muted.insert(signature.to_string(), Instant::now());
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Started,
    Repeat,
    Cooldown,
    Muted,
    GaveUp,
    Limited,
    Disabled,
    Ignored,
    NoProject,
}

#[derive(Debug, Serialize)]
struct ReportResponse {
    outcome: Outcome,
    signature: String,
    occurrences: u64,
    task_id: Option<String>,
}

type Failure = (StatusCode, String);

fn internal(error: String) -> Failure {
    (StatusCode::INTERNAL_SERVER_ERROR, error)
}

pub fn router(auto_fix: &AutoFix) -> Router<AppState> {
    let router = Router::new();
    if auto_fix.dev_root.is_none() {
        return router;
    }
    router.route(
        "/api/dev/error-reports",
        post(api_report_error).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
    )
}

fn failure_response((status, error): Failure) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

async fn api_report_error(State(state): State<AppState>, body: Bytes) -> Response {
    let report = match ErrorReport::parse(&body) {
        Ok(report) => report,
        Err(e) => return failure_response((StatusCode::BAD_REQUEST, e)),
    };
    // Its own task: a window reloading mid-request must not leave a thread created but not started.
    match tokio::spawn(handle_report(state, report)).await {
        Ok(Ok(response)) => Json(response).into_response(),
        Ok(Err(failure)) => failure_response(failure),
        Err(e) => failure_response(internal(format!("Handling the error report failed: {e}"))),
    }
}

async fn handle_report(state: AppState, report: ErrorReport) -> Result<ReportResponse, Failure> {
    let signature = report.signature();
    let work_key = format!("{WORK_KEY_PREFIX}{signature}");
    let mut memory = state.auto_fix.memory.lock().await;
    let count = memory.occurrences.entry(signature.clone()).or_default();
    *count += 1;
    let occurrences = *count;
    let answer = |outcome, task_id: Option<String>| {
        Ok(ReportResponse {
            outcome,
            signature: signature.clone(),
            occurrences,
            task_id,
        })
    };

    if !state
        .db
        .get_settings()
        .map_err(internal)?
        .dev_auto_fix_errors
    {
        return answer(Outcome::Disabled, None);
    }
    if came_from_fix_thread(&state, &report).map_err(internal)?
        || report.message.trim().ends_with(OPEN_SETUP_SUFFIX)
    {
        return answer(Outcome::Ignored, None);
    }

    let broken_task = resolve_broken_task(&state, &report).map_err(internal)?;

    let fix_tasks =
        store::list_tasks_by_work_key_prefix(&state.db, WORK_KEY_PREFIX).map_err(internal)?;
    let attempts: Vec<&OrchTask> = fix_tasks
        .iter()
        .filter(|t| t.work_key.as_deref() == Some(work_key.as_str()))
        .collect();
    if let Some(active) = attempts.iter().find(|t| is_active(t)) {
        if let Some(broken) = broken_task
            .as_ref()
            .filter(|t| t.status == OrchTaskStatus::Failed)
        {
            match store::append_source_task_id(&state.db, &active.id, &broken.id) {
                Ok(Some(updated_fix)) => {
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::TaskUpdated { task: updated_fix },
                    );
                }
                Ok(None) => {}
                Err(e) => eprintln!(
                    "[auto-fix] failed to link broken thread {} onto {}: {e}",
                    broken.id, active.id
                ),
            }
            if let Err(e) = waits::add_waits(
                &state.db,
                &broken.id,
                std::slice::from_ref(&active.id),
                WaitRule::AutofixMerged,
            ) {
                eprintln!(
                    "[auto-fix] failed to register autofix wait for {} -> {}: {e}",
                    broken.id, active.id
                );
            } else if let Ok(Some(refreshed)) = store::get_task(&state.db, &broken.id) {
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::TaskUpdated { task: refreshed },
                );
            }
        }
        return answer(Outcome::Repeat, Some(active.id.clone()));
    }

    let latest = attempts.first();
    let cancelled = latest.filter(|t| {
        t.status == OrchTaskStatus::Cancelled
            && is_within(&t.updated_at, TimeDelta::seconds(MUTE_FOR.as_secs() as i64))
    });
    let deleted = memory
        .muted
        .get(&signature)
        .is_some_and(|at| at.elapsed() < MUTE_FOR);
    if cancelled.is_some() || deleted {
        return answer(Outcome::Muted, cancelled.map(|t| t.id.clone()));
    }
    if let Some((task, closed)) = latest.and_then(|t| Some((t, closed_at(t)?))) {
        if report.backend_stale == Some(true)
            || is_within(closed, TimeDelta::minutes(COOLDOWN_MINUTES))
        {
            return answer(Outcome::Cooldown, Some(task.id.clone()));
        }
    }
    let recent_fixes = attempts
        .iter()
        .filter(|t| closed_at(t).is_some_and(|at| is_within(at, TimeDelta::days(GIVE_UP_DAYS))))
        .count();
    if recent_fixes >= GIVE_UP_ATTEMPTS {
        return answer(Outcome::GaveUp, latest.map(|t| t.id.clone()));
    }

    memory.failed_starts.retain(|at| at.elapsed() < HOUR);
    let running = fix_tasks.iter().filter(|t| is_running(t)).count();
    let started_last_hour = fix_tasks
        .iter()
        .filter(|t| is_within(&t.created_at, TimeDelta::hours(1)))
        .count()
        + memory.failed_starts.len();
    if running >= MAX_RUNNING || started_last_hour >= MAX_STARTS_PER_HOUR {
        eprintln!(
            "[auto-fix] limit reached ({running} running, {started_last_hour} started in the last hour); not starting a thread for {signature}"
        );
        return answer(Outcome::Limited, None);
    }

    let dev_root = state
        .auto_fix
        .dev_root
        .as_deref()
        .ok_or_else(|| internal("Auto-fix is only available in dev mode".to_string()))?;
    let Some(project_id) = dev_project_id(&state, dev_root).map_err(internal)? else {
        return answer(Outcome::NoProject, None);
    };

    let previous = attempts.iter().find(|t| closed_at(t).is_some()).copied();
    let fix = FixRequest {
        report: &report,
        work_key,
        project_id,
        dev_root,
        occurrences,
        previous,
        broken_task: broken_task.as_ref(),
    };
    match start_fix_thread(&state, fix).await {
        Ok(task_id) => answer(Outcome::Started, Some(task_id)),
        Err(failure) => {
            memory.failed_starts.push(Instant::now());
            eprintln!(
                "[auto-fix] could not start a thread for {signature}: {}",
                failure.1
            );
            Err(failure)
        }
    }
}

fn resolve_broken_task(state: &AppState, report: &ErrorReport) -> Result<Option<OrchTask>, String> {
    let Some(task_id) = report
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(None);
    };
    if task
        .work_key
        .as_deref()
        .is_some_and(|key| key.starts_with(WORK_KEY_PREFIX))
    {
        return Ok(None);
    }
    Ok(Some(task))
}

fn came_from_fix_thread(state: &AppState, report: &ErrorReport) -> Result<bool, String> {
    let artifact_task = match report.artifact_id.as_deref() {
        Some(id) => store::get_artifact(&state.db, id)?.map(|a| a.task_id),
        None => None,
    };
    for task_id in [report.task_id.as_deref(), artifact_task.as_deref()]
        .into_iter()
        .flatten()
    {
        let is_fix = store::get_task(&state.db, task_id)?
            .and_then(|t| t.work_key)
            .is_some_and(|key| key.starts_with(WORK_KEY_PREFIX));
        if is_fix {
            return Ok(true);
        }
    }
    Ok(false)
}

fn closed_at(task: &OrchTask) -> Option<&str> {
    task.merged_at
        .as_deref()
        .or(task.acknowledged_at.as_deref())
}

/// Mirrors the store's active-assignment rule, which is what reserves a work key.
fn is_active(task: &OrchTask) -> bool {
    task.status != OrchTaskStatus::Cancelled && closed_at(task).is_none()
}

fn is_running(task: &OrchTask) -> bool {
    is_active(task)
        && matches!(
            task.status,
            OrchTaskStatus::Queued
                | OrchTaskStatus::Running
                | OrchTaskStatus::NeedsApproval
                | OrchTaskStatus::Testing
                | OrchTaskStatus::Shipping
        )
}

fn is_within(timestamp: &str, window: TimeDelta) -> bool {
    DateTime::parse_from_rfc3339(timestamp)
        .is_ok_and(|at| Utc::now().signed_duration_since(at) < window)
}

fn dev_project_id(state: &AppState, dev_root: &Path) -> Result<Option<String>, String> {
    let root = dev_root
        .canonicalize()
        .map_err(|e| format!("Dev checkout {} is unreadable: {e}", dev_root.display()))?;
    Ok(state
        .db
        .list_projects()?
        .into_iter()
        .find(|p| {
            let path = p.path.trim();
            !path.is_empty() && Path::new(path).canonicalize().is_ok_and(|p| p == root)
        })
        .map(|p| p.id))
}

struct FixRequest<'a> {
    report: &'a ErrorReport,
    work_key: String,
    project_id: String,
    dev_root: &'a Path,
    occurrences: u64,
    previous: Option<&'a OrchTask>,
    broken_task: Option<&'a OrchTask>,
}

async fn start_fix_thread(state: &AppState, fix: FixRequest<'_>) -> Result<String, Failure> {
    let resolved = resolve_work_type_routing(
        &state.db,
        Some("stateful_bug"),
        false,
        None,
        None,
        None,
        None,
        "stateful_bug",
    )
    .map_err(internal)?;
    let title = format!(
        "Fix: {}",
        compact_single_line(&fix.report.message.replace('`', "'"), MAX_TITLE_ERROR_CHARS)
    );
    let created = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title,
            goal: GOAL.to_string(),
            project_id: Some(fix.project_id),
            agent_id: resolved.agent_id,
            model: resolved.model,
            work_type: Some(resolved.work_type),
            routing_slot: Some(resolved.slot),
            base_routing_slot: Some(resolved.base_slot),
            slot_escalation_reason: resolved.escalation_reason,
            work_key: Some(fix.work_key),
            source_task_ids: fix
                .broken_task
                .map(|t| vec![t.id.clone()])
                .unwrap_or_default(),
            ..Default::default()
        },
    )
    .map_err(internal)?;

    // Promoted directly rather than through `ensure_task_worktree`: a fix thread nobody asked for
    // must never edit the primary checkout, even where the project opts out of worktrees.
    let created = match promote_task_worktree(state, &created.id, None, None).await {
        Ok(promoted) => promoted.task,
        Err(e) => {
            if let Err(del) = store::delete_task(&state.db, &created.id) {
                eprintln!("Failed to delete unstarted task {}: {del}", created.id);
            }
            return Err((StatusCode::CONFLICT, e));
        }
    };
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: created.clone(),
        },
    );

    let (screenshot, attachments) = match fix.report.screenshot_png_base64.as_deref() {
        None => (Screenshot::NotTaken, Vec::new()),
        Some(encoded) => match save_screenshot(state, encoded).await {
            Ok(attachment) => (Screenshot::Attached, vec![attachment]),
            Err(e) => {
                eprintln!("[auto-fix] dropping screenshot for {}: {e}", created.id);
                (Screenshot::Unavailable, Vec::new())
            }
        },
    };
    let commit = git_output(fix.dev_root, &["rev-parse", "HEAD"])
        .await
        .map(|out| out.trim().to_string())
        .unwrap_or_else(|e| format!("unknown ({e})"));
    let uncommitted = uncommitted_files(fix.dev_root)
        .await
        .unwrap_or_else(|e| vec![format!("unknown ({e})")]);
    let prompt = build_prompt_with_broken(
        &PromptContext {
            report: fix.report,
            occurrences: fix.occurrences,
            commit: &commit,
            uncommitted: &uncommitted,
            previous: fix.previous,
            screenshot,
        },
        fix.broken_task,
    );

    if let Err(e) =
        spawn_task_turn_with_attachments(state.clone(), created.id.clone(), prompt, attachments)
            .await
    {
        discard_unstarted_task(state, &created.id).await;
        return Err((StatusCode::CONFLICT, e));
    }
    if let Some(broken) = fix
        .broken_task
        .filter(|t| t.status == OrchTaskStatus::Failed)
    {
        if let Err(e) = waits::add_waits(
            &state.db,
            &broken.id,
            std::slice::from_ref(&created.id),
            WaitRule::AutofixMerged,
        ) {
            eprintln!(
                "[auto-fix] failed to register autofix wait for {} -> {}: {e}",
                broken.id, created.id
            );
        } else if let Ok(Some(refreshed)) = store::get_task(&state.db, &broken.id) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: refreshed });
        }
    }
    Ok(created.id)
}

async fn save_screenshot(state: &AppState, encoded: &str) -> Result<Attachment, String> {
    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
    if encoded.len() > MAX_SCREENSHOT_BYTES.div_ceil(3) * 4 {
        return Err("screenshot is too large".to_string());
    }
    let bytes = STANDARD
        .decode(encoded.trim())
        .map_err(|e| format!("invalid base64: {e}"))?;
    if !bytes.starts_with(PNG_MAGIC) {
        return Err("screenshot is not a PNG".to_string());
    }
    if bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err("screenshot is too large".to_string());
    }
    write_attachment(
        &state.db.attachments_dir,
        "error-screenshot.png".to_string(),
        "image/png".to_string(),
        &bytes,
    )
    .await
    .map_err(|e| format!("write failed: {e}"))
}

pub(super) async fn git_output(dir: &Path, args: &[&str]) -> Result<String, String> {
    let run = tokio::process::Command::new("git")
        // Reading status must not take the index lock from the user's own git commands.
        .arg("--no-optional-locks")
        .args(args)
        .current_dir(dir)
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(GIT_TIMEOUT, run)
        .await
        .map_err(|_| "git timed out".to_string())?
        .map_err(|e| format!("git did not run: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Names only: diffs of work in progress stay out of the prompt.
async fn uncommitted_files(dir: &Path) -> Result<Vec<String>, String> {
    let status = git_output(dir, &["status", "--porcelain", "--no-renames", "-z"]).await?;
    Ok(status
        .split('\0')
        .filter_map(|entry| entry.get(3..))
        .take(MAX_UNCOMMITTED_FILES)
        .map(report::redact)
        .collect())
}
