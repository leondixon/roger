use super::{ledger, prompts, ClankSlice, ClankSliceSpec, ClankSliceState, MAX_ATTEMPTS};
use crate::orchestrator::build_teams;
use crate::orchestrator::runner::continue_task_turn;
use crate::orchestrator::settle::has_unmerged_changes;
use crate::orchestrator::store::{self, UpdateOrchTaskParams};
use crate::orchestrator::subthreads;
use crate::orchestrator::types::{compact_single_line, OrchEvent, OrchTask, OrchTaskStatus};
use crate::orchestrator::waits::{self, WaitRule::Finished};
use crate::orchestrator::work_types;
use crate::db::Database;
use crate::state::AppState;
use crate::workspace::git_diff;
use roger_protocol::RoutingSlot;
use std::path::Path;

const ERROR_CHARS: usize = 300;
const CONFLICT_NOTE: &str =
    "Your earlier attempt conflicted with work merged since; redo it on top of the current branch.";

enum Merge {
    Merged(Vec<String>),
    Conflict,
    Deferred(String),
    Failed(String),
}

fn resolve(
    state: &AppState,
    work_type: &str,
    slot: Option<RoutingSlot>,
) -> Result<work_types::ResolvedRouting, String> {
    work_types::resolve_work_type_routing(
        &state.db,
        Some(work_type),
        false,
        None,
        slot,
        None,
        None,
        "bounded_feature",
    )
}

pub async fn submit(
    state: &AppState,
    lead: &OrchTask,
    specs: Vec<ClankSliceSpec>,
) -> Result<Vec<ClankSlice>, String> {
    let mut resolved = Vec::with_capacity(specs.len());
    for mut spec in specs {
        let routing = resolve(state, &spec.work_type, None)?;
        spec.work_type = routing.work_type;
        resolved.push((spec, routing.slot));
    }
    for slice in ledger::list(&state.db, &lead.id)? {
        if slice.state == ClankSliceState::Waiting {
            ledger::move_to(
                &state.db,
                &lead.id,
                &slice.key,
                ClankSliceState::Waiting,
                ClankSliceState::Cancelled,
            )?;
        }
    }
    ledger::insert_plan(&state.db, &lead.id, &resolved)?;
    if let Err(e) = start_waiting(state, lead).await {
        for slice in ledger::list(&state.db, &lead.id)? {
            ledger::move_to(
                &state.db,
                &lead.id,
                &slice.key,
                slice.state,
                ClankSliceState::Cancelled,
            )?;
        }
        return Err(e);
    }
    refresh_activity(state, &lead.id)?;
    ledger::list(&state.db, &lead.id)
}

pub async fn on_slice_finished(state: &AppState, slice_task: &OrchTask) -> Result<(), String> {
    match ledger::get_by_task(&state.db, &slice_task.id)? {
        Some(slice) => advance(state, &slice.lead_task_id).await,
        None => Ok(()),
    }
}

pub fn pending(db: &Database, lead_id: &str) -> Result<bool, String> {
    let slices = ledger::list(db, lead_id)?;
    if slices.is_empty() {
        return Ok(false);
    }
    if slices
        .iter()
        .any(|s| matches!(s.state, ClankSliceState::Running | ClankSliceState::Merging))
        || !ledger::ready(db, lead_id)?.is_empty()
    {
        return Ok(true);
    }
    resume_pending(db, lead_id)
}

fn resume_pending(db: &Database, lead_id: &str) -> Result<bool, String> {
    for wait in waits::waits_of(db, lead_id, Finished)? {
        if ledger::get_by_task(db, &wait.waits_for_id)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn activity_text(db: &Database, lead_id: &str) -> Option<String> {
    let slices = ledger::list(db, lead_id).ok()?;
    if !slices
        .iter()
        .any(|s| matches!(s.state, ClankSliceState::Running | ClankSliceState::Merging))
    {
        return None;
    }
    let merged = slices.iter().filter(|s| s.state == ClankSliceState::Merged).count();
    let running = slices
        .iter()
        .filter(|s| matches!(s.state, ClankSliceState::Running | ClankSliceState::Merging))
        .count();
    Some(format!("Clank: {merged}/{} merged, {running} running", slices.len()))
}

pub async fn sweep(state: &AppState) {
    let leads: Result<Vec<String>, String> = state.db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT lead_task_id FROM orch_clank_slices
                 WHERE state IN ('waiting', 'running', 'merging')",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    });
    let leads = match leads {
        Ok(leads) => leads,
        Err(e) => {
            eprintln!("[orchestrator] could not list Clank leads: {e}");
            return;
        }
    };
    for id in leads {
        if let Err(e) = subthreads::check(state, &id).await {
            eprintln!("[orchestrator] could not advance Clank slices of {id}: {e}");
        }
    }
}

pub async fn advance(state: &AppState, lead_id: &str) -> Result<(), String> {
    let Some(advance_guard) = state.orchestrator.try_claim_clank_advance(lead_id) else {
        return Ok(());
    };
    loop {
        advance_claimed(state, lead_id).await?;
        if !advance_guard.take_dirty_or_release() {
            break;
        }
    }
    drop(advance_guard);
    finish(state, lead_id).await
}

async fn advance_claimed(state: &AppState, lead_id: &str) -> Result<(), String> {
    loop {
        let Some(lead) = store::get_task(&state.db, lead_id)? else {
            return Ok(());
        };
        if lead.status == OrchTaskStatus::Cancelled
            || state.orchestrator.is_task_active(lead_id).await
            || waits::waits_of(&state.db, lead_id, Finished)?
                .iter()
                .any(|w| w.released_at.is_none() && w.held)
        {
            return Ok(());
        }
        let mut progressed = false;
        for slice in ledger::list(&state.db, lead_id)? {
            if !matches!(slice.state, ClankSliceState::Running | ClankSliceState::Merging) {
                continue;
            }
            let writer = match slice.task_id.as_deref() {
                Some(id) => store::get_task(&state.db, id)?,
                None => continue,
            };
            if writer
                .as_ref()
                .is_some_and(|w| !subthreads::is_finished(w.status))
            {
                continue;
            }
            progressed |= settle(state, &lead, slice, writer).await?;
        }
        progressed |= start_waiting(state, &lead).await?;
        if !progressed {
            break;
        }
    }
    Ok(())
}

async fn settle(
    state: &AppState,
    lead: &OrchTask,
    slice: ClankSlice,
    writer: Option<OrchTask>,
) -> Result<bool, String> {
    let Some(writer) = writer else {
        fail(state, lead, slice, None, "its thread was deleted".to_string()).await?;
        return Ok(true);
    };
    if writer.status == OrchTaskStatus::Cancelled {
        hand_back(state, lead, slice, Some(&writer), "its thread was cancelled".to_string()).await?;
        return Ok(true);
    }
    if !build_teams::succeeded(&writer) {
        let error = failure_text(&writer);
        fail(state, lead, slice, Some(&writer), error).await?;
        return Ok(true);
    }
    merge(state, lead, slice, writer).await
}

fn failure_text(writer: &OrchTask) -> String {
    let outcome = match writer.status {
        OrchTaskStatus::Failed => "failed",
        _ => "stopped",
    };
    match writer.error.as_deref().filter(|e| !e.trim().is_empty()) {
        Some(error) => format!("{outcome}: {}", compact_single_line(error, ERROR_CHARS)),
        None => outcome.to_string(),
    }
}

async fn merge(
    state: &AppState,
    lead: &OrchTask,
    mut slice: ClankSlice,
    writer: OrchTask,
) -> Result<bool, String> {
    if slice.state == ClankSliceState::Running {
        ledger::move_to(
            &state.db,
            &lead.id,
            &slice.key,
            ClankSliceState::Running,
            ClankSliceState::Merging,
        )?;
        slice.state = ClankSliceState::Merging;
    }
    match merge_branch(state, lead, &slice, &writer).await {
        Merge::Merged(stray) => {
            slice.stray_files = stray;
            slice.last_error = None;
            ledger::save(&state.db, &slice)?;
            ledger::move_to(
                &state.db,
                &lead.id,
                &slice.key,
                ClankSliceState::Merging,
                ClankSliceState::Merged,
            )?;
            retire(state, lead, &writer).await?;
            Ok(true)
        }
        Merge::Conflict if slice.attempt < 1 => {
            slice.attempt += 1;
            slice.last_error = Some("conflicted on merge".to_string());
            requeue(state, lead, slice, Some(&writer), CONFLICT_NOTE.to_string()).await?;
            Ok(true)
        }
        Merge::Conflict => {
            slice.last_error = Some("conflicted on merge".to_string());
            hand_back(state, lead, slice, Some(&writer), "conflicted on merge".to_string()).await?;
            Ok(true)
        }
        Merge::Deferred(reason) => {
            slice.last_error = Some(format!("waiting to merge: {reason}"));
            ledger::save(&state.db, &slice)?;
            Ok(false)
        }
        Merge::Failed(error) => {
            hand_back(state, lead, slice, Some(&writer), error).await?;
            Ok(true)
        }
    }
}

async fn merge_branch(
    state: &AppState,
    lead: &OrchTask,
    slice: &ClankSlice,
    writer: &OrchTask,
) -> Merge {
    let Some(branch) = writer.branch.as_deref().filter(|b| !b.trim().is_empty()) else {
        return Merge::Merged(Vec::new());
    };
    if let Some(dir) = writer
        .worktree_path
        .as_deref()
        .map(Path::new)
        .filter(|d| d.is_dir())
    {
        if let Err(e) = git_diff::commit_all(dir, &writer.title).await {
            return Merge::Failed(format!("NOT merged: could not commit its work: {e}"));
        }
    } else if writer.node_id.as_deref().is_none_or(|n| n.trim().is_empty()) {
        return Merge::Merged(Vec::new());
    }
    if !has_unmerged_changes(state, writer).await {
        return Merge::Merged(Vec::new());
    }
    let Some(lead_dir) = lead
        .worktree_path
        .as_deref()
        .map(Path::new)
        .filter(|d| d.is_dir())
    else {
        return Merge::Failed("NOT merged: the lead has no folder to merge into".to_string());
    };
    let changed = match git_diff::files_changed_since_fork(lead_dir, "HEAD", branch).await {
        Ok(changed) => changed,
        Err(e) => return Merge::Failed(format!("NOT merged: could not list its changed files: {e}")),
    };
    let stray = changed
        .into_iter()
        .filter(|file| !slice.owns.iter().any(|pattern| owns_path(pattern, file)))
        .collect();
    match git_diff::merge_into_worktree(lead_dir, branch).await {
        Ok(()) => Merge::Merged(stray),
        Err(e) if e.contains("uncommitted") => Merge::Deferred(e),
        Err(e) if e.contains("conflicts") => Merge::Conflict,
        Err(e) => Merge::Failed(format!("NOT merged from branch `{branch}`: {e}")),
    }
}

async fn fail(
    state: &AppState,
    lead: &OrchTask,
    mut slice: ClankSlice,
    writer: Option<&OrchTask>,
    error: String,
) -> Result<(), String> {
    slice.attempt += 1;
    slice.last_error = Some(error.clone());
    if slice.attempt >= MAX_ATTEMPTS {
        return hand_back(state, lead, slice, writer, error).await;
    }
    if slice.attempt >= 2 {
        slice.slot = slice.slot.escalate_once().unwrap_or(slice.slot);
    }
    let note = format!("Your previous attempt did not finish: {error}. Redo the slice from the current branch.");
    requeue(state, lead, slice, writer, note).await
}

async fn hand_back(
    state: &AppState,
    lead: &OrchTask,
    mut slice: ClankSlice,
    writer: Option<&OrchTask>,
    error: String,
) -> Result<(), String> {
    let branch_note = writer
        .and_then(|w| w.branch.as_deref())
        .map(|branch| format!(" Its work is on branch `{branch}`."))
        .unwrap_or_default();
    slice.last_error = Some(format!("{error}.{branch_note}"));
    ledger::save(&state.db, &slice)?;
    ledger::move_to(
        &state.db,
        &lead.id,
        &slice.key,
        slice.state,
        ClankSliceState::HandedBack,
    )?;
    if let Some(writer) = writer {
        retire(state, lead, writer).await?;
    }
    Ok(())
}

async fn requeue(
    state: &AppState,
    lead: &OrchTask,
    mut slice: ClankSlice,
    writer: Option<&OrchTask>,
    note: String,
) -> Result<(), String> {
    ledger::save(&state.db, &slice)?;
    ledger::move_to(
        &state.db,
        &lead.id,
        &slice.key,
        slice.state,
        ClankSliceState::Waiting,
    )?;
    slice.state = ClankSliceState::Waiting;
    if let Some(writer) = writer {
        waits::remove_waits(&state.db, &lead.id, Some(&writer.id), Finished)?;
        retire(state, lead, writer).await?;
    }
    if let Err(e) = start(state, lead, vec![(slice.clone(), Some(note))]).await {
        slice.last_error = Some(format!("could not restart: {e}"));
        hand_back_waiting(state, &lead.id, slice)?;
    }
    Ok(())
}

fn hand_back_waiting(state: &AppState, lead_id: &str, slice: ClankSlice) -> Result<(), String> {
    ledger::save(&state.db, &slice)?;
    ledger::move_to(
        &state.db,
        lead_id,
        &slice.key,
        ClankSliceState::Waiting,
        ClankSliceState::Running,
    )?;
    ledger::move_to(
        &state.db,
        lead_id,
        &slice.key,
        ClankSliceState::Running,
        ClankSliceState::HandedBack,
    )?;
    Ok(())
}

async fn retire(state: &AppState, lead: &OrchTask, writer: &OrchTask) -> Result<(), String> {
    subthreads::mark_closed(&state.db, std::slice::from_ref(writer), true)?;
    if writer.status == OrchTaskStatus::Cancelled {
        return Ok(());
    }
    subthreads::close_subthreads(state, lead, vec![writer.clone()]).await
}

async fn start_waiting(state: &AppState, lead: &OrchTask) -> Result<bool, String> {
    let ready = ledger::ready(&state.db, &lead.id)?;
    if ready.is_empty() {
        return Ok(false);
    }
    let items: Vec<(ClankSlice, Option<String>)> = ready.into_iter().map(|s| (s, None)).collect();
    if let Err(e) = start(state, lead, items.clone()).await {
        for (slice, _) in items {
            let mut slice = slice;
            slice.last_error = Some(format!("could not start: {e}"));
            hand_back_waiting(state, &lead.id, slice)?;
        }
    }
    Ok(true)
}

async fn start(
    state: &AppState,
    lead: &OrchTask,
    items: Vec<(ClankSlice, Option<String>)>,
) -> Result<(), String> {
    let mut specs = Vec::with_capacity(items.len());
    for (slice, note) in &items {
        let resolved = resolve(state, &slice.work_type, Some(slice.slot))?;
        let brief = prompts::slice_brief(slice, note.as_deref());
        specs.push(build_teams::writer_spec(
            lead,
            resolved,
            slice.title.clone(),
            brief.clone(),
            brief,
        ));
    }
    let started = subthreads::spawn_subthreads(state, &lead.id, specs).await?;
    for ((mut slice, _), task) in items.into_iter().zip(started) {
        slice.task_id = Some(task.id);
        ledger::save(&state.db, &slice)?;
        ledger::move_to(
            &state.db,
            &lead.id,
            &slice.key,
            ClankSliceState::Waiting,
            ClankSliceState::Running,
        )?;
    }
    Ok(())
}

async fn finish(state: &AppState, lead_id: &str) -> Result<(), String> {
    let slices = ledger::list(&state.db, lead_id)?;
    if slices.is_empty() {
        return Ok(());
    }
    refresh_activity(state, lead_id)?;
    let busy = slices
        .iter()
        .any(|s| matches!(s.state, ClankSliceState::Running | ClankSliceState::Merging))
        || !ledger::ready(&state.db, lead_id)?.is_empty();
    if busy || !resume_pending(&state.db, lead_id)? {
        return Ok(());
    }
    let Some(lead) = store::get_task(&state.db, lead_id)? else {
        return Ok(());
    };
    let prompt = prompts::lead_resume_prompt(&lead, &slices);
    continue_task_turn(state.clone(), lead_id.to_string(), prompt, Vec::new()).await?;
    waits::remove_waits(&state.db, lead_id, None, Finished)?;
    let leftover: Vec<OrchTask> = store::list_subthreads(&state.db, lead_id)?
        .into_iter()
        .filter(|t| {
            build_teams::is_writer(t)
                && t.acknowledged_at.is_none()
                && t.status != OrchTaskStatus::Cancelled
                && ledger::get_by_task(&state.db, &t.id).ok().flatten().is_some()
        })
        .collect();
    subthreads::mark_closed(&state.db, &leftover, true)?;
    subthreads::close_subthreads(state, &lead, leftover).await
}

fn refresh_activity(state: &AppState, lead_id: &str) -> Result<(), String> {
    let Some(text) = activity_text(&state.db, lead_id) else {
        return Ok(());
    };
    let current = store::get_task(&state.db, lead_id)?.and_then(|t| t.current_activity);
    if current.as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    let updated = store::update_task(
        &state.db,
        lead_id,
        UpdateOrchTaskParams {
            current_activity: Some(Some(text)),
            ..Default::default()
        },
    )?;
    if let Some(task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
    Ok(())
}

fn owns_path(pattern: &str, path: &str) -> bool {
    let mut pattern = pattern.trim();
    while let Some(rest) = pattern.strip_prefix("./") {
        pattern = rest;
    }
    if !pattern.contains(['*', '?', '[']) {
        let dir = pattern.trim_end_matches('/');
        return path == dir || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'));
    }
    if let Some(dir) = pattern.strip_suffix("/**").or_else(|| pattern.strip_suffix("/*")) {
        if !dir.contains(['*', '?', '[']) {
            return path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'));
        }
    }
    glob_match(pattern.as_bytes(), path.as_bytes())
}

fn glob_match(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => {
            if let Some(deep) = rest.strip_prefix(b"*") {
                let deep = deep.strip_prefix(b"/").unwrap_or(deep);
                return (0..=text.len()).any(|i| glob_match(deep, &text[i..]));
            }
            let reach = text.iter().position(|&c| c == b'/').unwrap_or(text.len());
            (0..=reach).any(|i| glob_match(rest, &text[i..]))
        }
        Some((b'?', rest)) => text
            .split_first()
            .is_some_and(|(&c, tail)| c != b'/' && glob_match(rest, tail)),
        Some((&c, rest)) => text
            .split_first()
            .is_some_and(|(&t, tail)| t == c && glob_match(rest, tail)),
    }
}
