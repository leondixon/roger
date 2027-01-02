use super::build_teams;
use super::bus::{FinishTaskOutcome, SUPERSEDE_RELEASE_TIMEOUT};
use super::checkout_queue::{
    self, resolve_task_repo_default_branch, resolve_task_repo_name, resolve_task_repo_path,
};
use super::domain_context::{self, DomainContextDetail};
use super::fallback::{self, Retarget};
use super::model_changes;
use super::nodes::ReattachedRun;
use super::outcome_text::{compact_outcome_fallback, OUTCOME_FALLBACK_MAX_CHARS};
use super::store::{self, HeldTurn, QueuedStart, UpdateOrchTaskParams};
use super::steps::merge_steps;
use super::subthreads;
use super::vault_cards;
use super::types::{
    compact_single_line, ConflictResolution, LoopPhase, LoopStopReason, ModelChangeCause,
    OrchEvent, OrchLoopState, OrchTask, OrchTaskStatus,
};
use crate::db::Database;
use crate::state::AppState;
use crate::models::{
    excluded_node_refusal, is_node_excluded, AppSettings, Attachment, Project,
    ToolCallRecord,
};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use crate::workspace::git_diff;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const PROGRESS_THROTTLE: Duration = Duration::from_millis(250);
const DELTA_PREVIEW_CHARS: usize = 240;

#[derive(Debug, Clone, Serialize)]
pub struct PromoteWorktreeResult {
    pub task: OrchTask,
    pub promoted: bool,
}

pub async fn promote_task_worktree(
    state: &AppState,
    task_id: &str,
    branch: Option<&str>,
    worktree_hint: Option<&str>,
) -> Result<PromoteWorktreeResult, String> {
    let is_cancelled = store::get_task(&state.db, task_id)?.is_some_and(|task| {
        task.status == OrchTaskStatus::Cancelled
            && !task
                .worktree_path
                .as_deref()
                .is_some_and(|path| Path::new(path.trim()).is_dir())
    });
    if is_cancelled {
        return Err("Cannot promote a cancelled task to a worktree".to_string());
    }
    give_task_worktree(state, task_id, branch, worktree_hint).await
}

async fn give_task_worktree(
    state: &AppState,
    task_id: &str,
    branch: Option<&str>,
    worktree_hint: Option<&str>,
) -> Result<PromoteWorktreeResult, String> {
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;

    if task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|p| !p.is_empty() && Path::new(p).is_dir())
    {
        return Ok(PromoteWorktreeResult {
            task,
            promoted: false,
        });
    }

    if state.orchestrator.is_task_active(task_id).await {
        return Err(format!(
            "Task '{task_id}' is currently running — wait for it to finish or stop it before promoting to a worktree"
        ));
    }

    let (repo_dir, repo_name, project_default_branch) = if let Some(pid) = task
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let proj = state
            .db
            .get_project(pid)?
            .ok_or_else(|| format!("Project '{pid}' not found"))?;
        let trimmed = resolve_task_repo_path(&proj, task.repo_id.as_deref());
        if trimmed.is_empty() {
            return Err(
                "Cannot create a worktree: selected project has no valid folder path".to_string(),
            );
        }
        let dir = PathBuf::from(trimmed);
        if !dir.is_dir() {
            return Err(format!(
                "Cannot create a worktree: project folder not found ({})",
                dir.display()
            ));
        }
        let repo_name = resolve_task_repo_name(&proj, task.repo_id.as_deref()).to_string();
        let default_branch =
            resolve_task_repo_default_branch(&proj, task.repo_id.as_deref()).map(str::to_string);
        (dir, repo_name, default_branch)
    } else {
        return Err(
            "Cannot create a worktree: task has no associated project or repository folder"
                .to_string(),
        );
    };

    let explicit_branch = branch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let task_base = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let proj_default = project_default_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let current_branch = match git_diff::default_base_branch(&repo_dir).await {
        Some(base) => Some(base),
        None => git_diff::current_git_branch(&repo_dir)
            .await
            .filter(|b| !git_diff::is_thread_branch(b)),
    };
    let fallback_task_branch = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !git_diff::is_thread_branch(s))
        .map(str::to_string);

    let has_explicit_branch = explicit_branch.is_some();
    let resolved_base = explicit_branch
        .or(task_base)
        .or(proj_default)
        .or(current_branch)
        .or(fallback_task_branch);

    let hint = worktree_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(task.title.as_str());

    let existing_unmerged_branch = if !has_explicit_branch && task.merged_at.is_none() {
        match task
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| {
                !s.is_empty()
                    && git_diff::is_thread_branch(s)
                    && Some(*s) != resolved_base.as_deref()
            }) {
            Some(existing)
                if matches!(
                    git_diff::branch_has_repo_changes(
                        &repo_dir,
                        existing,
                        resolved_base.as_deref(),
                    )
                    .await,
                    Ok(true)
                ) =>
            {
                Some(existing.to_string())
            }
            _ => None,
        }
    } else {
        None
    };

    let wt = match existing_unmerged_branch {
        Some(existing_branch) => {
            git_diff::attach_existing_branch_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                &repo_name,
                &existing_branch,
                Some(hint),
            )
            .await?
        }
        None => {
            git_diff::create_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                &repo_name,
                resolved_base.as_deref(),
                Some(hint),
            )
            .await?
        }
    };

    let wt_path_str = wt.path.to_string_lossy().to_string();
    let updated = match store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            branch: Some(Some(wt.branch.clone())),
            base_branch: Some(resolved_base),
            worktree_path: Some(Some(wt_path_str)),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        Ok(None) => {
            let _ = git_diff::remove_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                &wt.path,
                Some(&wt.branch),
            )
            .await;
            return Err(format!("Task '{task_id}' not found"));
        }
        Err(e) => {
            let _ = git_diff::remove_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                &wt.path,
                Some(&wt.branch),
            )
            .await;
            return Err(e);
        }
    };

    // Evict any cached ACP session bound to the previous non-worktree cwd so the next turn
    // starts cleanly inside the promoted worktree with the full conversation history.
    let _ = state.acp_manager.evict_chat_sessions(&updated.id).await;

    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });

    Ok(PromoteWorktreeResult {
        task: updated,
        promoted: true,
    })
}

pub(super) const PROJECT_FOLDER_MISSING: &str = "Project folder not found";
pub(super) const OUTSIDE_WORKTREE_REFUSAL: &str = "Refusing to run thread outside a worktree";

pub(crate) fn require_task_repo_folder(proj: &Project, repo_id: Option<&str>) -> Result<(), String> {
    let path = resolve_task_repo_path(proj, repo_id);
    if path.is_empty() || Path::new(path).is_dir() {
        return Ok(());
    }
    Err(format!(
        "{PROJECT_FOLDER_MISSING}: {path}. Update the folder for \"{}\", then try again.",
        proj.name
    ))
}

/// A saved folder that has gone missing must not look like "not a git repo", or the thread runs
/// in the default working folder, which may be another project.
pub(crate) fn require_project_folder(proj: &Project) -> Result<(), String> {
    require_task_repo_folder(proj, None)
}

/// Every thread on a git repo runs in its own worktree, so agent edits never land in the
/// primary checkout. Only a per-repo `default_use_worktree = false` opts out.
pub async fn ensure_task_worktree(state: &AppState, task: &OrchTask) -> Result<Option<OrchTask>, String> {
    // why: a Turbo lead merges on this machine; the machine picked for it is where its slices run.
    if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty())
        || super::nodes::hub_keeps_off(state, task)
        || (task.project_id.as_deref().is_some_and(|p| !p.trim().is_empty())
            && state.db.get_settings().is_ok_and(|s| s.local_no_project_work))
        || task
            .requested_node_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|n| {
                !task.is_turbo_lead()
                    && !n.is_empty()
                    && !n.eq_ignore_ascii_case("local")
                    && !n.eq_ignore_ascii_case("auto")
            })
    {
        return Ok(None);
    }
    if task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|p| !p.is_empty() && Path::new(p).is_dir())
    {
        return Ok(None);
    }
    let repo_dir = match task.project_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => {
            let Some(proj) = state.db.get_project(pid)? else {
                return Ok(None);
            };
            require_task_repo_folder(&proj, task.repo_id.as_deref())?;
            // A merged thread lost its worktree to the merge, so it gets one back even if the
            // repo has since opted out.
            if !proj.default_use_worktree && task.merged_at.is_none() {
                return Ok(None);
            }
            PathBuf::from(resolve_task_repo_path(&proj, task.repo_id.as_deref()))
        }
        None => return Ok(None),
    };
    if repo_dir.as_os_str().is_empty() || !git_diff::is_git_repo(&repo_dir).await {
        return Ok(None);
    }
    let promo = give_task_worktree(state, &task.id, None, None)
        .await
        .map_err(|e| format!("{OUTSIDE_WORKTREE_REFUSAL}: {e}"))?;
    Ok(Some(promo.task))
}

pub fn resolve_task_workspace(state: &AppState, task: &OrchTask, settings: &AppSettings) -> PathBuf {
    if let Some(wt) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = Path::new(wt);
        if p.is_dir() {
            return p.to_path_buf();
        }
    }
    let Some(pid) = task
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        let dir = state.data_dir.join("research-scratch").join(&task.id);
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
        let fallback = std::env::temp_dir()
            .join("roger-research-scratch")
            .join(&task.id);
        let _ = std::fs::create_dir_all(&fallback);
        return fallback;
    };
    if let Ok(Some(proj)) = state.db.get_project(pid) {
        let p = resolve_task_repo_path(&proj, task.repo_id.as_deref());
        if !p.is_empty() && Path::new(p).is_dir() {
            return PathBuf::from(p);
        }
    }
    let cfg_dir = settings.antigravity_working_dir.trim();
    if !cfg_dir.is_empty() && Path::new(cfg_dir).is_dir() {
        return PathBuf::from(cfg_dir);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Whether the call has finished editing, deleting or moving files. Later updates of a call may
/// omit its kind, so this reads the merged record.
fn changed_files(tool_calls: &[ToolCallRecord], id: &str) -> bool {
    tool_calls.iter().any(|tc| {
        tc.id == id
            && matches!(tc.status.trim().to_ascii_lowercase().as_str(), "completed" | "done")
            && matches!(
                tc.kind.trim().to_ascii_lowercase().as_str(),
                "edit" | "write" | "delete" | "move"
            )
    })
}

fn record_files_changed(state: &AppState, task_id: &str) {
    let changed = store::mark_files_changed(&state.db, task_id).and_then(|first| {
        if !first {
            return Ok(None);
        }
        store::get_task(&state.db, task_id)
    });
    match changed {
        Ok(Some(task)) => state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task }),
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] failed to record file changes of {task_id}: {e}"),
    }
}

fn tail_preview(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        trimmed.to_string()
    } else {
        let start = chars.len() - max_chars;
        let mut out = String::from("…");
        out.extend(&chars[start..]);
        out
    }
}

pub fn build_worker_context_block(task: &OrchTask) -> String {
    let mut lines = vec![
        "## Orchestrator Task Worker Context".to_string(),
        format!("You are executing isolated Orchestrator task **{}** (task_id: `{}`).", task.title, task.id),
    ];
    if !task.goal.trim().is_empty() {
        lines.push(format!("Goal: {}", task.goal.trim()));
    }
    if task.routing_slot.is_some() || task.work_type.is_some() {
        let badge = roger_protocol::format_routing_badge(
            task.routing_slot,
            task.work_type.as_deref(),
            &task.model,
        );
        lines.push(format!("Routing: `{badge}`"));
    }
    if let Some(reason) = task
        .slot_escalation_reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("Escalation: {reason}"));
    }
    lines.push(String::new());
    lines.push("You have the `roger-task-worker` MCP tools (`task_id` defaults to your task automatically):".to_string());
    lines.push("- `task_request_decision`: Pause and present either a **Document-First Plan Card** (`kind: \"plan\"`, attaching your `spec` artifact + any discrete open questions in `questions[]` — set `section_heading` on each question to match its markdown heading in the `spec` so it anchors inline under that section!) OR a standalone mid-flight **Decision Card** (`kind: \"decision\"` for blockers/trade-offs). Plan `spec` documents should use 4–5 clean top-level `##` sections (`Overview`, `Design`, `Implementation`, `Verification`, plus `Risks` only when needed), using `###` for subsections inside them. Never cram multiple open questions into one combined radio list. Whenever you have open questions or need user choices before proceeding, call `task_request_decision` (putting each question in `questions[]` or `options[]`) — never write open questions as markdown bullets in `task_complete`. If the user tells this thread to take on a Linear issue itself, pass its key as `work_key` so the issue is assigned to this thread.".to_string());
    lines.push("- You can't change your own model or routing, so never tell the user to use the routing chip and then resume. To offer a switch, set `routing` on a `task_request_decision` option, e.g. `{ \"preset\": \"Gemini\" }` (and/or `slot` for difficulty); Roger switches and resumes this thread when the user confirms.".to_string());
    lines.push("- `task_publish_artifact`: Attach or revise an artifact (`spec`, `doc`, `design`, `mockup`, `mermaid`, `script`, `image`, `video`, `diff`, `review_guide`, `test_results`, `url`) on this task. Pass `artifact_id` to publish a new revision in-place.".to_string());
    lines.push(format!("- `task_complete`: {} Keep wording plain-English and crisp. For read-only Audit/Research completions, also include concrete `suggested_actions` (`{{ label, description, prompt, kind, work_key, project_id }}`): the user ticks one or more and each starts its own thread, so give every item a self-contained `prompt`, the `kind` that fits it (`run` for one simple operation such as pushing a branch, `plan` for real changes, `research` for read-only investigation), and optional `project_id` when targeting a specific repository. Use 2–3 for audit follow-ups. When asked to find work to pick up, ALWAYS finish this way instead of with a Decision Card: one item per candidate (up to 8), with `work_key` set to its Linear issue key. Do NOT call `task_complete` when you have open questions for the user or at the end of a read-only planning pass waiting for Plan approval — use `task_request_decision(kind: \"plan\", questions: [...], ...)` or `task_request_decision(kind: \"decision\", ...)` instead so the UI renders interactive options.", domain_context::WORKER_COMPLETE_SUMMARY_DOMAIN_GUIDANCE));
    lines.push("- `task_get_source`: Read linked source research threads, their sub-threads, and full artifacts (`source_task_id`, optional `artifact_id`, `include_subthreads`) when this thread was handed off from research.".to_string());
    lines.push("- `task_block`: Put this thread on hold until other threads are settled, when it cannot continue without their work or the user asks it to wait for them. Pass their ids from **Open Threads** as `blocked_by`, then end your turn. The app hides the card and starts this thread again with their results once each one is merged, closed, cancelled or discarded. Never poll or wait for another thread yourself.".to_string());
    lines.push("- `status_get`: Read what any thread or Linear issue is doing right now, by id or part of a thread title. When text in a card mentions another thread or a Linear issue, write it as `[Name](status:<id>)` (a thread id from **Open Threads** or `status_get`, or `[ABC-123](status:ABC-123)` for an issue), which shows a live status; do not write its status in words beside it, because words go stale. Never use it in Slack or Linear posts, where it shows as a raw link.".to_string());
    lines.push("- `worker_pair_open`: Open a one-click **Pair Worker** card in the user's Card Deck (`name`, `worker_url`, optional `pairing_token`, `node_id`, `auto_sync_configs`). After running `roger-backend worker init` or `roger-backend worker rotate` (or setting up a remote worker node), call `worker_pair_open` to surface the card instead of printing raw Name / Node ID / Worker URL / Pairing Token blocks, and never echo raw `rgw_...` tokens into summaries, artifacts, or replies.".to_string());
    lines.push("- `phone_app_open`: Serve Roger's phone app (its mobile site) from the hub and get its link and one-time pairing code, when the user asks for Roger on their phone. Give them both in your reply.".to_string());
    lines.push("- `terminal_open`: Open an interactive **Terminal Card** in the user's Card Deck on this thread's machine (or a named machine) when the user must run a command or sign in interactively (e.g. `npx vercel login`, `gh auth login`). Give it a short `title` that says what it is for. When offering a terminal command as an option inside `task_request_decision`, set `terminal_command` on that option so Roger opens a live Terminal Card automatically.".to_string());
    lines.push("- `workspace_repo_card` (`roger-integrations`): Open a card to add a GitHub repo to a workspace, create a workspace with it, or remove it (`action`, `repo`, optional `workspace`). Nothing changes until the user confirms on the card.".to_string());
    lines.push("- Artifact links: when card text or a document mentions an artifact attached to this thread, give the artifact a `ref` and link the words the first time they appear, e.g. `[the events board](artifact:events-board)`, using natural words, not the artifact's title. Reuse the same `ref` when you publish a newer version. An artifact id (`artifact:oart_…`) also works, and is needed for another thread's artifact. In a Plan Card's `summary`, do NOT link the Plan `spec` artifact itself because the user is already reading it inline — only link companion artifacts such as diagrams, mockups, or prototypes. For something not attached, use a normal web link. Never use an artifact link in Slack or Linear posts, where it shows as a raw link.".to_string());
    lines.push("For work with more than two steps, keep a short to-do list with the TodoWrite tool (or the plan) and update it as each step starts and finishes, because Roger shows it on the thread card.".to_string());
    lines.push("When presenting mockups or visual plans, publish self-contained HTML/CSS/SVG as a `design` (preferred for interactive multi-variant prototypes using `<template data-variant=\"Option A\">...</template>` blocks or a JSON variant bundle) or `mockup` artifact, or a `mermaid` diagram artifact.".to_string());
    lines.push("A mockup of Roger's own UI can be tried against a sandbox; when the user presses Try it live, `window.roger` exists with `api` and `ws` (the clients in `crates/roger-backend/sandbox-client/api.ts` and `ws.ts`); `await window.roger.ready` first; use built-in fake data when `window.roger` is undefined; inline all scripts, styles, images and fonts.".to_string());
    lines.push("Builds and tests share a few slots across all threads. `[roger] Waiting for a build slot` means yours is queued, not stuck: leave it running (in the background if it may take long) instead of cancelling or retrying it.".to_string());
    lines.push("When working on Roger itself, check its UI in the checkout with `cargo run -p roger-app -- --demo test shot out.png`, `--demo test tree` or `--demo test script steps.json` (each renders demo data without a window and exits); never launch `Roger.app` or run `roger-app` without `--demo`, because both use the user's real data, and open a window only when the user asks to watch.".to_string());
    lines.push("When a user approves a Decision Card while adding substantial new visual, UX, or design ideas in their guidance (for example, a new animation concept or visual variant), prototype and confirm the new visual idea in this same thread via `task_request_decision` (with an updated `mockup` or visual artifact) before jumping straight into unreviewed code changes — unless they explicitly say to skip prototyping and build immediately.".to_string());
    lines.push("For `mermaid` diagrams rendered in Cards: prefer `flowchart TD` (or `LR` only for <=5 linear stages), max 2 subgraph levels, concise labels (<=5 words; put longer explanations in a companion `spec`/`doc`), and <=16 nodes per diagram.".to_string());
    lines.push(domain_context::WORKER_PLAN_SPEC_DOMAIN_GUIDANCE.to_string());
    if task.is_turbo_lead() {
        lines.push(String::new());
        lines.push(super::turbo::contract().to_string());
    } else if task.parent_task_id.is_none() {
        lines.push(String::new());
        lines.push(build_teams::parallel_guidance(
            &task.agent_id,
            &task.model,
            task.work_type.as_deref(),
            task.routing_slot,
        ));
    }
    let mut block = lines.join("\n");
    if let Some(auto_note) = super::autonomy::worker_context_section(task) {
        block.push_str("\n\n");
        block.push_str(auto_note);
    }
    if let Some(loop_note) = super::loop_runner::worker_context_section(task) {
        block.push_str("\n\n");
        block.push_str(&loop_note);
    }
    block
}

/// Tell agents which items other threads already hold, so work searches skip them.
pub(crate) fn build_assignments_block(db: &Database, own_task_id: Option<&str>) -> Option<String> {
    let assigned = store::list_active_assignments(db).unwrap_or_default();
    let mut lines = Vec::new();
    for task in &assigned {
        let key = task.work_key.as_deref().unwrap_or_default();
        // Nobody else can pick these up, and their titles carry captured error text.
        #[cfg(feature = "desktop")]
        if key.starts_with(crate::auto_fix::WORK_KEY_PREFIX) {
            continue;
        }
        let item = if key.contains('/') { "Next step" } else { key };
        if own_task_id == Some(task.id.as_str()) {
            lines.insert(0, format!("- {item} is assigned to this thread."));
        } else {
            lines.push(format!("- {item}: \"{}\" (`{}`)", task.title, task.id));
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.truncate(40);
    Some(format!(
        "### Assigned Work\nEach item below is held by one thread. Do not suggest or start an item another thread holds.\n{}",
        lines.join("\n")
    ))
}

/// The other threads a worker can wait for, so it can tell which ones the user means.
pub(super) fn open_thread_lines(
    db: &Database,
    own_task_id: Option<&str>,
) -> Result<Vec<String>, String> {
    let prefixes = store::project_prefix_map(db);
    Ok(store::list_tasks(db, None, None, None)?
        .iter()
        .filter(|t| {
            Some(t.id.as_str()) != own_task_id
                && t.settled_as().is_none()
                && t.parent_task_id.is_none()
        })
        .take(30)
        .map(|t| {
            let status = if t.is_blocked() { "blocked" } else { t.status.as_str() };
            let title = compact_single_line(&t.title, 120);
            match store::resolved_ticket_id(t, &prefixes) {
                Some(ticket_id) => format!("- [{ticket_id}] “{title}” (`{}`): {status}", t.id),
                None => format!("- “{title}” (`{}`): {status}", t.id),
            }
        })
        .collect())
}

fn build_open_threads_block(db: &Database, own_task_id: &str) -> Result<Option<String>, String> {
    let lines = open_thread_lines(db, Some(own_task_id))?;
    Ok((!lines.is_empty()).then(|| {
        format!(
            "### Open Threads\nOther threads the user has open. Use this only to find the ids for `task_block` and for live status links (`[Name](status:<id>)`).\n{}",
            lines.join("\n")
        )
    }))
}

pub(crate) struct TaskRunGuard {
    pub(crate) state: AppState,
    pub(crate) task_id: String,
    pub(crate) run_id: String,
    pub(crate) disarmed: bool,
}

impl Drop for TaskRunGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let state = self.state.clone();
        let task_id = self.task_id.clone();
        let run_id = self.run_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let outcome = state.orchestrator.finish_active_task(&task_id, &run_id).await;
                if matches!(
                    outcome,
                    FinishTaskOutcome::NotActive | FinishTaskOutcome::Superseded
                ) {
                    return;
                }
                state.compute.notify_change();
                if state.orchestrator.is_task_active(&task_id).await {
                    return;
                }
                if let Ok(Some(current)) = store::get_task(&state.db, &task_id) {
                    if matches!(
                        current.status,
                        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
                    ) {
                        state.orchestrator.clear_queued_merge_state(&task_id).await;
                        if state.orchestrator.is_task_active(&task_id).await {
                            return;
                        }
                        let err = "Worker task terminated unexpectedly".to_string();
                        if let Ok(updated) = store::transition_task(
                            &state.db,
                            &task_id,
                            &[OrchTaskStatus::Running, OrchTaskStatus::NeedsApproval],
                            OrchTaskStatus::Failed,
                            UpdateOrchTaskParams {
                                current_activity: Some(None),
                                error: Some(Some(err.clone())),
                                merge_queued: Some(false),
                                merge_queued_strategy: Some(None),
                                auto_resumed_at: Some(None),
                                auto_resume_count: Some(0),
                                ..Default::default()
                            },
                        ) {
                            state
                                .orchestrator
                                .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
                            state.orchestrator.publish_event(
                                &state,
                                OrchEvent::TaskFailed {
                                    task_id: updated.id,
                                    title: updated.title,
                                    error: err,
                                },
                            );
                        }
                    }
                }
            });
        }
    }
}

pub(crate) fn resolve_turn_join_error(
    join_res: Result<Result<(), String>, tokio::task::JoinError>,
    stream_err: Option<String>,
) -> Option<String> {
    if stream_err.is_some() {
        return stream_err;
    }
    match join_res {
        Ok(Ok(())) => None,
        Ok(Err(err)) => Some(err),
        Err(join_err) => {
            if join_err.is_panic() {
                Some("Worker turn panicked unexpectedly".to_string())
            } else {
                Some(format!("Worker turn aborted unexpectedly: {join_err}"))
            }
        }
    }
}

pub(super) const COMPUTE_PAUSE_RESUME_PROMPT: &str = "This thread was briefly paused by Roger's compute cap to free system resources. Review your recent progress in this workspace and continue from where you left off.";

pub(super) fn build_pause_resume_prompt(tool_calls: &[ToolCallRecord]) -> String {
    let running_cmd = tool_calls.iter().rev().find_map(|tc| {
        let status = tc.status.trim().to_ascii_lowercase();
        if matches!(
            status.as_str(),
            "completed" | "done" | "failed" | "error" | "cancelled" | "canceled"
        ) {
            return None;
        }
        let from_input = tc.input.as_ref().and_then(|v| {
            v.get("command")
                .or_else(|| v.get("cmd"))
                .and_then(|c| c.as_str())
                .map(|s| compact_single_line(s, 160))
                .filter(|s| !s.is_empty())
        });
        let label = from_input
            .or_else(|| {
                let t = compact_single_line(&tc.title, 160);
                (!t.is_empty() && t != "Tool call").then_some(t)
            })
            .or_else(|| {
                let act = roger_protocol::format_tool_activity_parts(
                    &tc.kind,
                    &tc.title,
                    tc.input.as_ref(),
                );
                let c = compact_single_line(&act, 160);
                (!c.is_empty()).then_some(c)
            });
        label
    });
    match running_cmd {
        Some(cmd) => format!(
            "Paused while running `{cmd}`. Check its state and run it again if you still need it."
        ),
        None => COMPUTE_PAUSE_RESUME_PROMPT.to_string(),
    }
}

pub async fn spawn_task_turn(
    state: AppState,
    task_id: String,
    prompt: String,
) -> Result<OrchTask, String> {
    spawn_task_turn_with_attachments(state, task_id, prompt, Vec::new()).await
}

pub(super) async fn spawn_pinned_task_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    restart_resume: bool,
) -> Result<OrchTask, String> {
    let (resolution, after_restart, supersede) = if restart_resume {
        (ResolutionChange::Keep, true, false)
    } else {
        (ResolutionChange::Clear, false, true)
    };
    start_turn(
        state,
        task_id,
        prompt,
        Vec::new(),
        resolution,
        after_restart,
        supersede,
        true,
        false,
    )
    .await
}

/// Starts a turn on new instructions, which end any conflict resolution: the work changed, so it
/// must not merge by itself any more.
pub const EXCLUDED_NODE_MARKER: &str = "is excluded, so no new work starts there";

const LOCAL_MACHINE_NAME: &str = "This Mac";

fn node_is_auto(node_id: &str) -> bool {
    node_id.is_empty() || node_id.eq_ignore_ascii_case("auto")
}

pub fn refuse_if_excluded(state: &AppState, node_id: Option<&str>) -> Result<(), String> {
    let node_id = match node_id.map(str::trim) {
        Some(id) if node_is_auto(id) => return Ok(()),
        Some(id) => id,
        None => "local",
    };
    if roger_protocol::is_every_machine(node_id) {
        return Err("Every machine can only be chosen for one new thread without a repository.".to_string());
    }
    let settings = state.db.get_settings().unwrap_or_default();
    if !is_node_excluded(&settings.node_routing_excluded_nodes, node_id) {
        return Ok(());
    }
    let name = if node_id.eq_ignore_ascii_case("local") {
        LOCAL_MACHINE_NAME.to_string()
    } else {
        state
            .db
            .get_worker_node(node_id)
            .ok()
            .flatten()
            .map_or_else(|| node_id.to_string(), |node| node.name)
    };
    Err(excluded_node_refusal(&name))
}

pub(crate) fn inherited_node_unless_excluded(
    state: &AppState,
    node_id: Option<String>,
) -> Option<String> {
    node_id.filter(|id| node_is_auto(id) || refuse_if_excluded(state, Some(id)).is_ok())
}

fn thread_machine(task: &OrchTask) -> Option<&str> {
    [&task.node_id, &task.requested_node_id]
        .into_iter()
        .filter_map(|value| value.as_deref().map(str::trim))
        .find(|id| !node_is_auto(id))
}

fn refuse_follow_up_on_excluded_machine(state: &AppState, task: &OrchTask) -> Result<(), String> {
    refuse_if_excluded(state, thread_machine(task))
        .map_err(|refusal| format!("{refusal} Move this thread to another machine, or include the machine again."))
}

pub async fn spawn_task_turn_with_attachments(
    state: AppState,
    task_id: String,
    prompt: String,
    attachments: Vec<Attachment>,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        attachments,
        ResolutionChange::Clear,
        false,
        true,
        false,
        false,
    )
    .await
}

pub async fn send_or_queue_task_message(
    state: AppState,
    task_id: String,
    content: String,
    attachments: Vec<Attachment>,
) -> Result<(OrchTask, bool), String> {
    let trimmed = content.trim().to_string();
    if trimmed.is_empty() && attachments.is_empty() {
        return Err("content or attachments is required".to_string());
    }
    let existing = store::get_task(&state.db, &task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if let Some(refusal) = super::blockers::refusal(&existing) {
        return Err(refusal);
    }
    super::home::must_run_here(&state.db, &task_id)?;
    refuse_follow_up_on_excluded_machine(&state, &existing)?;
    let waits_for_worker = matches!(
        existing.status,
        OrchTaskStatus::Queued | OrchTaskStatus::NeedsDecision
    ) && store::awaited_run_for_task(&state.db, &task_id)?.is_some();
    let queued = if waits_for_worker {
        Some(store::enqueue_task_message(&state.db, &task_id, &trimmed, &attachments))
    } else {
        state
            .orchestrator
            .while_task_busy(&task_id, || {
                store::enqueue_task_message(&state.db, &task_id, &trimmed, &attachments)
            })
            .await
    };
    if let Some(res) = queued {
        res?;
        let task = store::get_task(&state.db, &task_id)?
            .ok_or_else(|| format!("Task '{task_id}' not found"))?;
        state
            .orchestrator
            .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
        return Ok((task, true));
    }
    match spawn_task_turn_with_attachments(
        state.clone(),
        task_id.clone(),
        trimmed.clone(),
        attachments.clone(),
    )
    .await
    {
        Ok(task) => Ok((task, false)),
        Err(e) if e.contains("already running") && !e.contains("already running a merge") => {
            let retried = state
                .orchestrator
                .while_task_busy(&task_id, || {
                    store::enqueue_task_message(&state.db, &task_id, &trimmed, &attachments)
                })
                .await;
            if let Some(res) = retried {
                res?;
                let task = store::get_task(&state.db, &task_id)?
                    .ok_or_else(|| format!("Task '{task_id}' not found"))?;
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
                return Ok((task, true));
            }
            Err(e)
        }
        Err(e) => Err(e),
    }
}

pub fn drain_queued_messages(
    state: AppState,
    task_id: String,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<OrchTask>, String>> + Send>> {
    Box::pin(async move {
        let queued = store::list_queued_messages(&state.db, &task_id)?;
        if queued.is_empty() {
            return Ok(None);
        }
        let combined_content = queued
            .iter()
            .map(|m| m.content.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let combined_attachments: Vec<Attachment> = queued
            .iter()
            .flat_map(|m| m.attachments.iter().cloned())
            .collect();
        let ids: Vec<String> = queued.iter().map(|m| m.id.clone()).collect();
        store::delete_queued_messages_by_ids(&state.db, &task_id, &ids)?;
        let started = match super::ticket_manager::unplaced_on_hub(&state, &task_id).await {
            Ok(Some(unplaced)) => {
                super::ticket_manager::place_follow_up(
                    &state,
                    &unplaced,
                    &combined_content,
                    combined_attachments,
                )
                .await
            }
            Ok(None) => {
                spawn_task_turn_with_attachments(
                    state.clone(),
                    task_id.clone(),
                    combined_content,
                    combined_attachments,
                )
                .await
            }
            Err(e) => Err(e),
        };
        match started {
            Ok(task) => Ok(Some(task)),
            Err(e) => {
                let _ = store::restore_queued_messages(&state.db, &queued);
                if let Ok(Some(refreshed)) = store::get_task(&state.db, &task_id) {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: refreshed });
                }
                Err(e)
            }
        }
    })
}

/// Starts the turn a backend restart cut off, keeping the counters that stop a crash loop.
pub(super) async fn spawn_restart_resume_turn(
    state: AppState,
    task_id: String,
    prompt: String,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        Vec::new(),
        ResolutionChange::Keep,
        true,
        false,
        false,
        false,
    )
    .await
}

/// Starts a turn that carries on with the work it was interrupted in.
pub async fn continue_task_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    attachments: Vec<Attachment>,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        attachments,
        ResolutionChange::Keep,
        false,
        false,
        false,
        false,
    )
    .await
}

pub(super) async fn spawn_resolution_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    resolution: ConflictResolution,
) -> Result<OrchTask, String> {
    let change = ResolutionChange::Set(resolution);
    start_turn(
        state,
        task_id,
        prompt,
        Vec::new(),
        change,
        false,
        false,
        false,
        false,
    )
    .await
}

pub(super) async fn spawn_base_sync_turn(
    state: AppState,
    task_id: String,
    prompt: String,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        Vec::new(),
        ResolutionChange::Keep,
        false,
        false,
        false,
        true,
    )
    .await
}

enum ResolutionChange {
    Clear,
    Keep,
    Set(ConflictResolution),
}

fn push_failure_section(task: &OrchTask) -> Option<String> {
    let error = task.merge_push_error.as_deref()?.trim();
    if error.is_empty() || task.merged_at.is_none() || task.acknowledged_at.is_some() {
        return None;
    }
    let base = task.base_branch.as_deref().unwrap_or("main");
    Some(format!(
        "## Push to origin failed\n\
         This thread's work is merged into local `{base}`, but pushing it to origin failed, so \
         origin does not have it. You are in a new worktree created from local `{base}`. Make \
         changes here and never edit the primary checkout.\n\n\
         Output of the failed push:\n```\n{error}\n```"
    ))
}

pub(crate) async fn prepare_readonly_companion_worktrees(
    worktrees_dir: &Path,
    task: &OrchTask,
    project: Option<&Project>,
) -> Vec<crate::worker::server::ReadonlyWorktree> {
    let Some(project) = project else {
        return Vec::new();
    };
    if project.repos.len() <= 1 {
        return Vec::new();
    }
    let target_repo = checkout_queue::resolve_task_repo(project, task.repo_id.as_deref());
    let target_canon = target_repo
        .map(|r| r.path.trim())
        .filter(|p| !p.is_empty())
        .and_then(|p| std::fs::canonicalize(p).ok());

    let mut companions = Vec::new();
    for repo in &project.repos {
        if target_repo.is_some_and(|t| t.repo_id == repo.repo_id) {
            continue;
        }
        let trimmed = repo.path.trim();
        if trimmed.is_empty() {
            continue;
        }
        let repo_path = Path::new(trimmed);
        if !repo_path.is_dir() || !repo_path.join(".git").exists() {
            continue;
        }
        if let (Some(target_c), Ok(repo_c)) = (&target_canon, std::fs::canonicalize(repo_path)) {
            if target_c == &repo_c {
                continue;
            }
        }
        match crate::worker::server::ensure_readonly_worktree(
            repo_path,
            worktrees_dir,
            &task.id,
            &repo.repo_id,
            repo.default_branch.as_deref(),
            None,
        )
        .await
        {
            Ok(ro_path) => {
                let name = repo
                    .github_repo
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        repo_path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                    })
                    .unwrap_or_else(|| repo.repo_id.clone());
                companions.push(crate::worker::server::ReadonlyWorktree {
                    name,
                    path: ro_path,
                });
            }
            Err(e) => {
                eprintln!(
                    "[orchestrator] failed to prepare readonly worktree for '{}' ({}): {e}",
                    repo.repo_id, task.id
                );
            }
        }
    }
    companions
}

fn turn_context_block(state: &AppState, task: &OrchTask) -> String {
    let mut context_block = build_worker_context_block(task);
    if let Some(domain_map) = domain_context::format_project_domain_context(
        &state.db,
        task.project_id.as_deref(),
        DomainContextDetail::Full,
    ) {
        context_block.push_str("\n\n");
        context_block.push_str(&domain_map);
    }
    if super::turbo::is_unattended(&state.db, task) {
        context_block.push_str("\n\n");
        context_block.push_str(super::turbo::unattended_rules());
    }
    if let Some(assignments) = build_assignments_block(&state.db, Some(&task.id)) {
        context_block.push_str("\n\n");
        context_block.push_str(&assignments);
    }
    let open_threads = match task.parent_task_id {
        Some(_) => Ok(None),
        None => build_open_threads_block(&state.db, &task.id),
    };
    match open_threads {
        Ok(Some(open)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&open);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] cannot list open threads for {}: {e}", task.id),
    }
    match subthreads::context_block(&state.db, task) {
        Ok(Some(block)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&block);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] no sub-thread context for {}: {e}", task.id),
    }
    match super::handoff::build_inherited_sources_context_block(&state.db, task) {
        Ok(Some(block)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&block);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] no inherited sources context for {}: {e}", task.id),
    }
    let handover = store::list_task_messages(&state.db, &task.id).and_then(|messages| {
        let filtered = super::safeguard::filter_messages_for_history(&state.db, &task.id, messages);
        model_changes::handover_block(state, task, &filtered)
    });
    match handover {
        Ok(Some(block)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&block);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] cannot hand {} over: {e}", task.id),
    }
    context_block
}

async fn retarget_thread(state: &AppState, task_id: &str) -> Option<Retarget> {
    let before = store::get_task(&state.db, task_id).ok().flatten()?;
    let target = fallback::thread_target(&state.db, &before);
    let (preferred_agent_id, preferred_model) = target.preferred?;
    let updated = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            agent_id: Some(target.agent_id),
            model: Some(target.model),
            preferred_agent_id: Some(Some(preferred_agent_id)),
            preferred_model: Some(Some(preferred_model)),
            ..Default::default()
        },
    );
    let task = match updated {
        Ok(task) => task?,
        Err(e) => {
            eprintln!("[orchestrator] cannot move {task_id} to a stand-in model: {e}");
            return None;
        }
    };
    if let Err(e) =
        model_changes::follow(state, &before, &task, ModelChangeCause::ProviderLimit).await
    {
        eprintln!("[orchestrator] cannot record the stand-in model of {task_id}: {e}");
    }
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    Some(Retarget {
        context_block: turn_context_block(state, &task),
        agent_id: task.agent_id,
        model: task.model,
    })
}

async fn supersede_pending_decisions_for_new_turn(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    feedback: &str,
) -> Result<bool, String> {
    let pending: Vec<_> = store::list_decisions(&state.db, Some(task_id))?
        .into_iter()
        .filter(|d| {
            d.status == "pending" && d.kind != "results" && d.kind != super::types::VERSIONS_KIND
        })
        .collect();
    if pending.is_empty() {
        return Ok(false);
    }
    let trimmed = feedback.trim();
    let answer = if trimmed.is_empty() {
        "Superseded by follow-up message"
    } else {
        trimmed
    };
    let mut resolved_any = false;
    for decision in pending {
        let lock = state.orchestrator.plan_reply_lock_for(&decision.id).await;
        let _guard = lock.lock().await;
        let Some(current) = store::get_decision(&state.db, &decision.id)? else {
            continue;
        };
        if current.status != "pending" {
            continue;
        }
        if current.kind == "plan" {
            // why: keeps work_stage in planning so a follow-up never promotes an unapproved plan to building.
            store::set_decision_outcome(&state.db, &current.id, "revise")?;
        }
        let Some(resolved) =
            store::resolve_decision(&state.db, &current.id, "resolved", Some(answer))?
        else {
            continue;
        };
        super::decision_chat::evict_decision_chat_sessions(state, &current.id).await;
        super::plan_replies::close_open_replies(state, &current.id).await?;
        if current.kind == "plan" {
            super::plan_side_chat::close_open_side_chats(state, &current.id).await?;
        }
        state.orchestrator.publish_event(
            state,
            OrchEvent::DecisionResolved {
                decision: resolved,
                task_title: task_title.to_string(),
            },
        );
        resolved_any = true;
    }
    Ok(resolved_any)
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
async fn start_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    attachments: Vec<Attachment>,
    resolution: ResolutionChange,
    after_restart: bool,
    supersede_pending_decisions: bool,
    compute_pinned: bool,
    is_base_sync_turn: bool,
) -> Result<OrchTask, String> {
    let effective_prompt = if prompt.trim().is_empty() {
        if attachments.is_empty() {
            return Err("Task prompt cannot be empty".to_string());
        }
        "See attached files.".to_string()
    } else {
        prompt
    };
    let existing = store::get_task(&state.db, &task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if let Some(refusal) = super::blockers::refusal(&existing) {
        return Err(refusal);
    }
    super::home::must_run_here(&state.db, &task_id)?;
    if existing.machine_run.is_some() {
        return Err(super::machine_runs::TURN_REFUSAL.to_string());
    }
    if existing.node_id.is_none() && super::nodes::hub_keeps_off(&state, &existing) {
        return Err(super::nodes::HUB_WAITS_FOR_WORKER.to_string());
    }
    if existing.node_id.is_none()
        && state.server.is_hub()
        && state.db.get_settings().is_ok_and(|s| s.local_no_project_work)
        && !super::machine_runs::is_fixed_to_machine(&state.db, &existing.id).unwrap_or(false)
    {
        return Err(super::nodes::HUB_NO_PROJECT_WORK.to_string());
    }
    if !after_restart {
        refuse_follow_up_on_excluded_machine(&state, &existing)?;
    }
    if state.orchestrator.is_task_busy(&task_id).await {
        return Err(format!("Task '{task_id}' is already running"));
    }
    subthreads::detach_if_over(&state.db, &existing)?;
    let existing = model_changes::apply_pending(&state, existing).await?;
    let queued_before = store::queued_start(&state.db, &task_id)?;
    let held_before = queued_before.as_ref().and_then(|start| start.held);
    let releases_held_turn = held_before.is_some()
        && attachments.is_empty()
        && effective_prompt == super::task_lifecycle::DEFAULT_RESUME_PROMPT;
    let attachments: Vec<Attachment> = match queued_before {
        Some(queued) => queued.attachments.into_iter().chain(attachments).collect(),
        None => attachments,
    };
    let effective_prompt = match store::held_prompt(&state.db, &task_id)? {
        Some(held) if effective_prompt == super::task_lifecycle::DEFAULT_RESUME_PROMPT => held,
        Some(held) => format!("{held}\n\n{effective_prompt}"),
        None => effective_prompt,
    };
    if let Some(problem) = model_changes::pinned_problem(&state, &existing).await? {
        return model_changes::hold(
            &state,
            &task_id,
            &effective_prompt,
            attachments,
            &problem.message,
        );
    }

    // Reopening a closed thread must not take its item back from the thread that has it now.
    if let Some(ref key) = existing.work_key {
        if store::check_work_key_free(&state.db, key, Some(&task_id)).is_err() {
            store::clear_work_key(&state.db, &task_id)?;
        }
    }

    state
        .orchestrator
        .supersede_handed_back_turn(&task_id, SUPERSEDE_RELEASE_TIMEOUT)
        .await;
    // A retry push holds the merge claim; refuse before creating a worktree for nothing.
    if state.orchestrator.is_merge_active(&task_id).await {
        return Err(format!(
            "Task '{task_id}' is already running a merge — try again when it finishes"
        ));
    }
    // Needs the task to be unregistered, and a failure must stop the turn: without a worktree
    // the agent would run in the primary checkout.
    let existing = ensure_task_worktree(&state, &existing)
        .await?
        .unwrap_or(existing);
    store::abandon_remote_runs(&state.db, &task_id)?;
    state.orchestrator.await_base_sync(&task_id).await;
    if !is_base_sync_turn && !after_restart {
        state.orchestrator.reset_base_sync_auto_turns(&task_id).await;
    }
    let Some((run_id, cancel_rx)) = state.orchestrator.try_register_active_task(&task_id).await
    else {
        return Err(format!("Task '{task_id}' is already running"));
    };
    if compute_pinned {
        state.orchestrator.mark_task_compute_pinned(&task_id).await;
    }
    if state.orchestrator.is_merge_active(&task_id).await {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(format!(
            "Task '{task_id}' is already running a merge — try again when it finishes"
        ));
    }
    // Armed from registration: a dropped request must not leave the task registered forever.
    let run_guard = TaskRunGuard {
        state: state.clone(),
        task_id: task_id.clone(),
        run_id: run_id.clone(),
        disarmed: false,
    };

    if let Some(reason) = update_wait(&state, &task_id, &existing).await {
        let turn = HeldPrompt {
            prompt: effective_prompt,
            reason,
            resolution,
            keeps_queued_merge: releases_held_turn,
            start: QueuedStart {
                attachments,
                restart_resume: after_restart,
                held: Some(HeldTurn {
                    keeps_resolution: held_before.is_some_and(|held| held.keeps_resolution),
                    pinned: compute_pinned || held_before.is_some_and(|held| held.pinned),
                }),
            },
        };
        let parked = park_turn(&state, &task_id, turn).await;
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return parked;
    }

    let effective_prompt = if !is_base_sync_turn {
        match super::base_sync::sync_before_turn(&state, &existing).await {
            Some(section) => format!("{effective_prompt}\n\n{section}"),
            None => effective_prompt,
        }
    } else {
        effective_prompt
    };

    let effective_prompt = match super::blockers::prompt_section(&state, &existing).await? {
        Some(section) => format!("{effective_prompt}\n\n{section}"),
        None => effective_prompt,
    };
    let effective_prompt = match push_failure_section(&existing) {
        Some(section) => format!("{effective_prompt}\n\n{section}"),
        None => effective_prompt,
    };
    let extra_repo_notes = checkout_queue::take_extra_repo_notes(&task_id);
    let effective_prompt = if extra_repo_notes.is_empty() {
        effective_prompt
    } else {
        format!("{effective_prompt}\n\n{}", extra_repo_notes.join("\n"))
    };

    if let Err(err) = store::add_task_message_with_attachments(
        &state.db,
        &task_id,
        "user",
        &effective_prompt,
        attachments,
        Vec::new(),
        Vec::new(),
    ) {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }
    // The stored prompt carries it from here on.
    if let Err(err) = super::blockers::forget_hold(&state, &task_id) {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }
    if let Err(err) = store::set_queue_reason(&state.db, &task_id, None) {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }

    let current = match store::get_task(&state.db, &task_id) {
        Ok(Some(current)) => current,
        Ok(None) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(format!("Task '{task_id}' not found"));
        }
        Err(err) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(err);
        }
    };
    let target = fallback::thread_target(&state.db, &current);
    let conflict_resolution = match resolution {
        ResolutionChange::Clear => None,
        ResolutionChange::Set(next) => Some(next),
        ResolutionChange::Keep => existing.conflict_resolution.map(|r| ConflictResolution {
            handed_over: false,
            ..r
        }),
    };
    if !releases_held_turn {
        state.orchestrator.clear_queued_merge_state(&task_id).await;
    }
    let change_cause = target.cause;
    let (preferred_agent_id, preferred_model) = target.preferred.unzip();
    let next_loop_state = if current.loop_config.as_ref().is_some_and(|c| c.is_active()) {
        match current.loop_state.clone() {
            None => Some(Some(OrchLoopState::initial_running())),
            Some(mut st)
                if matches!(st.phase, LoopPhase::Idle | LoopPhase::WaitingRetry)
                    || (matches!(
                        current.status,
                        OrchTaskStatus::Failed | OrchTaskStatus::Queued
                    ) && st.phase == LoopPhase::Stopped
                        && st.stop_reason == Some(LoopStopReason::TurnError)) =>
            {
                st.iteration = st.iteration.max(1);
                st.phase = LoopPhase::Running;
                st.stop_reason = None;
                Some(Some(st))
            }
            Some(_) => None,
        }
    } else {
        None
    };
    let mut task = match store::update_task(
        &state.db,
        &task_id,
        UpdateOrchTaskParams {
            agent_id: Some(target.agent_id),
            model: Some(target.model),
            preferred_agent_id: Some(preferred_agent_id),
            preferred_model: Some(preferred_model),
            status: Some(OrchTaskStatus::Running),
            current_activity: Some(Some("Starting…".to_string())),
            error: Some(None),
            merge_queued: (!releases_held_turn).then_some(false),
            merge_queued_strategy: (!releases_held_turn).then_some(None),
            merge_in_progress: Some(false),
            merged_at: Some(None),
            acknowledged_at: Some(None),
            merge_push_error: Some(None),
            auto_resumed_at: (!after_restart).then_some(None),
            auto_resume_count: (!after_restart).then_some(0),
            merge_blocker: Some(None),
            merge_check: (!releases_held_turn).then_some(None),
            conflict_resolution: Some(conflict_resolution),
            loop_state: next_loop_state,
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        Ok(None) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(format!("Task '{task_id}' not found"));
        }
        Err(err) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(err);
        }
    };
    if let Err(err) = model_changes::follow(&state, &current, &task, change_cause).await {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }

    if supersede_pending_decisions {
        if let Err(err) = subthreads::resolve_pending_results_for_change_request(
            &state,
            &task.id,
            &task.title,
            &effective_prompt,
        )
        .await
        {
            eprintln!(
                "[orchestrator] failed to resolve pending results card for {}: {err}",
                task.id
            );
        }
        match supersede_pending_decisions_for_new_turn(
            &state,
            &task.id,
            &task.title,
            &effective_prompt,
        )
        .await
        {
            Ok(true) => {
                if let Ok(Some(refreshed)) = store::get_task(&state.db, &task.id) {
                    task = refreshed;
                }
            }
            Ok(false) => {}
            Err(err) => {
                eprintln!(
                    "[orchestrator] failed to supersede pending decisions for {}: {err}",
                    task.id
                );
            }
        }
    }

    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });

    let returned_task = task.clone();
    spawn_turn_pipeline(
        state,
        task,
        run_guard,
        run_id,
        cancel_rx,
        TurnSource::Prompt(effective_prompt),
    );
    Ok(returned_task)
}

/// why: asked after registering, so a hold set meanwhile still counts this turn or stops it.
async fn update_wait(state: &AppState, task_id: &str, task: &OrchTask) -> Option<String> {
    let hold = state.orchestrator.update_hold();
    let hub_wait = |local: bool| {
        hold.holds(local)
            .then(|| super::update_hold::HUB_UPDATE_WAIT_REASON.to_string())
    };
    match task.node_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(node_id) => {
            state.orchestrator.mark_turn_elsewhere(task_id).await;
            hub_wait(false).or_else(|| state.workers.update_wait_reason_for(state, node_id))
        }
        None => hub_wait(true),
    }
}

struct HeldPrompt {
    prompt: String,
    reason: String,
    resolution: ResolutionChange,
    keeps_queued_merge: bool,
    start: QueuedStart,
}

async fn park_turn(state: &AppState, task_id: &str, turn: HeldPrompt) -> Result<OrchTask, String> {
    let HeldPrompt {
        prompt,
        reason,
        resolution,
        keeps_queued_merge,
        mut start,
    } = turn;
    if let Some(held) = start.held.as_mut() {
        held.keeps_resolution |= !matches!(resolution, ResolutionChange::Clear);
    }
    store::abandon_remote_runs(&state.db, task_id)?;
    store::hold_prompt(&state.db, task_id, &prompt)?;
    if !keeps_queued_merge {
        state.orchestrator.clear_queued_merge_state(task_id).await;
    }
    let conflict_resolution = match resolution {
        ResolutionChange::Clear => Some(None),
        ResolutionChange::Set(next) => Some(Some(next)),
        ResolutionChange::Keep => None,
    };
    store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Queued),
            current_activity: Some(None),
            error: Some(None),
            merge_queued: (!keeps_queued_merge).then_some(false),
            merge_queued_strategy: (!keeps_queued_merge).then_some(None),
            acknowledged_at: Some(None),
            conflict_resolution,
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    store::set_queue_reason(&state.db, task_id, Some(&reason))?;
    store::set_queued_start(&state.db, task_id, &start)?;
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    Ok(task)
}

enum TurnSource {
    Prompt(String),
    Reattached(ReattachedRun),
}

/// why: the worker already holds this turn, so nothing new is sent to it.
pub(super) async fn reattach_remote_turn(
    state: AppState,
    task_id: &str,
    run: ReattachedRun,
) -> Result<(), String> {
    let existing = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    state
        .orchestrator
        .supersede_handed_back_turn(task_id, SUPERSEDE_RELEASE_TIMEOUT)
        .await;
    let Some((run_id, cancel_rx)) = state.orchestrator.try_register_active_task(task_id).await
    else {
        return Err(format!("Task '{task_id}' is already running"));
    };
    let run_guard = TaskRunGuard {
        state: state.clone(),
        task_id: task_id.to_string(),
        run_id: run_id.clone(),
        disarmed: false,
    };
    state.orchestrator.mark_turn_elsewhere(task_id).await;
    let still_working = matches!(
        existing.status,
        OrchTaskStatus::Queued | OrchTaskStatus::Running
    );
    if still_working {
        store::set_queue_reason(&state.db, task_id, None)?;
    } else {
        state.orchestrator.mark_turn_handed_back(task_id).await;
    }
    let task = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: still_working.then_some(OrchTaskStatus::Running),
            current_activity: still_working.then(|| Some("Catching up…".to_string())),
            error: Some(None),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
    spawn_turn_pipeline(
        state,
        task,
        run_guard,
        run_id,
        cancel_rx,
        TurnSource::Reattached(run),
    );
    Ok(())
}

/// why: the thread gives up its compute slot while it waits, and the run row remembers the turn.
pub(super) fn wait_for_worker(state: &AppState, task: &OrchTask, node_id: &str) {
    // why: a cut off writer has no saved session, so it needs its whole job again.
    let held = if build_teams::is_writer(task) {
        format!("{COMPUTE_PAUSE_RESUME_PROMPT}\n\nYour job:\n{}", task.goal)
    } else {
        COMPUTE_PAUSE_RESUME_PROMPT.to_string()
    };
    let reason = format!("Waiting for {}", super::nodes::worker_name(state, node_id));
    let parked = store::hold_prompt(&state.db, &task.id, &held)
        .and_then(|()| store::set_queue_reason(&state.db, &task.id, Some(&reason)))
        .and_then(|()| {
            store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Queued),
                    current_activity: Some(Some(reason.clone())),
                    error: Some(None),
                    ..Default::default()
                },
            )
        });
    match parked {
        Ok(Some(updated)) => {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            super::ticket_manager::maybe_spawn_offline_fallback(state, &task.id, node_id);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] cannot make {} wait: {e}", task.id),
    }
}

async fn show_saved_reply(state: &AppState, task_id: &str) {
    state.orchestrator.clear_live_transcript(task_id).await;
    if let Ok(Some(task)) = store::get_task(&state.db, task_id) {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
}

fn spawn_turn_pipeline(
    state: AppState,
    task: OrchTask,
    run_guard: TaskRunGuard,
    run_id: String,
    cancel_rx: oneshot::Receiver<()>,
    source: TurnSource,
) {
    let remote_run_id = match &source {
        TurnSource::Reattached(run) => Some(run.run_id.clone()),
        TurnSource::Prompt(_) => task.node_id.is_some().then(|| run_id.clone()),
    };
    let (workers, hub, task_id) = (state.workers.clone(), state.clone(), task.id.clone());
    let accepted_run_id = remote_run_id.clone();
    let pipeline = tokio::spawn(async move {
        let mut run_guard = run_guard;
        let (effective_prompt, reattached) = match source {
            TurnSource::Prompt(prompt) => (prompt, None),
            TurnSource::Reattached(run) => (String::new(), Some(run)),
        };
        let messages = store::list_task_messages(&state.db, &task.id).unwrap_or_default();
        let step_anchor_id = messages.last().map(|m| m.id.clone());
        let sent_message = messages.last().filter(|m| m.role == "user").cloned();
        let filtered_messages =
            super::safeguard::filter_messages_for_history(&state.db, &task.id, messages);
        let model_changes = model_changes::list(&state.db, &task.id).unwrap_or_else(|e| {
            eprintln!("[orchestrator] cannot read the model changes of {}: {e}", task.id);
            Vec::new()
        });
        let history = model_changes::to_chat_history(&task, &model_changes, filtered_messages);
        let mut settings = state.db.get_settings().unwrap_or_default();
        if super::turbo::is_unattended(&state.db, &task) {
            settings.skip_permission_prompts();
        }
        let project = task
            .project_id
            .as_deref()
            .and_then(|pid| state.db.get_project(pid).ok().flatten());
        let is_repoless = task
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none();
        let workspace_override = task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| is_repoless.then(|| resolve_task_workspace(&state, &task, &settings)));
        let mut context_block = turn_context_block(&state, &task);
        let readonly_companions = if task.node_id.is_none() {
            prepare_readonly_companion_worktrees(&state.db.worktrees_dir, &task, project.as_ref())
                .await
        } else {
            Vec::new()
        };
        let extra_dirs: Vec<String> = readonly_companions
            .iter()
            .map(|c| c.path.to_string_lossy().to_string())
            .collect();
        if let Some(ro_note) =
            crate::worker::server::format_readonly_repos_context_note(&readonly_companions)
        {
            if !context_block.trim().is_empty() {
                context_block.push_str("\n\n");
            }
            context_block.push_str(&ro_note);
        }

        let (acp_tx, mut acp_rx) = mpsc::channel::<AcpStreamEvent>(128);
        let turn_handle = if let Some(run) = reattached {
            let st = state.clone();
            let t = task.clone();
            tokio::spawn(async move {
                st.workers
                    .follow_reattached_turn(st.clone(), t, run, acp_tx, cancel_rx)
                    .await
            })
        } else if let Some(remote_node_id) = task.node_id.clone() {
            let st = state.clone();
            let t = task.clone();
            let rid = run_id.clone();
            let prompt_for_remote = effective_prompt.clone();
            tokio::spawn(async move {
                st.workers
                    .execute_remote_turn(
                        st.clone(),
                        t,
                        rid,
                        remote_node_id,
                        prompt_for_remote,
                        context_block,
                        acp_tx,
                        cancel_rx,
                    )
                    .await
            })
        } else {
            let (env_overrides, missing_note) = Box::pin(vault_cards::resolve_turn_secrets(
                &state,
                &task,
                project.as_ref(),
            ))
            .await;
            if let Some(note) = &missing_note {
                context_block.push_str("\n\n");
                context_block.push_str(note);
            }
            let turn_req = AcpTurnRequest {
                chat_id: task.id.clone(),
                agent_id: task.agent_id.clone(),
                model: Some(task.model.clone()),
                project,
                workspace_override,
                branch: task.branch.clone(),
                extra_dirs,
                history,
                context_block,
                settings,
                attachments_dir: state.db.attachments_dir.clone(),
                env_overrides,
            };
            let retarget = {
                let (state, task_id) = (state.clone(), task.id.clone());
                move || async move {
                    let mut next = retarget_thread(&state, &task_id).await?;
                    if let Some(note) = missing_note {
                        next.context_block.push_str("\n\n");
                        next.context_block.push_str(&note);
                    }
                    Some(next)
                }
            };
            let st = state.clone();
            tokio::spawn(async move {
                fallback::run_turn_with_fallback(st, turn_req, acp_tx, cancel_rx, retarget)
                    .await
                    .result
            })
        };

        let mut accumulated = String::new();
        let mut thoughts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut stream_err: Option<String> = None;
        let mut last_activity = String::from("Starting…");
        let mut last_progress_emit = Instant::now() - PROGRESS_THROTTLE;
        let mut steps = store::get_task(&state.db, &task.id)
            .ok()
            .flatten()
            .map_or_else(|| task.steps.clone(), |current| current.steps);

        while let Some(ev) = acp_rx.recv().await {
            match ev {
                AcpStreamEvent::Delta(text) => {
                    accumulated.push_str(&text);
                    if last_progress_emit.elapsed() >= PROGRESS_THROTTLE {
                        last_progress_emit = Instant::now();
                        state
                            .orchestrator
                            .update_live_transcript(
                                &task.id,
                                last_activity.clone(),
                                accumulated.clone(),
                                thoughts.clone(),
                                tool_calls.clone(),
                            )
                            .await;
                        state.orchestrator.publish_event(
                            &state,
                            OrchEvent::TaskProgress {
                                task_id: task.id.clone(),
                                activity: last_activity.clone(),
                                tool_call: None,
                                delta_preview: Some(tail_preview(&accumulated, DELTA_PREVIEW_CHARS)),
                            },
                        );
                    }
                }
                AcpStreamEvent::Thought(text) => {
                    thoughts.push(text.clone());
                    let short = compact_single_line(&text, 120);
                    if !short.is_empty() {
                        last_activity = short.clone();
                    }
                    if last_progress_emit.elapsed() >= PROGRESS_THROTTLE {
                        last_progress_emit = Instant::now();
                        state
                            .orchestrator
                            .update_live_transcript(
                                &task.id,
                                last_activity.clone(),
                                accumulated.clone(),
                                thoughts.clone(),
                                tool_calls.clone(),
                            )
                            .await;
                        state.orchestrator.publish_event(
                            &state,
                            OrchEvent::TaskProgress {
                                task_id: task.id.clone(),
                                activity: last_activity.clone(),
                                tool_call: None,
                                delta_preview: if accumulated.is_empty() {
                                    None
                                } else {
                                    Some(tail_preview(&accumulated, DELTA_PREVIEW_CHARS))
                                },
                            },
                        );
                    }
                }
                AcpStreamEvent::ToolCall(tc) => {
                    super::decision_chat::upsert_tool_call(&mut tool_calls, tc.clone());
                    let act = super::decision_chat::merged_tool_activity(&tool_calls, &tc.id)
                        .unwrap_or_default();
                    last_activity = act.clone();
                    if changed_files(&tool_calls, &tc.id) {
                        record_files_changed(&state, &task.id);
                    }
                    last_progress_emit = Instant::now();
                    state
                        .orchestrator
                        .update_live_transcript(
                            &task.id,
                            last_activity.clone(),
                            accumulated.clone(),
                            thoughts.clone(),
                            tool_calls.clone(),
                        )
                        .await;
                    if state.orchestrator.is_task_busy(&task.id).await {
                        let _ = store::update_task(
                            &state.db,
                            &task.id,
                            UpdateOrchTaskParams {
                                current_activity: Some(Some(act.clone())),
                                ..Default::default()
                            },
                        );
                    }
                    let merged_tc = tool_calls
                        .iter()
                        .find(|item| item.id == tc.id)
                        .cloned()
                        .map(|mut item| {
                            item.output = None;
                            item
                        })
                        .unwrap_or(tc);
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::TaskProgress {
                            task_id: task.id.clone(),
                            activity: act,
                            tool_call: Some(merged_tc),
                            delta_preview: if accumulated.is_empty() {
                                None
                            } else {
                                Some(tail_preview(&accumulated, DELTA_PREVIEW_CHARS))
                            },
                        },
                    );
                }
                AcpStreamEvent::Error(err) => {
                    stream_err = Some(err);
                }
                AcpStreamEvent::Plan(entries) => {
                    let merged = merge_steps(
                        &steps,
                        &entries,
                        &store::now_rfc3339(),
                        step_anchor_id.as_deref(),
                    );
                    if merged != steps {
                        match store::update_task_steps(&state.db, &task.id, &merged) {
                            Ok(()) => {
                                steps = merged.clone();
                                state.orchestrator.publish_event(
                                    &state,
                                    OrchEvent::TaskSteps {
                                        task_id: task.id.clone(),
                                        steps: merged,
                                    },
                                );
                            }
                            Err(e) => {
                                eprintln!("[orchestrator] cannot save the steps of {}: {e}", task.id)
                            }
                        }
                    }
                }
                AcpStreamEvent::Usage(_) => {}
            }
        }

        let has_assistant_payload = !accumulated.trim_end().is_empty()
            || !thoughts.is_empty()
            || !tool_calls.is_empty();
        let pause_resume_prompt = build_pause_resume_prompt(&tool_calls);
        let mut unsaved = Some((thoughts, tool_calls));
        let mut saved_assistant_message_id: Option<String> = None;
        // why: bringing the branch home can take minutes, and the reply must survive a crash in it.
        if let Some(remote_run_id) = remote_run_id.as_deref() {
            if let Some((thoughts, tool_calls)) = unsaved.take().filter(|_| has_assistant_payload) {
                if state.orchestrator.is_current_run(&task.id, &run_id).await {
                    let saved = store::add_remote_reply(
                        &state.db,
                        &task.id,
                        remote_run_id,
                        accumulated.trim_end(),
                        thoughts,
                        tool_calls,
                    );
                    match saved {
                        Ok(msg) => {
                            saved_assistant_message_id = Some(msg.id);
                            show_saved_reply(&state, &task.id).await;
                        }
                        Err(e) => {
                            eprintln!("[orchestrator] cannot save the reply of {}: {e}", task.id);
                            state.workers.leave_result_with_worker(remote_run_id);
                        }
                    }
                }
            }
        }

        let outcome = turn_handle.await;
        stream_err = resolve_turn_join_error(outcome, stream_err);

        let dirty_readonly =
            crate::worker::server::check_and_reset_readonly_worktrees(&readonly_companions).await;
        let dirty_readonly_note =
            crate::worker::server::format_dirty_readonly_note(&dirty_readonly);
        if let Some(ref note) = dirty_readonly_note {
            if !accumulated.trim().is_empty() {
                accumulated.push_str("\n\n");
            }
            accumulated.push_str(note);
        }

        let final_content = accumulated.trim_end().to_string();
        let has_assistant_payload = has_assistant_payload || !final_content.is_empty();
        // Saved before the task is released so a waiting follow-up lands after it in the thread.
        if let Some((thoughts, tool_calls)) = unsaved.filter(|_| has_assistant_payload) {
            if state.orchestrator.is_current_run(&task.id, &run_id).await {
                if let Ok(msg) = store::add_task_message(
                    &state.db,
                    &task.id,
                    "assistant",
                    &final_content,
                    thoughts,
                    tool_calls,
                ) {
                    saved_assistant_message_id = Some(msg.id);
                }
            }
        }
        if let Some(ref note) = dirty_readonly_note {
            if let Ok(Some(current)) = store::get_task(&state.db, &task.id) {
                if !current.latest_summary.trim().is_empty()
                    && !current.latest_summary.contains(note.as_str())
                {
                    let updated_summary = format!("{}\n\n{note}", current.latest_summary.trim_end());
                    if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            latest_summary: Some(updated_summary),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                    }
                }
            }
        }

        let handed_back = state.orchestrator.has_turn_handed_back(&task.id).await;
        let compute_pause_reason = state
            .orchestrator
            .compute_pause_reason(&task.id, &run_id)
            .await;
        let finish_outcome = state.orchestrator.finish_active_task(&task.id, &run_id).await;
        run_guard.disarmed = true;
        state.compute.notify_change();
        if matches!(
            finish_outcome,
            FinishTaskOutcome::NotActive | FinishTaskOutcome::Superseded
        ) {
            return;
        }

        if finish_outcome == FinishTaskOutcome::ComputePaused {
            let leftovers = state.acp_manager.snapshot_chat_processes(&task.id).await;
            state
                .acp_manager
                .terminate_chat_processes(&task.id, leftovers)
                .await;
            if state.orchestrator.is_task_active(&task.id).await
                || state.orchestrator.is_merge_active(&task.id).await
            {
                state.compute.notify_change();
                return;
            }
            if let Ok(Some(current)) = store::get_task(&state.db, &task.id) {
                if matches!(
                    current.status,
                    OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
                ) {
                    let reason = format!(
                        "Paused for compute: {}",
                        compute_pause_reason.unwrap_or_else(|| "High compute load".to_string())
                    );
                    let _ = store::hold_prompt(&state.db, &task.id, &pause_resume_prompt);
                    let _ = store::set_queue_reason(&state.db, &task.id, Some(&reason));
                    if let Ok(updated) = store::transition_task(
                        &state.db,
                        &task.id,
                        &[OrchTaskStatus::Running, OrchTaskStatus::NeedsApproval],
                        OrchTaskStatus::Queued,
                        UpdateOrchTaskParams {
                            current_activity: Some(None),
                            compute_paused_at: Some(Some(store::now_rfc3339())),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                    }
                }
            }
            state.compute.notify_change();
            return;
        }

        if finish_outcome == FinishTaskOutcome::DevReload {
            let activity = (!handed_back).then(|| "Reloading backend…".to_string());
            if let Ok(Some(updated)) = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    current_activity: Some(activity),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
            }
            return;
        }

        // A follow-up or merge that started since the release owns the task row now.
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            return;
        }

        if let Err(e) = store::clear_auto_resume(&state.db, &task.id) {
            eprintln!("[orchestrator] failed to clear auto-resume of {}: {e}", task.id);
        }

        if let Some(err) = stream_err {
            let current = store::get_task(&state.db, &task.id).ok().flatten();
            if current.as_ref().is_some_and(|t| t.status == OrchTaskStatus::Cancelled) {
                return;
            }
            if let Some(explanation) =
                roger_runtime::engine_errors::parse_safeguard_blocked_error(&err)
            {
                let block_task = current.as_ref().unwrap_or(&task);
                match super::safeguard::handle_safeguard_block(
                    &state,
                    block_task,
                    sent_message.as_ref(),
                    saved_assistant_message_id.as_deref(),
                    explanation.as_deref(),
                )
                .await
                {
                    Ok(()) => return,
                    Err(card_err) => {
                        eprintln!(
                            "[orchestrator] failed to open safeguard card for {}: {card_err}",
                            task.id
                        );
                    }
                }
            }
            if let Some(pause_reason) = super::nodes::parse_worker_paused_for_load_error(&err) {
                if state.orchestrator.is_task_active(&task.id).await {
                    return;
                }
                if current.as_ref().is_some_and(|t| {
                    matches!(
                        t.status,
                        OrchTaskStatus::Running
                            | OrchTaskStatus::NeedsApproval
                            | OrchTaskStatus::Testing
                    )
                }) {
                    let _ = store::hold_prompt(&state.db, &task.id, &pause_resume_prompt);
                    let _ = store::set_queue_reason(&state.db, &task.id, Some(pause_reason));
                    if let Ok(updated) = store::transition_task(
                        &state.db,
                        &task.id,
                        &[
                            OrchTaskStatus::Running,
                            OrchTaskStatus::NeedsApproval,
                            OrchTaskStatus::Testing,
                        ],
                        OrchTaskStatus::Queued,
                        UpdateOrchTaskParams {
                            current_activity: Some(None),
                            error: Some(None),
                            compute_paused_at: Some(Some(store::now_rfc3339())),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                    }
                    state.compute.notify_change();
                }
                return;
            }
            let signed_out = !has_assistant_payload
                && model_changes::is_signed_out_error(&state, &task.agent_id, &err)
                && model_changes::is_pinned(&state.db, &task.id).unwrap_or(false);
            if let Some(message) = sent_message.filter(|_| signed_out) {
                let held = fallback::mark_signed_out(&state.db, &task.agent_id)
                    .and_then(|()| {
                        model_changes::hold(
                            &state,
                            &task.id,
                            &message.content,
                            message.attachments,
                            &err,
                        )
                    })
                    .and_then(|_| store::delete_task_message(&state.db, &message.id));
                match held {
                    Ok(()) => return,
                    Err(e) => eprintln!("[orchestrator] cannot hold {}: {e}", task.id),
                }
            }
            if super::nodes::is_worker_awaited_error(&err) {
                if let (Some(current), Some(node_id)) = (current.as_ref(), task.node_id.as_deref()) {
                    if matches!(
                        current.status,
                        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
                    ) {
                        wait_for_worker(&state, current, node_id);
                        state.compute.notify_change();
                    }
                }
                return;
            }
            if super::nodes::is_worker_offline_error(&err) {
                if state.orchestrator.is_task_active(&task.id).await {
                    return;
                }
                // why: a cut off writer has no saved session, so it needs its whole job again.
                let held = if build_teams::is_writer(&task) {
                    format!("{COMPUTE_PAUSE_RESUME_PROMPT}\n\nYour job:\n{}", task.goal)
                } else {
                    COMPUTE_PAUSE_RESUME_PROMPT.to_string()
                };
                let _ = store::hold_prompt(&state.db, &task.id, &held);
                let _ = store::set_queue_reason(&state.db, &task.id, Some("Worker offline"));
                if let Ok(updated) = store::transition_task(
                    &state.db,
                    &task.id,
                    &[
                        OrchTaskStatus::Running,
                        OrchTaskStatus::NeedsApproval,
                        OrchTaskStatus::Testing,
                    ],
                    OrchTaskStatus::Queued,
                    UpdateOrchTaskParams {
                        current_activity: Some(None),
                        error: Some(None),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                }
                return;
            }
            // why: Its sub-threads' results must still reach the user.
            match subthreads::rest_parent(&state, &task.id, Some(&err)).await {
                Ok(Some(_)) => return,
                Ok(None) => {}
                Err(e) => eprintln!("[orchestrator] failed to rest {}: {e}", task.id),
            }
            state.orchestrator.clear_queued_merge_state(&task.id).await;
            if state.orchestrator.is_task_active(&task.id).await {
                return;
            }
            let stopped_loop_state = current.as_ref().filter(|t| t.has_active_loop()).map(|t| {
                let mut st = t
                    .loop_state
                    .clone()
                    .unwrap_or_else(OrchLoopState::initial_running);
                st.phase = LoopPhase::Stopped;
                st.stop_reason = Some(LoopStopReason::TurnError);
                st.stop_after_current = false;
                Some(st)
            });
            if let Ok(updated) = store::transition_task(
                &state.db,
                &task.id,
                &[
                    OrchTaskStatus::Running,
                    OrchTaskStatus::NeedsApproval,
                    OrchTaskStatus::Testing,
                ],
                OrchTaskStatus::Failed,
                UpdateOrchTaskParams {
                    current_activity: Some(None),
                    error: Some(Some(err.clone())),
                    merge_queued: Some(false),
                    merge_queued_strategy: Some(None),
                    loop_state: stopped_loop_state,
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::TaskFailed {
                        task_id: updated.id,
                        title: updated.title,
                        error: err,
                    },
                );
            }
            return;
        }

        let fresh = store::get_task(&state.db, &task.id).ok().flatten();
        let Some(fresh_task) = fresh else {
            return;
        };

        // CRITICAL: If the worker finished normally without explicitly calling `task_complete`
        // or `task_request_decision`, settle it and publish `TaskTurnFinished` so the
        // Orchestrator ALWAYS wakes up and reports back.
        if matches!(
            fresh_task.status,
            OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
        ) {
            // A hand-over that went through an approval gate keeps the summary it reported.
            let summary = if handed_back && !fresh_task.latest_summary.trim().is_empty() {
                fresh_task.latest_summary.clone()
            } else if !final_content.trim().is_empty() {
                compact_outcome_fallback(&final_content, OUTCOME_FALLBACK_MAX_CHARS)
            } else if !fresh_task.latest_summary.trim().is_empty() {
                fresh_task.latest_summary.clone()
            } else {
                "Task turn finished".to_string()
            };
            let updated_for_drain = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    latest_summary: Some(summary),
                    ..Default::default()
                },
            );
            if fresh_task.has_active_loop()
                && !fresh_task.is_blocked()
                && (fresh_task.unfinished_subthreads == 0 || fresh_task.waits_held)
            {
                match super::loop_runner::handle_turn_finished(
                    &state,
                    &task.id,
                    &final_content,
                    false,
                )
                .await
                {
                    Ok(true) => return,
                    Ok(false) => {}
                    Err(e) => eprintln!("[orchestrator] loop hook failed for {}: {e}", task.id),
                }
            }
            if !fresh_task.is_blocked()
                && (fresh_task.unfinished_subthreads == 0 || fresh_task.waits_held)
                && updated_for_drain.is_ok()
            {
                match drain_queued_messages(state.clone(), task.id.clone()).await {
                    Ok(Some(_)) => return,
                    Ok(None) => {}
                    Err(e) => eprintln!(
                        "[orchestrator] failed to drain queued messages for {}: {e}",
                        task.id
                    ),
                }
            }
            if let Ok(Some(ref updated)) = updated_for_drain {
                if super::base_sync::sync_after_turn(&state, updated).await {
                    return;
                }
            }
            let settled = match updated_for_drain {
                Ok(Some(updated)) => {
                    let finished = OrchEvent::TaskTurnFinished {
                        task_id: updated.id.clone(),
                        title: updated.title,
                        summary: updated.latest_summary,
                        assistant_message: final_content,
                    };
                    super::settle::settle_finished_task(&state, &task.id, Some(finished)).await
                }
                other => other,
            };
            if let Err(e) = settled {
                eprintln!("[orchestrator] failed to settle {}: {e}", task.id);
            }
        } else {
            let mut latest_task = fresh_task;
            // Shell commands change files without an edit tool call.
            if latest_task.work_stage == "research"
                && super::settle::has_unmerged_changes(&state, &latest_task).await
            {
                if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
                    latest_task = updated;
                }
            }
            let clear_unsafe_queue = latest_task.merge_queued
                && !matches!(
                    latest_task.status,
                    OrchTaskStatus::Completed
                        | OrchTaskStatus::Testing
                        | OrchTaskStatus::ReadyToShip
                        | OrchTaskStatus::Shipping
                );
            // `TaskProgress` events after the hand-back still set a live activity in the UI.
            if handed_back || latest_task.current_activity.is_some() || clear_unsafe_queue {
                if clear_unsafe_queue {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                }
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        current_activity: Some(None),
                        merge_queued: if clear_unsafe_queue { Some(false) } else { None },
                        merge_queued_strategy: if clear_unsafe_queue {
                            Some(None)
                        } else {
                            None
                        },
                        ..Default::default()
                    },
                ) {
                    latest_task = updated.clone();
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                }
            }
            let should_run_loop_hook = latest_task.has_active_loop()
                && !latest_task.is_blocked()
                && !latest_task.is_waiting_on_subthreads()
                && (matches!(
                    latest_task.status,
                    OrchTaskStatus::Testing | OrchTaskStatus::Completed
                ) || latest_task
                    .loop_state
                    .as_ref()
                    .is_some_and(|s| s.phase == LoopPhase::WaitingRetry));
            if should_run_loop_hook {
                let called_complete = matches!(
                    latest_task.status,
                    OrchTaskStatus::Testing | OrchTaskStatus::Completed
                );
                match super::loop_runner::handle_turn_finished(
                    &state,
                    &task.id,
                    &final_content,
                    called_complete,
                )
                .await
                {
                    Ok(true) => return,
                    Ok(false) => {
                        if let Ok(Some(refreshed)) = store::get_task(&state.db, &task.id) {
                            latest_task = refreshed;
                        }
                    }
                    Err(e) => eprintln!("[orchestrator] loop hook failed for {}: {e}", task.id),
                }
            }
            if matches!(
                latest_task.status,
                OrchTaskStatus::Testing | OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
            ) && !latest_task.is_blocked()
                && !latest_task.is_waiting_on_subthreads()
            {
                match drain_queued_messages(state.clone(), task.id.clone()).await {
                    Ok(Some(_)) => return,
                    Ok(None) => {}
                    Err(e) => eprintln!(
                        "[orchestrator] failed to drain queued messages for {}: {e}",
                        task.id
                    ),
                }
            }
            if super::base_sync::sync_after_turn(&state, &latest_task).await {
                return;
            }
            // The final checks are over: ship a queued merge, or leave the work for the user.
            if latest_task.status == OrchTaskStatus::Testing
                || latest_task.merge_queued
                || latest_task.conflict_resolution.is_some()
            {
                if let Err(e) =
                    super::settle::settle_finished_task(&state, &task.id, None).await
                {
                    eprintln!("[orchestrator] failed to settle {}: {e}", task.id);
                }
            }
        }
    });
    if let Some(run_id) = accepted_run_id {
        tokio::spawn(async move {
            match pipeline.await {
                Ok(()) => workers.accept_saved_result(&hub, &task_id, &run_id).await,
                Err(e) => {
                    eprintln!("[orchestrator] the turn of {task_id} broke off: {e}");
                    workers.leave_result_with_worker(&run_id);
                }
            }
        });
    }
}
