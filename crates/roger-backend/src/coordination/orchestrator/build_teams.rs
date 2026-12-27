use super::runner::{continue_task_turn, ensure_task_worktree};
use super::store;
use super::subthreads::{self, SubthreadSpec};
use super::turbo;
use super::types::{compact_single_line, OrchTask, OrchTaskStatus};
use super::waits::{self, WaitRule::Finished};
use crate::db::Database;
use crate::http::AppState;
use crate::runtime::acp_manager::format_agy_subagent_model_name;
use crate::runtime::build_team::{agent_for_model, BuildTeam};
use crate::workspace::git_diff;
use serde::Deserialize;
use std::path::Path;

pub const WRITERS_WORKING: &str =
    "This thread's writers are still working. It carries on by itself when they finish.";
const WRITER_CLASS: &str = "writer";
const SUMMARY_CHARS: usize = 1_200;

#[derive(Debug, Deserialize)]
pub struct Slice {
    pub title: String,
    pub prompt: String,
}

pub(super) fn is_writer_class(class: Option<&str>) -> bool {
    class == Some(WRITER_CLASS)
}

pub fn is_writer(task: &OrchTask) -> bool {
    task.parent_task_id.is_some() && is_writer_class(task.task_class.as_deref())
}

pub fn has_writers(subs: &[OrchTask]) -> bool {
    subs.iter().any(is_writer)
}

fn short_name(model: &str) -> String {
    let lower = model.to_ascii_lowercase();
    [
        "Neon", "Helium", "Carbon", "Hydrogen", "Argon", "Fable", "Opus", "Sonnet", "Haiku",
    ]
    .iter()
    .find(|name| lower.contains(&name.to_ascii_lowercase()))
    .map_or_else(|| model.to_string(), |name| name.to_string())
}

fn engine_kind(agent_id: &str, model: &str) -> &'static str {
    match agent_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-cli" => "claude",
        "agy" => "agy",
        _ => agent_for_model(model).unwrap_or("other"),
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

pub fn parallel_guidance(agent_id: &str, model: &str) -> String {
    if let Some(team_contract) = contract(model) {
        return team_contract;
    }
    let engine = engine_kind(agent_id, model);
    let research = research_rule(engine, model, None);
    let build_how = match engine {
        "claude" => "Start parallel sub-agents with your `Agent` tool (multiple calls in the same turn) in this same folder. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you. Never end your turn or call `task_complete` while a sub-agent is running.",
        "agy" => "Start parallel sub-agents with your native `invoke_subagent` tool using `TypeName: \"self\"` and `Workspace: \"inherit\"` (issue one call per slice in the same turn so they run in parallel). They must work in this same workspace, not a branch workspace. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you. Never end your turn or call `task_complete` while a sub-agent is running.",
        _ => "Start parallel sub-agents with your native sub-agent tool in this same workspace. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you. Never end your turn or call `task_complete` while a sub-agent is running.",
    };
    format!(
        "### Parallel Work
Default to parallel whenever two or more pieces of work do not need each other's results. Work alone only when the job is small or each step depends on the last. A slice is independent when it has its own files and can finish without another slice's result (for example, backend and UI once the data contract between them is agreed).
- **Research & planning:** {research}
- **Plan:** Any plan that splits work lists its slices: what each covers, which files it owns, what must come first, and — if you will swarm (run 2 or more sub-agents in parallel) — state that you are swarming and how many sub-agents you will run.
- **Swarm notice & count:** Run as many parallel sub-agents as the independent slices justify. Before starting work with a swarm (2 or more parallel sub-agents), tell the user you are swarming and how many you are running (in the Plan Card before approval, and in a short note before launching any swarm not already stated in the approved plan).
- **Build:** {build_how} Start one sub-agent per independent slice in parallel; use one agent only when the work cannot be split. Give each sub-agent the files it owns, the exact requirements, relevant findings you already have, and the checks for its slice only. Each file has one owner per round in this shared folder — two sub-agents must never edit the same file at the same time. Shared files (such as types, routes, and lockfiles) belong to you or to one named sub-agent. Settle shared types and interfaces before starting sub-agents, and run overlapping or dependent slices in a later round.
- **Fixes:** Make only tiny corrections yourself; send larger fixes in different files to separate sub-agents in parallel.
- **Checks:** Run independent verification commands (such as lint, UI tests, and backend tests) side by side in parallel as shell commands, with no extra agents. Sub-agents run only the checks for their own slice; you read the full diff, run the full verification suite after they finish, and make the commits."
    )
}

pub fn contract(model: &str) -> Option<String> {
    let team = BuildTeam::parse(model)?;
    let (lead, writer) = (short_name(&team.lead), short_name(&team.writer));
    let heading = if lead == "Opus" && team.writer.eq_ignore_ascii_case("sonnet-high") {
        "### Orchestrator (Opus) Build".to_string()
    } else {
        format!("### Build Team: {lead} + {writer}")
    };
    let claude = team.lead_agent() == "claude";
    let mixed = team.is_mixed();
    let noun = if claude && !mixed { "builder" } else { "writer" };

    let how = if mixed {
        format!("{writer} writers write the code. Your engine cannot run {writer}, so Roger runs each writer in its own thread on its own branch: start them with `task_run_writers`, and never use your own sub-agents to write code.")
    } else if claude {
        format!("{writer} builders write the code: start them in parallel with your `Agent` tool (multiple calls in the same turn) using `subagent_type: \"builder\"`.")
    } else {
        let name = format_agy_subagent_model_name(&team.writer);
        format!("{writer} writers write the code: start them in parallel with your native `invoke_subagent` tool using `Model: \"{name}\"`, `TypeName: \"self\"`, `Role: \"writer\"` and `Workspace: \"inherit\"` (issue one call per slice in the same turn so they run in parallel). They must work in this same workspace, not a branch workspace. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you.")
    };
    let start = if mixed {
        " Commit your own changes first, then call `task_run_writers` once with one item (`title`, `prompt`) per slice."
    } else {
        ""
    };
    let size = if mixed {
        "Start one writer per independent slice in parallel — as many as the slices justify — and use one writer only when the work cannot be split. Before starting a swarm (2 or more writers), tell the user you are swarming and how many writers you are running (in the Plan Card before approval, and in a short note before calling `task_run_writers` if not already stated in the approved plan). Each file has one owner per round — two writers must never edit the same file; shared files (such as types, routes, and lockfiles) belong to you or to one named writer, and overlapping or dependent slices wait for a later round.".to_string()
    } else {
        format!("Start one {noun} per independent slice in parallel — as many as the slices justify — and use one {noun} only when the work cannot be split. Before starting a swarm (2 or more {noun}s), tell the user you are swarming and how many {noun}s you are running (in the Plan Card before approval, and in a short note before starting them if not already stated in the approved plan). Each file has one owner per round in this shared folder — two {noun}s must never edit the same file; shared files (such as types, routes, and lockfiles) belong to you or to one named {noun}, and overlapping or dependent slices wait for the next round.")
    };
    let wait = if mixed {
        "END YOUR TURN right after `task_run_writers`. Roger resumes you when all writers have finished, with their branches already merged into your branch, or a note on any that conflicted, which you must merge yourself.".to_string()
    } else {
        format!("Never end your turn or call `task_complete` while a {noun} is running.")
    };
    let fix = if mixed {
        "Send larger fixes in different files together as parallel items in another `task_run_writers` round (telling the user if swarming and how many writers), at most twice, then finish any remaining part yourself.".to_string()
    } else if claude {
        "Send larger fixes in different files to separate builders in parallel (or back to the same builder with `SendMessage` when fixing its own slice), telling the user before starting if swarming and how many builders, at most twice, then finish any remaining part yourself.".to_string()
    } else {
        "Send larger fixes in different files to separate writers in parallel (or back to the same writer with `send_message` when fixing its own slice), telling the user before starting if swarming and how many writers, at most twice, then finish any remaining part yourself.".to_string()
    };
    let research = research_rule(
        team.lead_agent(),
        &team.lead,
        (!mixed).then_some(writer.as_str()),
    );

    Some(format!(
        "{heading}
You lead this build and audit it. Default to parallel whenever two or more pieces of work do not need each other's results. {how}
1. **Research & planning:** {research}
2. **Plan & split:** A slice is independent when it has its own files and can finish without another slice's result (backend and UI count as two slices once the data contract between them is agreed). Any plan that splits work lists its slices: what each covers, which files it owns, what must come first, and — if swarming (2 or more {noun}s in parallel) — that you are swarming and how many {noun}s you will run. Settle shared types and interfaces first, then give each {noun} the files it owns, the exact requirements, relevant findings you already have, and the checks for its slice only (it sees only your prompt).{start}
3. **Swarm & file safety:** {size}
4. **Wait:** {wait}
5. **Audit & checks:** Read the full diff yourself against the approved plan. Look for bugs, regressions, missed requirements, and changes outside scope. Run independent verification commands (such as lint, UI tests, and backend tests) side by side in parallel as shell commands, with no extra agents; do not rely on a {noun}'s report, because each {noun} only ran checks for its own slice.
6. **Fix:** Make only tiny corrections yourself. {fix}
7. **Finish:** Say in the `task_complete` summary what the audit found and which checks passed.
If a follow-up needs only a tiny edit or an answer, do it directly without a {noun}."
    ))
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

pub async fn run_writers(
    state: &AppState,
    parent_id: &str,
    slices: Vec<Slice>,
) -> Result<Vec<OrchTask>, String> {
    let parent = store::get_task(&state.db, parent_id)?
        .ok_or_else(|| format!("Task '{parent_id}' not found"))?;
    let turbo = parent.is_turbo_lead();
    let team = BuildTeam::parse(&parent.model);
    if !turbo && !team.as_ref().is_some_and(BuildTeam::is_mixed) {
        return Err("`task_run_writers` is only for a build whose lead and writer run on different engines. Start writers with your own sub-agent tool instead.".to_string());
    }
    let open = subthreads::open_subthreads(&state.db, parent_id)?;
    if open.iter().any(|t| !is_writer(t)) {
        return Err("This thread has open sub-threads. Writers can start once those are closed.".to_string());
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
        ensure_task_worktree(state, &parent).await?.unwrap_or(parent)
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
    let (agent_id, model) = match &team {
        Some(team) => (team.writer_agent().to_string(), team.writer.clone()),
        None => (parent.agent_id.clone(), parent.model.clone()),
    };
    let specs = slices
        .into_iter()
        .map(|slice| SubthreadSpec {
            title: slice.title,
            goal: slice.prompt.clone(),
            prompt: slice.prompt,
            agent_id: agent_id.clone(),
            model: model.clone(),
            task_class: Some(WRITER_CLASS.to_string()),
            model_tier: Some("orchestrator_neon".to_string()),
        })
        .collect();
    subthreads::spawn_subthreads(state, parent_id, specs).await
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
    let parent = ensure_task_worktree(state, &parent).await?.unwrap_or(parent);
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

fn succeeded(writer: &OrchTask) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_legacy_team_reads_as_orchestrator_opus() {
        let legacy = contract("opus-orchestrator-high").unwrap();
        assert_eq!(legacy, contract("orchestrator:opus-high+sonnet-high").unwrap());
        for line in [
            "### Orchestrator (Opus) Build\nYou lead this build and audit it. Default to parallel whenever two or more pieces of work do not need each other's results. Sonnet builders write the code: start them in parallel with your `Agent` tool (multiple calls in the same turn) using `subagent_type: \"builder\"`.\n",
            "two builders must never edit the same file",
            "Send larger fixes in different files to separate builders in parallel (or back to the same builder with `SendMessage` when fixing its own slice)",
            "Send separate read-only questions to built-in `Explore` or `Plan` agents in parallel in the same turn, routed to a lighter model (`haiku` or `sonnet`) instead of your main model",
            "Before starting a swarm (2 or more builders), tell the user you are swarming and how many builders you are running",
            "Run independent verification commands (such as lint, UI tests, and backend tests) side by side in parallel as shell commands, with no extra agents",
            "If a follow-up needs only a tiny edit or an answer, do it directly without a builder.",
        ] {
            assert!(legacy.contains(line), "{line}\n{legacy}");
        }
        assert!(!legacy.contains("at most 4"), "{legacy}");
        assert!(!legacy.contains("use one builder for work in a single area"), "{legacy}");
        assert_eq!(contract("opus-high"), None);
        assert_eq!(contract("gemini-pro-orchestrator-neon"), None);
    }

    #[test]
    fn each_kind_of_team_starts_writers_its_own_way() {
        let claude = contract("orchestrator:fable-high+haiku-low").unwrap();
        assert!(claude.starts_with("### Build Team: Fable + Haiku\n"), "{claude}");
        assert!(claude.contains("`subagent_type: \"builder\"`"));
        assert!(claude.contains("routed to a lighter model (`haiku`)"));
        assert!(!claude.contains("at most 4"));

        let heavy_claude = contract("orchestrator:opus-high+opus-medium").unwrap();
        assert!(heavy_claude.contains("routed to a lighter model (`haiku` or `sonnet`)"));
        assert!(!heavy_claude.contains("`opus`"));

        let gemini = contract("orchestrator:gemini-4-neon-high+gemini-helium-high").unwrap();
        assert!(gemini.starts_with("### Build Team: Neon + Helium\n"), "{gemini}");
        for part in [
            "`invoke_subagent`",
            "`Model: \"Gemini Helium (High)\"`",
            "`TypeName: \"self\"`",
            "`Role: \"writer\"`",
            "`Workspace: \"inherit\"`",
            "issue one call per slice in the same turn so they run in parallel",
            "`send_message`",
            "or call the `roger-task-worker` tools",
            "`TypeName: \"research\"`",
            "`Model: \"flash\"` or `\"flash_lite\"`",
            "tell the user you are swarming and how many writers you are running",
        ] {
            assert!(gemini.contains(part), "{part}\n{gemini}");
        }
        assert!(!gemini.contains("task_run_writers") && !gemini.contains("Explore"));
        assert!(!gemini.contains("at most 4"));

        let bare_gemini = contract("orchestrator:neon+carbon").unwrap();
        assert!(bare_gemini.contains("`Model: \"Gemini Carbon (High)\"`"), "{bare_gemini}");

        let mixed = contract("orchestrator:opus-high+gemini-helium-high").unwrap();
        assert!(mixed.starts_with("### Build Team: Opus + Helium\n"), "{mixed}");
        assert!(mixed.contains("`task_run_writers`") && mixed.contains("END YOUR TURN"));
        assert!(mixed.contains("never use your own sub-agents"));
        assert!(mixed.contains("`Explore` or `Plan`"));
        assert!(mixed.contains("tell the user you are swarming and how many writers you are running"));
        assert!(!mixed.contains("while a writer is running") && !mixed.contains("invoke_subagent"));
        assert!(!mixed.contains("at most 4"));

        let mixed_neon = contract("orchestrator:gemini-4-neon-high+sonnet-high").unwrap();
        assert!(mixed_neon.starts_with("### Build Team: Neon + Sonnet\n"), "{mixed_neon}");
        assert!(mixed_neon.contains("`task_run_writers`"));
        assert!(mixed_neon.contains("`TypeName: \"research\"`"));
        assert!(mixed_neon.contains("`Model: \"flash\"` or `\"flash_lite\"`"));
    }

    #[test]
    fn parallel_guidance_covers_single_model_threads_for_every_engine() {
        let claude_opus = parallel_guidance("claude", "opus-high");
        assert!(claude_opus.starts_with("### Parallel Work\n"), "{claude_opus}");
        for part in [
            "Default to parallel whenever two or more pieces of work do not need each other's results",
            "backend and UI once the data contract between them is agreed",
            "built-in `Explore` or `Plan` agents in parallel in the same turn, routed to a lighter model (`haiku` or `sonnet`)",
            "state that you are swarming and how many sub-agents you will run",
            "tell the user you are swarming and how many you are running",
            "Start parallel sub-agents with your `Agent` tool (multiple calls in the same turn)",
            "Each file has one owner per round in this shared folder",
            "send larger fixes in different files to separate sub-agents in parallel",
            "Run independent verification commands (such as lint, UI tests, and backend tests) side by side in parallel as shell commands",
        ] {
            assert!(claude_opus.contains(part), "{part}\n{claude_opus}");
        }
        assert!(!claude_opus.contains("at most 4"));

        let claude_sonnet = parallel_guidance("claude", "sonnet-high");
        assert!(claude_sonnet.contains("routed to a lighter model (`haiku`)"), "{claude_sonnet}");

        let agy = parallel_guidance("agy", "gemini-4-neon-high");
        assert!(agy.starts_with("### Parallel Work\n"), "{agy}");
        for part in [
            "`invoke_subagent` (`TypeName: \"research\"`)",
            "`Model: \"flash\"` or `\"flash_lite\"`",
            "`TypeName: \"self\"` and `Workspace: \"inherit\"`",
            "issue one call per slice in the same turn so they run in parallel",
            "tell the user you are swarming and how many you are running",
        ] {
            assert!(agy.contains(part), "{part}\n{agy}");
        }
        assert!(!agy.contains("Explore") && !agy.contains("task_run_writers"));

        let other = parallel_guidance("cursor", "custom-model");
        assert!(other.starts_with("### Parallel Work\n"), "{other}");
        assert!(other.contains("read-only sub-agents in parallel on a lighter model"));
        assert!(other.contains("native sub-agent tool"));
        assert!(!other.contains("invoke_subagent") && !other.contains("Explore"));

        assert_eq!(
            parallel_guidance("claude", "opus-orchestrator-high"),
            contract("opus-orchestrator-high").unwrap()
        );
    }
}
