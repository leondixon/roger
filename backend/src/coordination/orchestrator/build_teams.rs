use super::runner::{continue_task_turn, ensure_task_worktree};
use super::store;
use super::subthreads::{self, SubthreadSpec};
use super::types::{compact_single_line, OrchTask, OrchTaskStatus};
use super::waits::{self, WaitRule::Finished};
use crate::db::Database;
use crate::http::AppState;
use crate::runtime::acp_manager::format_agy_subagent_model_name;
use crate::runtime::build_team::BuildTeam;
use crate::workspace::git_diff;
use serde::Deserialize;
use std::path::Path;

pub const MAX_WRITERS: usize = 4;
pub const WRITERS_WORKING: &str =
    "This thread's writers are still working. It carries on by itself when they finish.";
const WRITER_CLASS: &str = "writer";
const SUMMARY_CHARS: usize = 1_200;

#[derive(Debug, Deserialize)]
pub struct Slice {
    pub title: String,
    pub prompt: String,
}

pub fn is_writer(task: &OrchTask) -> bool {
    task.parent_task_id.is_some() && task.task_class.as_deref() == Some(WRITER_CLASS)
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
        format!("{writer} writers write the code. Your engine cannot run {writer}, so Roger runs each writer in its own thread: start them with `task_run_writers`, and never use your own sub-agents to write code.")
    } else if claude {
        format!("{writer} builders write the code: start them with your `Agent` tool using `subagent_type: \"builder\"`.")
    } else {
        let name = format_agy_subagent_model_name(&team.writer);
        format!("{writer} writers write the code: start them with your native `invoke_subagent` tool using `Model: \"{name}\"`, `TypeName: \"self\"`, `Role: \"writer\"` and `Workspace: \"inherit\"`. They must work in this same workspace, not a branch workspace. Tell each one not to commit, start other agents, or call the `roger-task-worker` tools, which act as you.")
    };
    let start = if mixed {
        " Commit your own changes first, then call `task_run_writers` once with one item (`title`, `prompt`) per slice."
    } else {
        ""
    };
    let size = if mixed {
        format!("use one writer for work in a single area. For independent areas, one item per area, at most {MAX_WRITERS}. Two writers must never edit the same file; put overlapping or dependent slices in a later round.")
    } else {
        format!("use one {noun} for work in a single area. For independent areas, start one {noun} per area in parallel, at most {MAX_WRITERS} at once. Two {noun}s must never edit the same file; run overlapping or dependent slices in sequence.")
    };
    let wait = if mixed {
        "END YOUR TURN right after `task_run_writers`. Roger resumes you when all writers have finished, with their branches already merged into your branch, or a note on any that conflicted, which you must merge yourself.".to_string()
    } else {
        format!("never end your turn or call `task_complete` while a {noun} is running.")
    };
    let fix = if mixed {
        "Send larger ones as another `task_run_writers` round".to_string()
    } else if claude {
        "Send larger ones back to the same builder with `SendMessage`".to_string()
    } else {
        "Send larger ones back to the same writer with `send_message`".to_string()
    };
    let explore = if mixed {
        if claude {
            "For read-only research, you may still route `Explore` or `Plan` agents to a lighter model. ".to_string()
        } else {
            "For read-only research, you may still route `TypeName: \"research\"` subagents to any lighter model. ".to_string()
        }
    } else if claude {
        let writer_lower = writer.to_ascii_lowercase();
        if matches!(writer_lower.as_str(), "haiku" | "sonnet") {
            format!(
                "For read-only research, you may route built-in `Explore` or `Plan` agents to a lighter model (such as `{writer_lower}`), which otherwise run on {lead}. "
            )
        } else {
            format!(
                "For read-only research, you may route built-in `Explore` or `Plan` agents to a lighter model (such as `sonnet` or `haiku`) instead of running them on {lead}. "
            )
        }
    } else {
        "For read-only research, you may route `TypeName: \"research\"` subagents to any lighter model you prefer. ".to_string()
    };

    Some(format!(
        "{heading}
You lead this build and audit it. {how}
1. **Split:** turn the approved plan into slices. Give each {noun} the files it owns, the exact requirements, the relevant findings you already have, and the checks to run. It sees only your prompt.{start}
2. **Size:** {size}
3. **Wait:** {wait}
4. **Audit:** read the full diff yourself against the approved plan. Look for bugs, regressions, missed requirements, and changes outside scope. Run the project's lint and relevant tests yourself; do not rely on a {noun}'s report.
5. **Fix:** make only tiny corrections yourself. {fix}, at most twice, then finish that part yourself.
6. **Finish:** say in the `task_complete` summary what the audit found and which checks passed.
{explore}If a follow-up needs only a tiny edit or an answer, do it directly without a {noun}."
    ))
}

pub fn writer_context(lead_title: &str) -> String {
    format!(
        "### Writer\nYou are a writer on a build led by “{lead_title}”. Edit only the files you were assigned; other writers may be working at the same time on their own branches. If something is needed elsewhere, report it instead of changing it. Follow the repository's own conventions and instructions, run the checks you were given, and commit the files that belong to your slice.\nDo not show a Plan Card, and use `task_request_decision` (`kind: \"decision\"`) only when you are truly blocked. Do not spawn agents or threads. Finish with `task_complete`: its `summary` says which files changed, the checks you ran with their results, and anything unfinished."
    )
}

pub fn lead_context(db: &Database, writers: &[OrchTask]) -> Result<String, String> {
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
    let team = BuildTeam::parse(&parent.model)
        .filter(BuildTeam::is_mixed)
        .ok_or_else(|| {
            "`task_run_writers` is only for a build whose lead and writer run on different engines. Start writers with your own sub-agent tool instead.".to_string()
        })?;
    let open = subthreads::open_subthreads(&state.db, parent_id)?;
    if open.iter().any(|t| !is_writer(t)) {
        return Err("This thread has open sub-threads. Writers can start once those are closed.".to_string());
    }
    if !open.is_empty() || subthreads::is_waiting(&state.db, parent_id)? {
        return Err("Your writers are still working. End your turn now: you are resumed when all of them have finished.".to_string());
    }
    if slices.is_empty() || slices.len() > MAX_WRITERS {
        return Err(format!("'items' must have 1 to {MAX_WRITERS} entries"));
    }
    if slices
        .iter()
        .any(|s| s.title.trim().is_empty() || s.prompt.trim().is_empty())
    {
        return Err("Every item needs a 'title' and a 'prompt'".to_string());
    }
    let worktree = parent.worktree_path.as_deref().map(Path::new).filter(|d| d.is_dir());
    if let Some(dir) = worktree {
        if git_diff::worktree_has_uncommitted_files(dir).await? {
            return Err("Commit your changes first, writers start from your branch".to_string());
        }
    }
    let specs = slices
        .into_iter()
        .map(|slice| SubthreadSpec {
            title: slice.title,
            goal: slice.prompt.clone(),
            prompt: slice.prompt,
            agent_id: team.writer_agent().to_string(),
            model: team.writer.clone(),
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
    if still_working(&state.db, parent_id)?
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
    waits::remove_waits(&state.db, parent_id, None, Finished)?;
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
    let writers: Vec<OrchTask> = store::list_subthreads(&state.db, &parent.id)?
        .into_iter()
        .filter(|t| is_writer(t) && t.acknowledged_at.is_none())
        .filter(|t| open.iter().any(|w| w.waits_for_id == t.id))
        .collect();
    if writers.is_empty() || still_working(&state.db, &parent.id)? {
        return Ok(None);
    }
    let finished: Vec<OrchTask> = writers.iter().filter(|t| succeeded(t)).cloned().collect();
    let mut notes = subthreads::bring_in(state, &parent, &finished, true)
        .await
        .into_iter();
    let report = writers
        .iter()
        .map(|writer| {
            let note = succeeded(writer)
                .then(|| notes.next())
                .flatten()
                .unwrap_or_else(|| unmerged_note(writer));
            describe(writer, &note)
        })
        .collect::<Vec<_>>()
        .join("\n");
    subthreads::mark_closed(&state.db, &writers, true)?;
    let prompt = format!(
        "Your writers have finished:\n\n{report}\n\nRead the full diff against the approved plan and run the project's lint and relevant tests yourself; do not rely on a writer's report. Make only tiny corrections yourself, and merge whatever you need from anything noted as not merged. Send bigger fixes as another `task_run_writers` round (at most twice), or finish with `task_complete`, saying what the audit found and which checks passed."
    );
    Ok(Some(Round {
        parent,
        writers,
        prompt,
    }))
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
            "### Orchestrator (Opus) Build\nYou lead this build and audit it. Sonnet builders write the code: start them with your `Agent` tool using `subagent_type: \"builder\"`.\n",
            "Two builders must never edit the same file",
            "back to the same builder with `SendMessage`, at most twice, then finish that part yourself.",
            "For read-only research, you may route built-in `Explore` or `Plan` agents to a lighter model (such as `sonnet`), which otherwise run on Opus. If a follow-up needs only a tiny edit or an answer, do it directly without a builder.",
        ] {
            assert!(legacy.contains(line), "{line}\n{legacy}");
        }
        assert_eq!(contract("opus-high"), None);
        assert_eq!(contract("gemini-pro-orchestrator-neon"), None);
    }

    #[test]
    fn each_kind_of_team_starts_writers_its_own_way() {
        let claude = contract("orchestrator:fable-high+haiku-low").unwrap();
        assert!(claude.starts_with("### Build Team: Fable + Haiku\n"), "{claude}");
        assert!(claude.contains("`subagent_type: \"builder\"`"));
        assert!(claude.contains("such as `haiku`"));
        assert!(claude.contains("otherwise run on Fable"));

        let heavy_claude = contract("orchestrator:opus-high+opus-medium").unwrap();
        assert!(heavy_claude.contains("such as `sonnet` or `haiku`"));
        assert!(!heavy_claude.contains("such as `opus`"));

        let gemini = contract("orchestrator:gemini-4-neon-high+gemini-helium-high").unwrap();
        assert!(gemini.starts_with("### Build Team: Neon + Helium\n"), "{gemini}");
        for part in [
            "`invoke_subagent`",
            "`Model: \"Gemini Helium (High)\"`",
            "`TypeName: \"self\"`",
            "`Role: \"writer\"`",
            "`Workspace: \"inherit\"`",
            "`send_message`",
            "or call the `roger-task-worker` tools",
            "`TypeName: \"research\"`",
        ] {
            assert!(gemini.contains(part), "{part}\n{gemini}");
        }
        assert!(!gemini.contains("task_run_writers") && !gemini.contains("Explore"));

        let bare_gemini = contract("orchestrator:neon+carbon").unwrap();
        assert!(bare_gemini.contains("`Model: \"Gemini Carbon (High)\"`"), "{bare_gemini}");

        let mixed = contract("orchestrator:opus-high+gemini-helium-high").unwrap();
        assert!(mixed.starts_with("### Build Team: Opus + Helium\n"), "{mixed}");
        assert!(mixed.contains("`task_run_writers`") && mixed.contains("END YOUR TURN"));
        assert!(mixed.contains("never use your own sub-agents"));
        assert!(mixed.contains("`Explore` or `Plan`"));
        assert!(!mixed.contains("while a writer is running") && !mixed.contains("invoke_subagent"));

        let mixed_neon = contract("orchestrator:gemini-4-neon-high+sonnet-high").unwrap();
        assert!(mixed_neon.starts_with("### Build Team: Neon + Sonnet\n"), "{mixed_neon}");
        assert!(mixed_neon.contains("`task_run_writers`"));
        assert!(mixed_neon.contains("`TypeName: \"research\"`"));
    }
}
