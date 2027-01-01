use super::checkout_queue;
use super::clank::{plan, schedule, ClankMode, ClankSlice, ClankSliceSpec, SplitRefusal};
use super::runner::{continue_task_turn, ensure_task_worktree};
use super::store;
use super::subthreads::{self, SubthreadSpec};
use super::turbo;
use super::update_hold::UpdateHold;
use super::types::{compact_single_line, OrchTask, OrchTaskStatus};
use super::waits::{self, WaitRule::Finished};
use crate::state::AppState;
use crate::db::Database;
use crate::workspace::git_diff;
use roger_protocol::{is_plan_high_work_type, RoutingSlot};
use serde::Deserialize;
use std::path::Path;

pub const WRITERS_WORKING: &str =
    "This thread's writers are still working. It carries on by itself when they finish.";
const SUMMARY_CHARS: usize = 1_200;

#[derive(Debug, Default, Deserialize)]
pub struct Slice {
    pub title: String,
    pub prompt: String,
    #[serde(default)]
    pub work_type: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub owns: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub checks: Vec<String>,
}

pub fn is_writer(task: &OrchTask) -> bool {
    task.parent_task_id.is_some() && task.is_writer
}

pub fn has_writers(subs: &[OrchTask]) -> bool {
    subs.iter().any(is_writer)
}

fn engine_kind(agent_id: &str, model: &str) -> &'static str {
    match agent_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-cli" => "claude",
        "agy" => "agy",
        _ => {
            let lower = model.to_ascii_lowercase();
            if lower.contains("claude")
                || lower.contains("opus")
                || lower.contains("sonnet")
                || lower.contains("haiku")
            {
                "claude"
            } else if lower.contains("gemini")
                || lower.contains("neon")
                || lower.contains("helium")
                || lower.contains("carbon")
                || lower.contains("hydrogen")
                || lower.contains("argon")
            {
                "agy"
            } else {
                "other"
            }
        }
    }
}

fn claude_light_model_hint(lead_model: &str, writer_name: Option<&str>) -> &'static str {
    if writer_name.is_some_and(|w| w.eq_ignore_ascii_case("haiku")) {
        return "`haiku`";
    }
    let lower = lead_model.to_ascii_lowercase();
    if lower.contains("haiku") || lower.contains("sonnet") {
        "`haiku`"
    } else {
        "`haiku` or `sonnet`"
    }
}

fn research_rule(engine: &str, lead_model: &str, writer_name: Option<&str>) -> String {
    match engine {
        "claude" => {
            let light = claude_light_model_hint(lead_model, writer_name);
            format!(
                "Send separate read-only questions to built-in `Explore` or `Plan` agents in parallel in the same turn, routed to a lighter model ({light}) instead of your main model; keep a single quick lookup in this thread."
            )
        }
        "agy" => "Send separate read-only questions to `invoke_subagent` (`TypeName: \"research\"`) in parallel by issuing multiple calls in the same turn, routed to a lighter model (such as `Model: \"flash\"` or `\"flash_lite\"`); keep a single quick lookup in this thread.".to_string(),
        _ => "Send separate read-only questions to read-only sub-agents in parallel on a lighter model; keep a single quick lookup in this thread.".to_string(),
    }
}

pub fn parallel_guidance(
    agent_id: &str,
    model: &str,
    work_type: Option<&str>,
    routing_slot: Option<RoutingSlot>,
) -> String {
    let engine = engine_kind(agent_id, model);
    let research = research_rule(engine, model, None);
    let build_how = match engine {
        "claude" => "Start parallel sub-agents with your `Agent` tool (multiple calls in the same turn) in this same folder. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you. Never end your turn or call `task_complete` while a sub-agent is running.",
        "agy" => "Start parallel sub-agents with your native `invoke_subagent` tool using `TypeName: \"self\"` and `Workspace: \"inherit\"` (issue one call per slice in the same turn so they run in parallel). They must work in this same workspace, not a branch workspace. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you. Never end your turn or call `task_complete` while a sub-agent is running.",
        _ => "Start parallel sub-agents with your native sub-agent tool in this same workspace. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you. Never end your turn or call `task_complete` while a sub-agent is running.",
    };
    let mut text = format!(
        "### Parallel Work
Default to parallel whenever two or more pieces of work do not need each other's results. Work alone only when the job is small or each step depends on the last. A slice is independent when it has its own files and can finish without another slice's result (for example, backend and UI once the data contract between them is agreed).
- **Research & planning:** {research}
- **Plan:** Any plan that splits work lists its slices: what each covers, which files it owns, what must come first, and — if you will swarm (run 2 or more sub-agents in parallel) — state that you are swarming and how many sub-agents you will run.
- **Swarm notice & count:** Run as many parallel sub-agents as the independent slices justify. Before starting work with a swarm (2 or more parallel sub-agents), tell the user you are swarming and how many you are running (in the Plan Card before approval, and in a short note before launching any swarm not already stated in the approved plan).
- **Build:** {build_how} Start one sub-agent per independent slice in parallel; use one agent only when the work cannot be split. Give each sub-agent the files it owns, the exact requirements, relevant findings you already have, and the checks for its slice only. Each file has one owner per round in this shared folder — two sub-agents must never edit the same file at the same time. Shared files (such as types, routes, and lockfiles) belong to you or to one named sub-agent. Settle shared types and interfaces before starting sub-agents, and run overlapping or dependent slices in a later round.
- **Fixes:** Make only tiny corrections yourself; send larger fixes in different files to separate sub-agents in parallel.
- **Checks:** Run independent verification commands (such as lint, UI tests, and backend tests) side by side in parallel as shell commands, with no extra agents. Sub-agents run only the checks for their own slice; you read the full diff, run the full verification suite after they finish, and make the commits."
    );
    if is_plan_high_work_type(work_type, routing_slot) {
        text.push_str(
            "\n\n### Plan-High / Execute-Sliced\nThis thread runs on a high-capability planning/integration slot (`hard`/`hardest`). Keep planning, cross-slice integration, and final review here, and delegate independent build slices with `task_run_writers`. Classify each slice individually with its own `work_type` (defaulting to `bounded_feature` -> `medium` or an `easy` work type — never inherit `hard`/`hardest` unless that slice itself genuinely needs it). Commit your changes first, launch all independent slices together, then end your turn until Roger merges them back and resumes you.",
        );
        text.push_str("\n\n");
        text.push_str(super::clank::prompts::lead_contract());
    }
    text
}

pub fn writer_context(lead_title: &str) -> String {
    format!(
        "### Writer\nYou are a writer on a build led by “{lead_title}”. Edit only the files you were assigned; other writers may be working at the same time on their own branches. If something is needed elsewhere, report it instead of changing it. Follow the repository's own conventions and instructions, run the checks you were given, and commit the files that belong to your slice.\nDo not show a Plan Card, and use `task_request_decision` (`kind: \"decision\"`) only when you are truly blocked. Do not spawn agents or threads. Finish with `task_complete`: its `summary` says which files changed, the checks you ran with their results, and anything unfinished."
    )
}

pub fn lead_context(
    db: &Database,
    lead: &OrchTask,
    writers: &[OrchTask],
) -> Result<String, String> {
    if lead.is_turbo_lead() {
        return Ok(format!(
            "### Your Slices\n{}\n\nRoger merges each one into your branch as it finishes and resumes you. Do not wait for them inside your turn, do not do an open slice yourself, and do not call `task_complete` while one is open.",
            subthreads::describe_all(db, writers)?
        ));
    }
    Ok(format!(
        "### Your Writers\n{}\n\nRoger resumes you when all of them have finished, with their branches merged into yours. Do not wait for them inside your turn, do not do their slices yourself, and do not call `task_complete` before then.",
        subthreads::describe_all(db, writers)?
    ))
}

pub enum WritersRun {
    Writers(Vec<OrchTask>),
    Accepted(Vec<ClankSlice>),
    Refused(SplitRefusal),
}

pub async fn run_writers(
    state: &AppState,
    parent_id: &str,
    slices: Vec<Slice>,
) -> Result<Vec<OrchTask>, String> {
    match run_writers_or_clank(state, parent_id, slices).await? {
        WritersRun::Writers(writers) => Ok(writers),
        WritersRun::Accepted(ledger) => ledger
            .iter()
            .filter_map(|slice| slice.task_id.as_deref())
            .filter_map(|id| store::get_task(&state.db, id).transpose())
            .collect(),
        WritersRun::Refused(refusal) => Err(refusal.to_string()),
    }
}

pub(super) fn writer_spec(
    parent: &OrchTask,
    resolved: super::work_types::ResolvedRouting,
    title: String,
    goal: String,
    prompt: String,
) -> SubthreadSpec {
    let custom_parent_agent =
        !matches!(parent.agent_id.as_str(), "claude" | "claude-cli" | "agy");
    let (agent_id, model) = if custom_parent_agent {
        (parent.agent_id.clone(), parent.model.clone())
    } else {
        (resolved.agent_id, resolved.model)
    };
    SubthreadSpec {
        title,
        goal,
        prompt,
        agent_id,
        model,
        work_type: Some(resolved.work_type),
        routing_slot: Some(resolved.slot),
        base_routing_slot: Some(resolved.base_slot),
        slot_escalation_reason: resolved.escalation_reason,
        is_writer: true,
    }
}

fn clank_specs(slices: &[Slice]) -> Result<Vec<ClankSliceSpec>, String> {
    slices
        .iter()
        .map(|slice| {
            let key = slice
                .key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
                .ok_or_else(|| "Every item of a Clank plan needs a 'key'".to_string())?;
            Ok(ClankSliceSpec {
                key: key.to_string(),
                title: slice.title.clone(),
                prompt: slice.prompt.clone(),
                work_type: slice
                    .work_type
                    .clone()
                    .unwrap_or_else(|| "bounded_feature".to_string()),
                owns: slice.owns.clone(),
                depends_on: slice.depends_on.clone(),
                checks: slice.checks.clone(),
            })
        })
        .collect()
}

pub async fn run_writers_or_clank(
    state: &AppState,
    parent_id: &str,
    slices: Vec<Slice>,
) -> Result<WritersRun, String> {
    let parent = store::get_task(&state.db, parent_id)?
        .ok_or_else(|| format!("Task '{parent_id}' not found"))?;
    let clank = slices.iter().any(|s| s.key.is_some());
    if clank && parent.clank_mode == ClankMode::Off {
        return Ok(WritersRun::Refused(SplitRefusal::ClankOff));
    }
    let turbo = parent.is_turbo_lead();
    let plan_high = is_plan_high_work_type(parent.work_type.as_deref(), parent.routing_slot);
    if !turbo && !plan_high {
        return Err("`task_run_writers` is available for Turbo leads and plan-high (`swarm_plan` / `hardest`) threads. Start sub-agents with your own sub-agent tool instead.".to_string());
    }
    let open = subthreads::open_subthreads(&state.db, parent_id)?;
    if open.iter().any(|t| !is_writer(t)) {
        return Err("This thread has open sub-threads. Writers can start once those are closed.".to_string());
    }
    if clank && (!open.is_empty() || subthreads::is_waiting(&state.db, parent_id)?) {
        return Err("Your writers are still working. End your turn now: you are resumed when all of them have finished.".to_string());
    }
    if turbo {
        let room = turbo::MAX_OPEN_SLICES.saturating_sub(open.len());
        if slices.len() > room {
            return Err(format!(
                "At most {} slices can be open at once and {} are. Start {room} now and the rest when some finish.",
                turbo::MAX_OPEN_SLICES,
                open.len()
            ));
        }
    } else if !open.is_empty() || subthreads::is_waiting(&state.db, parent_id)? {
        return Err("Your writers are still working. End your turn now: you are resumed when all of them have finished.".to_string());
    }
    if slices.is_empty() {
        return Err("'items' must have at least 1 entry".to_string());
    }
    if slices
        .iter()
        .any(|s| s.title.trim().is_empty() || s.prompt.trim().is_empty())
    {
        return Err("Every item needs a 'title' and a 'prompt'".to_string());
    }
    let parent = if turbo {
        lead_worktree(state, parent).await?
    } else {
        parent
    };
    let worktree = parent.worktree_path.as_deref().map(Path::new).filter(|d| d.is_dir());
    if turbo && worktree.is_none() {
        return Err("Slices each need their own branch and this thread has none (no git repository, or worktrees are turned off for the project). Do the work yourself.".to_string());
    }
    if let Some(dir) = worktree {
        if git_diff::worktree_has_uncommitted_files(dir).await? {
            return Err("Commit your changes first, writers start from your branch".to_string());
        }
    }
    if clank {
        let specs = clank_specs(&slices)?;
        let slot_of = |work_type: &str| {
            super::work_types::resolve_work_type_routing(
                &state.db,
                Some(work_type),
                false,
                None,
                None,
                None,
                None,
                "bounded_feature",
            )
            .map(|resolved| resolved.slot)
        };
        if let Err(refusal) = plan::validate(&specs, &slot_of) {
            return Ok(WritersRun::Refused(refusal));
        }
        return schedule::submit(state, &parent, specs)
            .await
            .map(WritersRun::Accepted);
    }
    let mut specs = Vec::with_capacity(slices.len());
    for slice in slices {
        let resolved = super::work_types::resolve_work_type_routing(
            &state.db,
            slice.work_type.as_deref(),
            false,
            None,
            None,
            None,
            None,
            "bounded_feature",
        )?;
        let goal = slice.prompt.clone();
        specs.push(writer_spec(&parent, resolved, slice.title, goal, slice.prompt));
    }
    subthreads::spawn_subthreads(state, parent_id, specs)
        .await
        .map(WritersRun::Writers)
}

/// why: slices branch from and merge into a folder here, even when the lead runs on a worker.
async fn lead_worktree(state: &AppState, lead: OrchTask) -> Result<OrchTask, String> {
    if lead.node_id.is_none() {
        return Ok(ensure_task_worktree(state, &lead).await?.unwrap_or(lead));
    }
    subthreads::sync_remote_parent_branch_to_hub(state, &lead).await?;
    let held = lead.worktree_path.as_deref().is_some_and(|p| Path::new(p).is_dir());
    let (Some(project_id), Some(branch), false) =
        (lead.project_id.as_deref(), lead.branch.as_deref(), held)
    else {
        return Ok(lead);
    };
    let Some(project) = state.db.get_project(project_id)?.filter(|p| p.default_use_worktree) else {
        return Ok(lead);
    };
    let repo_id = lead.repo_id.as_deref();
    let folder = git_diff::attach_existing_branch_worktree(
        Path::new(checkout_queue::resolve_task_repo_path(&project, repo_id)),
        &state.db.worktrees_dir,
        checkout_queue::resolve_task_repo_name(&project, repo_id),
        branch,
        Some(&lead.title),
    )
    .await?;
    store::update_task(
        &state.db,
        &lead.id,
        store::UpdateOrchTaskParams {
            worktree_path: Some(Some(folder.path.to_string_lossy().to_string())),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{}' not found", lead.id))
}

struct Round {
    parent: OrchTask,
    writers: Vec<OrchTask>,
    prompt: String,
}

/// why: The waits stay open until the lead's turn has started, so a sweep or a restart retries a
/// round that could not be collected.
pub(super) async fn collect(state: &AppState, parent_id: &str) -> Result<(), String> {
    let Some(parent) = store::get_task(&state.db, parent_id)? else {
        return Ok(());
    };
    // why: collecting merges the writers, and their waits stay open until it has run.
    if state.orchestrator.update_hold() == UpdateHold::Everything {
        let (state, parent_id) = (state.clone(), parent_id.to_string());
        tokio::spawn(async move {
            state.orchestrator.update_hold_released(false).await;
            subthreads::check_soon(&state, &parent_id);
        });
        return Ok(());
    }
    let parent = if parent.is_turbo_lead() {
        lead_worktree(state, parent).await?
    } else {
        ensure_task_worktree(state, &parent).await?.unwrap_or(parent)
    };
    if (!parent.is_turbo_lead() && still_working(&state.db, parent_id)?)
        || !state.orchestrator.try_claim_active_merge(parent_id).await
    {
        return Ok(());
    }
    let merged = merge_writers(state, parent).await;
    state.orchestrator.release_active_merge(parent_id).await;
    let Some(Round { parent, writers, prompt }) = merged? else {
        return Ok(());
    };

    let started =
        continue_task_turn(state.clone(), parent_id.to_string(), prompt, Vec::new()).await;
    if let Err(e) = started {
        subthreads::mark_closed(&state.db, &writers, false)?;
        if !state.orchestrator.is_task_active(parent_id).await {
            waits::set_held(&state.db, parent_id, Finished, true)?;
            let error = format!("The thread could not carry on: {e}");
            subthreads::rest_parent(state, parent_id, Some(&error)).await?;
        }
        return Ok(());
    }
    if parent.is_turbo_lead() {
        for writer in &writers {
            waits::remove_waits(&state.db, parent_id, Some(&writer.id), Finished)?;
        }
    } else {
        waits::remove_waits(&state.db, parent_id, None, Finished)?;
    }
    let closing = writers
        .into_iter()
        .filter(|t| t.status != OrchTaskStatus::Cancelled)
        .collect();
    subthreads::close_subthreads(state, &parent, closing).await
}

async fn merge_writers(state: &AppState, parent: OrchTask) -> Result<Option<Round>, String> {
    let open: Vec<_> = waits::waits_of(&state.db, &parent.id, Finished)?
        .into_iter()
        .filter(|w| w.released_at.is_none())
        .collect();
    if open.is_empty()
        || open.iter().any(|w| w.held)
        || state.orchestrator.is_task_active(&parent.id).await
    {
        return Ok(None);
    }
    let turbo = parent.is_turbo_lead();
    let (writers, running): (Vec<OrchTask>, Vec<OrchTask>) =
        store::list_subthreads(&state.db, &parent.id)?
            .into_iter()
            .filter(|t| is_writer(t) && t.acknowledged_at.is_none())
            .filter(|t| open.iter().any(|w| w.waits_for_id == t.id))
            .partition(|t| !turbo || subthreads::is_finished(t.status));
    if writers.is_empty() || (!turbo && still_working(&state.db, &parent.id)?) {
        return Ok(None);
    }
    let finished: Vec<OrchTask> = writers.iter().filter(|t| succeeded(t)).cloned().collect();
    let mut notes = subthreads::bring_in(state, &parent, &finished, true)
        .await
        .into_iter();
    let mut report = Vec::with_capacity(writers.len());
    for writer in &writers {
        let note = succeeded(writer)
            .then(|| notes.next())
            .flatten()
            .unwrap_or_else(|| unmerged_note(writer));
        if turbo {
            turbo::record_problem(state, writer, &note)?;
        }
        report.push(describe(writer, &note));
    }
    let report = report.join("\n");
    subthreads::mark_closed(&state.db, &writers, true)?;
    if turbo {
        let prompt = turbo_prompt(&report, &running);
        return Ok(Some(Round {
            parent,
            writers,
            prompt,
        }));
    }
    let prompt = format!(
        "Your writers have finished:\n\n{report}\n\nRead the full diff against the approved plan and run independent verification checks (lint, UI tests, backend tests) side by side in parallel as shell commands yourself; do not rely on a writer's report. Make only tiny corrections yourself, and merge whatever you need from anything noted as not merged. Send larger fixes in different files together as parallel items in another `task_run_writers` round (telling the user if swarming and how many writers, at most twice), or finish with `task_complete`, saying what the audit found and which checks passed."
    );
    Ok(Some(Round {
        parent,
        writers,
        prompt,
    }))
}

fn turbo_prompt(report: &str, running: &[OrchTask]) -> String {
    let next = if running.is_empty() {
        "No slices are open. Start any that were waiting on these with `task_run_writers` and end your turn. Otherwise read the full diff, run the project's checks yourself and call `task_complete`, saying which checks passed and naming every slice that failed or was left out.".to_string()
    } else {
        let titles = running
            .iter()
            .map(|t| format!("- {}", t.title))
            .collect::<Vec<_>>()
            .join("\n");
        format!("Still open:\n{titles}\n\nDeal with what came in, start any slice that was waiting on it with `task_run_writers`, then end your turn: you are resumed when more finish. Do not call `task_complete` yet.")
    };
    format!("These slices have finished:\n\n{report}\n\nMerge whatever you need from anything noted as not merged, and restart failed slices if their work is still needed.\n\n{next}")
}

fn still_working(db: &Database, parent_id: &str) -> Result<bool, String> {
    Ok(subthreads::open_subthreads(db, parent_id)?
        .iter()
        .any(|t| !subthreads::is_finished(t.status)))
}

pub(super) fn succeeded(writer: &OrchTask) -> bool {
    matches!(
        writer.status,
        OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
    )
}

fn outcome(writer: &OrchTask) -> &'static str {
    match writer.status {
        OrchTaskStatus::Failed => "failed",
        OrchTaskStatus::Paused => "stopped",
        OrchTaskStatus::Cancelled => "cancelled",
        _ => "finished",
    }
}

fn unmerged_note(writer: &OrchTask) -> String {
    match (&writer.worktree_path, &writer.branch) {
        (Some(dir), Some(branch)) => format!(
            "NOT merged. Its unfinished work is on branch `{branch}` in `{dir}`, some of it possibly uncommitted"
        ),
        (None, Some(branch)) if writer.node_id.is_some() => {
            format!("NOT merged. Its unfinished work is on branch `{branch}`")
        }
        _ => "it worked in this thread's folder, so check what it left there".to_string(),
    }
}

fn describe(writer: &OrchTask, merge_note: &str) -> String {
    let mut lines = vec![format!(
        "- **{}** (task_id: `{}`): {}",
        writer.title,
        writer.id,
        outcome(writer)
    )];
    if let Some(error) = writer.error.as_deref() {
        lines.push(format!("  Error: {}", compact_single_line(error, 300)));
    }
    if !writer.latest_summary.trim().is_empty() {
        lines.push(format!(
            "  Summary: {}",
            compact_single_line(&writer.latest_summary, SUMMARY_CHARS)
        ));
    }
    lines.push(format!("  Merge: {merge_note}"));
    lines.join("\n")
}
