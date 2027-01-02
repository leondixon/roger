use super::artifacts::{append_new_attachments, build_plan_approval_artifact_context};
use super::blockers;
use super::bus::{infer_slot_for_task, resolve_agent_for_model_switch};
use super::model_changes::{self, ProviderProblem};
use super::plan_replies;
use super::plan_side_chat;
use super::presets::{self, ResolvedPick};
use super::runner::{continue_task_turn, ensure_task_worktree};
use super::settle::close_task;
use super::store::{self, UpdateOrchTaskParams};
use super::subthreads;
use super::task_lifecycle::cancel_task_impl;
#[cfg(feature = "desktop")]
use super::types::DecisionTerminalAction;
use super::types::{
    ModelChangeCause, ModelSource, OrchDecision, OrchDecisionOption, OrchEvent, OrchTask,
    OrchTaskStatus, SAFEGUARD_STOP_OPTION_ID,
};
use crate::db::Database;
use crate::state::AppState;
use crate::models::Attachment;
use axum::http::StatusCode;
use roger_protocol::RoutingPick;

pub(super) struct ResolveRefusal {
    pub status: StatusCode,
    pub message: String,
    pub code: Option<&'static str>,
}

impl From<(StatusCode, String)> for ResolveRefusal {
    fn from((status, message): (StatusCode, String)) -> Self {
        Self {
            status,
            message,
            code: None,
        }
    }
}

impl From<ResolveRefusal> for (StatusCode, String) {
    fn from(refusal: ResolveRefusal) -> Self {
        (refusal.status, refusal.message)
    }
}

impl From<ProviderProblem> for ResolveRefusal {
    fn from(problem: ProviderProblem) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: problem.message,
            code: Some(problem.code),
        }
    }
}

pub async fn auto_resolve_pending_decisions_for_task(
    state: &AppState,
    task: &OrchTask,
) -> Result<(OrchTask, Vec<String>), (StatusCode, String)> {
    if !task.autonomy_mode.is_autonomous()
        || blockers::refusal(task).is_some()
        || state.orchestrator.is_task_busy(&task.id).await
    {
        return Ok((task.clone(), Vec::new()));
    }
    let mut pending: Vec<OrchDecision> = store::list_decisions(&state.db, Some(&task.id))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .into_iter()
        .filter(|d| d.status == "pending")
        .collect();
    pending.reverse();

    let to_resolve: Vec<(OrchDecision, String, Option<&'static str>)> = pending
        .into_iter()
        .filter(|d| !super::node_routing::is_node_routing_decision(&state.db, &d.id))
        .filter_map(|d| match super::autonomy::evaluate_decision(task, &d) {
            super::autonomy::DecisionPolicy::AutoResolve { answer, action, .. } => {
                Some((d, answer, action))
            }
            super::autonomy::DecisionPolicy::PauseForUser { .. } => None,
        })
        .collect();
    if to_resolve.is_empty() {
        return Ok((task.clone(), Vec::new()));
    }

    let total = to_resolve.len();
    let mut resolved_ids = Vec::with_capacity(total);
    for (idx, (dec, answer, action)) in to_resolve.into_iter().enumerate() {
        resolve_decision_with_attachments(
            state,
            &dec.id,
            &answer,
            None,
            action,
            idx == total - 1,
            Vec::new(),
            None,
            None,
            None,
        )
        .await?;
        resolved_ids.push(dec.id);
    }

    let latest = store::get_task(&state.db, &task.id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok((latest.unwrap_or_else(|| task.clone()), resolved_ids))
}


#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub async fn resolve_decision_with_attachments(
    state: &AppState,
    decision_id: &str,
    answer: &str,
    option_id: Option<&str>,
    action: Option<&str>,
    resume: bool,
    attachments: Vec<Attachment>,
    model: Option<&str>,
    agent_id: Option<&str>,
    routing: Option<&RoutingPick>,
) -> Result<OrchDecision, (StatusCode, String)> {
    resolve_card(
        state,
        decision_id,
        answer,
        option_id,
        action,
        resume,
        attachments,
        model,
        agent_id,
        routing,
    )
    .await
    .map_err(Into::into)
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub(super) async fn resolve_card(
    state: &AppState,
    decision_id: &str,
    answer: &str,
    option_id: Option<&str>,
    action: Option<&str>,
    resume: bool,
    attachments: Vec<Attachment>,
    model: Option<&str>,
    agent_id: Option<&str>,
    routing: Option<&RoutingPick>,
) -> Result<OrchDecision, ResolveRefusal> {
    let lock = state.orchestrator.plan_reply_lock_for(decision_id).await;
    let _guard = lock.lock().await;
    resolve_decision_locked(
        state,
        decision_id,
        answer,
        option_id,
        action,
        resume,
        attachments,
        model,
        agent_id,
        routing,
    )
    .await
}


/// The caller must hold the decision's `plan_reply_lock_for`.
#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub(super) async fn resolve_decision_locked(
    state: &AppState,
    decision_id: &str,
    answer: &str,
    option_id: Option<&str>,
    action: Option<&str>,
    resume: bool,
    mut attachments: Vec<Attachment>,
    model: Option<&str>,
    agent_id: Option<&str>,
    routing: Option<&RoutingPick>,
) -> Result<OrchDecision, ResolveRefusal> {
    let decision = store::get_decision(&state.db, decision_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Decision '{decision_id}' not found")))?;
    if decision.status != "pending" {
        return Err((
            StatusCode::CONFLICT,
            format!("Decision '{decision_id}' is already {}", decision.status),
        )
            .into());
    }
    let blocked = store::get_task(&state.db, &decision.task_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .and_then(|t| blockers::refusal(&t));
    if let Some(refusal) = blocked {
        return Err((StatusCode::CONFLICT, refusal).into());
    }

    if decision.kind == "results" {
        return Err((
            StatusCode::CONFLICT,
            "The user picks results on the results card".to_string(),
        )
            .into());
    }
    if decision.kind == super::types::VERSIONS_KIND {
        return Err((
            StatusCode::CONFLICT,
            "The user picks a version on its card".to_string(),
        )
            .into());
    }

    let is_plan = decision.kind == "plan";
    let normalized_action = match action.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "approve" => Some("approve"),
            "revise" => Some("revise"),
            other => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    format!("Invalid decision action '{other}': expected 'approve' or 'revise'"),
                )
                    .into());
            }
        },
    };
    let is_plan_revise = is_plan && normalized_action == Some("revise");

    let trimmed_answer = answer.trim();
    let final_answer = if !trimmed_answer.is_empty() {
        trimmed_answer.to_string()
    } else if let Some(oid) = option_id.map(str::trim).filter(|s| !s.is_empty()) {
        decision
            .options
            .iter()
            .find(|o| o.id == oid)
            .map(|o| o.label.clone())
            .ok_or_else(|| (StatusCode::BAD_REQUEST, format!("Unknown option_id '{oid}'")))?
    } else if !attachments.is_empty() {
        "See attached files.".to_string()
    } else if is_plan && !is_plan_revise {
        "Approved plan.".to_string()
    } else {
        return Err((StatusCode::BAD_REQUEST, "answer is required".to_string()).into());
    };

    let is_node_routing = super::node_routing::is_node_routing_decision(&state.db, decision_id);

    let card_task = store::get_task(&state.db, &decision.task_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let is_safeguard_stop = decision.is_safeguard_block()
        && option_id.map(str::trim) == Some(SAFEGUARD_STOP_OPTION_ID);
    let switches_nothing = is_plan_revise
        || is_node_routing
        || is_safeguard_stop
        || !decision.takes_routing(card_task.as_ref().and_then(|t| t.work_key.as_deref()));
    let picked = routing
        .or_else(|| chosen_option_routing(&decision, option_id, &final_answer))
        .filter(|_| !switches_nothing);
    let switch = match (picked, &card_task) {
        (Some(pick), Some(task)) => Some(checked_switch(state, task, pick, resume).await?),
        _ => None,
    };

    if resume && !is_node_routing {
        if let Some(t) = store::get_task(&state.db, &decision.task_id)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
            .filter(|t| t.status != OrchTaskStatus::Cancelled)
        {
            if !state.orchestrator.is_task_active(&t.id).await {
                ensure_task_worktree(state, &t)
                .await
                    .map_err(|e| (StatusCode::CONFLICT, e))?;
            }
        }
    }

    let agreed = if is_plan {
        plan_replies::agreed_changes(&state.db, decision_id, is_plan_revise)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    } else {
        None
    };
    if agreed.is_some() && resume && state.orchestrator.is_task_busy(&decision.task_id).await {
        return Err((
            StatusCode::CONFLICT,
            "The thread is busy, so the agreed plan changes can't be sent yet. Try again when it stops."
                .to_string(),
        )
            .into());
    }

    if is_plan {
        let outcome = if is_plan_revise { "revise" } else { "approve" };
        store::set_decision_outcome(&state.db, decision_id, outcome)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }
    let resolved = store::resolve_decision(&state.db, decision_id, "resolved", Some(&final_answer))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Decision '{decision_id}' not found")))?;

    super::decision_chat::evict_decision_chat_sessions(state, decision_id).await;

    let mut task = store::get_task(&state.db, &resolved.task_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let task_title = task
        .as_ref()
        .map(|t| t.title.clone())
        .unwrap_or_default();

    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionResolved {
            decision: resolved.clone(),
            task_title,
        },
    );

    if super::loop_runner::handle_loop_stop_decision_resolved(
        state,
        &decision.task_id,
        &resolved,
        Some(final_answer.as_str()),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        return Ok(resolved);
    }

    if super::node_routing::handle_node_routing_decision_resolved(
        state,
        &resolved,
        option_id,
        &final_answer,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        return Ok(resolved);
    }

    if let Some(ref t) = task {
        if super::work_types::handle_evolution_decision_resolved(
            state,
            t,
            &resolved,
            option_id,
            &final_answer,
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        {
            return Ok(resolved);
        }
    }

    if is_plan && !is_plan_revise {
        subthreads::close_open_subthreads_for_transition(state, &resolved.task_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        if let Some(requested_model) = model
            .map(str::trim)
            .filter(|s| !s.is_empty() && switch.is_none())
        {
            if let Some(ref t) = task {
                if t.status != OrchTaskStatus::Cancelled {
                    let next_agent =
                        resolve_agent_for_model_switch(&t.agent_id, agent_id, requested_model);
                    let agent_changed = next_agent != t.agent_id;
                    let model_changed = requested_model != t.model;
                    let next_slot = infer_slot_for_task(&state.db, requested_model, t.routing_slot)
                        .or(t.routing_slot);
                    let slot_changed = t.routing_slot != next_slot;
                    if agent_changed || model_changed || slot_changed {
                        let updated = store::update_task(
                            &state.db,
                            &t.id,
                            UpdateOrchTaskParams {
                                agent_id: Some(next_agent),
                                model: Some(requested_model.to_string()),
                                model_source: Some(Some(ModelSource::Explicit)),
                                routing_slot: Some(next_slot),
                                ..Default::default()
                            },
                        )
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
                        if let Some(updated) = updated {
                            super::model_changes::follow(
                                state,
                                t,
                                &updated,
                                super::types::ModelChangeCause::PlanApproval,
                            )
                            .await
                            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
                            state.orchestrator.publish_event(
                                state,
                                OrchEvent::TaskUpdated {
                                    task: updated.clone(),
                                },
                            );
                            task = Some(updated);
                        }
                    }
                }
            }
        }
    }

    if let (Some(switch), Some(t)) = (&switch, &task) {
        task = Some(
            apply_switch(state, t, switch)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?,
        );
    }

    if let Some(ref t) = task {
        if super::safeguard::handle_decision_resolved(
            state,
            t,
            &resolved,
            option_id,
            &final_answer,
            resume,
            attachments.clone(),
        )
        .await?
        {
            return Ok(resolved);
        }
    }

    #[cfg(feature = "desktop")]
    let opened_terminal = if !is_plan_revise {
        if let Some(ref t) = task {
            if t.status != OrchTaskStatus::Cancelled {
                if let Some((opt, term_action)) =
                    find_selected_terminal_option(&resolved, option_id, &final_answer)
                {
                    match state
                        .terminal_cards
                        .open_for_decision_option(
                            state,
                            t,
                            opt.label.clone(),
                            term_action.command,
                        )
                        .await
                    {
                        Ok(card) => Some(card),
                        Err(err) => {
                            eprintln!(
                                "[decisions] could not auto-open terminal card for {}: {}",
                                t.id,
                                err.message()
                            );
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    if resume {
        if let Some(t) = task {
            if t.status != OrchTaskStatus::Cancelled {
                let mut comments_to_mark = Vec::new();
                let prompt = if is_plan_revise {
                    format!(
                        "Plan revision requested for \"{}\" (decision_id: `{}`):\n\n{}\n\nStay read-only (do NOT edit repository files yet). Update the Plan based on this feedback and publish a refreshed Plan Card via `task_request_decision` (`kind: \"plan\"`).",
                        resolved.title, resolved.id, final_answer
                    )
                } else if is_plan {
                    let wt_note = match t.branch.as_deref() {
                        Some(br) if t.worktree_path.is_some() => {
                            format!("\nThis thread is running in isolated git worktree branch `{br}`.")
                        }
                        _ => String::new(),
                    };
                    let (artifact_ctx, sent_groups, comment_files) =
                        build_plan_approval_artifact_context(state, &t.id, &resolved.id);
                    append_new_attachments(&mut attachments, comment_files);
                    comments_to_mark = sent_groups;
                    let extra_block = if artifact_ctx.is_empty() {
                        String::new()
                    } else {
                        format!("\n\n{artifact_ctx}")
                    };
                    format!(
                        "Plan approved for \"{}\" (decision_id: `{}`).{wt_note}\n\nSettled decisions & guidance:\n{}{extra_block}\n\nImplement the approved plan, verify end-to-end, and call `task_complete` with a domain-first summary (Capabilities Added, Data Contracts when changed, and a compact 1–2 line `> [!TIP]` Why / Mental model note — attach `test_results` artifacts for test/check pills instead of a Verification bullet list, and skip file-by-file edit lists).",
                        resolved.title, resolved.id, final_answer
                    )
                } else {
                    format!(
                        "Decision resolved for \"{}\" (decision_id: `{}`):\n\n{}\n\nContinue with the task using this decision.",
                        resolved.title, resolved.id, final_answer
                    )
                };
                let prompt = match &switch {
                    Some(switch) => format!(
                        "{prompt}\n\nThis thread is now running on `{}`.",
                        switch.model
                    ),
                    None => prompt,
                };
                #[cfg(feature = "desktop")]
                let prompt = match &opened_terminal {
                    Some(card) => {
                        let cmd_detail = match card.command.as_deref() {
                            Some(cmd) => format!(" running `{cmd}`"),
                            None => String::new(),
                        };
                        format!(
                            "{prompt}\n\nA live Terminal Card (`{}`) has already been opened for the user on {}{cmd_detail}. Do not call `terminal_open` again for this step; wait for the user to finish in the terminal (you will be notified when they click Done).",
                            card.id, card.machine_name
                        )
                    }
                    None => prompt,
                };
                let prompt = match &agreed {
                    Some(agreed) => {
                        append_new_attachments(&mut attachments, agreed.attachments.iter().cloned());
                        format!("{prompt}\n\n{}", agreed.prompt)
                    }
                    None => prompt,
                };
                let turn_result = match super::ticket_manager::unplaced_on_hub(state, &t.id).await {
                    Ok(Some(unplaced)) => {
                        super::ticket_manager::place_follow_up(
                            state,
                            &unplaced,
                            &prompt,
                            attachments,
                        )
                        .await
                    }
                    Ok(None) => continue_task_turn(state.clone(), t.id, prompt, attachments).await,
                    Err(e) => Err(e),
                };
                if let Err(e) = turn_result {
                    let lost = if agreed.is_some() {
                        "the agreed plan changes"
                    } else {
                        "your answer"
                    };
                    plan_replies::reopen_card(state, decision_id)
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
                    return Err((
                        StatusCode::CONFLICT,
                        format!("Could not send {lost} to the thread: {e}"),
                    )
                        .into());
                }
                for (aid, ids) in comments_to_mark {
                    store::mark_artifact_annotations_sent(&state.db, &aid, Some(&ids))
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
                }
            }
        }
    } else if let Some(t) = task {
        if t.status == OrchTaskStatus::NeedsDecision
            && store::count_pending_decisions_for_task(&state.db, &t.id).unwrap_or(0) == 0
        {
            if let Ok(Some(updated)) = store::update_task(
                &state.db,
                &t.id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Paused),
                    current_activity: Some(None),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
        }
    }

    if is_plan {
        plan_replies::close_open_replies(state, decision_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        plan_side_chat::close_open_side_chats(state, decision_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }

    Ok(resolved)
}


pub fn check_replaceable(db: &Database, task_id: &str, decision_id: &str) -> Result<(), String> {
    let card = store::get_decision(db, decision_id)?
        .filter(|card| card.task_id == task_id)
        .ok_or_else(|| format!("This thread has no card '{decision_id}' to replace"))?;
    if card.kind != "decision" && card.kind != "plan" {
        return Err(format!("A {} card can't be replaced", card.kind));
    }
    if card.status != "pending" {
        return Err(format!(
            "Card '{decision_id}' is already {}, so it can't be replaced",
            card.status
        ));
    }
    Ok(())
}

pub async fn close_replaced_card(state: &AppState, decision_id: &str) -> Result<(), String> {
    let lock = state.orchestrator.plan_reply_lock_for(decision_id).await;
    let _guard = lock.lock().await;
    match store::get_decision(&state.db, decision_id)? {
        Some(card) if card.status == "pending" => subthreads::dismiss(state, &card).await,
        _ => Ok(()),
    }
}

async fn checked_switch(
    state: &AppState,
    task: &OrchTask,
    pick: &RoutingPick,
    resume: bool,
) -> Result<ResolvedPick, ResolveRefusal> {
    let switch = presets::resolve_pick(&state.db, task, pick)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if state.orchestrator.is_task_busy(&task.id).await {
        return Err((
            StatusCode::CONFLICT,
            "The thread is busy, so its model can't be changed yet. Try again when it stops."
                .to_string(),
        )
            .into());
    }
    if let Some(problem) = model_changes::shipping_problem(state, task).await {
        return Err(problem.into());
    }
    super::home::must_run_here(&state.db, &task.id).map_err(|e| (StatusCode::CONFLICT, e))?;
    if resume && task.machine_run.is_some() {
        return Err((
            StatusCode::CONFLICT,
            super::machine_runs::TURN_REFUSAL.to_string(),
        )
            .into());
    }
    if (&switch.agent_id, &switch.model) != (&task.agent_id, &task.model) {
        let problem = model_changes::provider_problem(state, task, &switch.agent_id, &switch.model)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        if let Some(problem) = problem {
            return Err(problem.into());
        }
    }
    Ok(switch)
}

async fn apply_switch(
    state: &AppState,
    task: &OrchTask,
    switch: &ResolvedPick,
) -> Result<OrchTask, String> {
    let slot = UpdateOrchTaskParams {
        routing_slot: Some(Some(switch.slot)),
        base_routing_slot: Some(Some(switch.slot)),
        slot_escalation_reason: Some(None),
        ..Default::default()
    };
    model_changes::apply_with(
        state,
        task,
        &switch.agent_id,
        &switch.model,
        ModelChangeCause::User,
        slot,
    )
    .await
    .map(|(task, _)| task)
}

fn chosen_option_routing<'a>(
    decision: &'a OrchDecision,
    option_id: Option<&str>,
    final_answer: &str,
) -> Option<&'a RoutingPick> {
    let option_id = option_id.map(str::trim).filter(|s| !s.is_empty());
    let by_id = |o: &&OrchDecisionOption| Some(o.id.as_str()) == option_id;
    if let Some(option) = decision.options.iter().find(by_id) {
        return option.routing.as_ref();
    }
    let answered = decision.questions.iter().find_map(|q| {
        q.options
            .iter()
            .filter(|o| answers_question(final_answer, q.prompt.trim(), o.label.trim()))
            .find_map(|o| o.routing.as_ref())
    });
    if answered.is_some() {
        return answered;
    }
    let mut named = decision.questions.iter().flat_map(|q| &q.options).filter(by_id);
    if let Some(option) = named.next() {
        return option.routing.as_ref().filter(|_| named.next().is_none());
    }
    let answer = final_answer.trim();
    decision
        .options
        .iter()
        .find(|o| {
            answer.strip_prefix(o.label.trim()).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with("\n\nAdditional guidance:\n")
            })
        })
        .and_then(|o| o.routing.as_ref())
}

fn answers_question(answer: &str, prompt: &str, label: &str) -> bool {
    let auto = format!("- {prompt}: {label}");
    if answer.lines().any(|line| line.trim() == auto) {
        return true;
    }
    let settled = format!("Answer: {label}");
    answer.match_indices(prompt).any(|(at, _)| {
        let number = answer[..at].rsplit('\n').next().unwrap_or_default();
        let numbered = number
            .strip_suffix(". ")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let Some((heading, rest)) = answer[at + prompt.len()..].split_once('\n') else {
            return false;
        };
        numbered
            && (heading.is_empty() || heading.starts_with(" [Section:"))
            && rest.lines().next().is_some_and(|line| line.trim() == settled)
    })
}

#[cfg(feature = "desktop")]
fn find_selected_terminal_option<'a>(
    decision: &'a OrchDecision,
    option_id: Option<&str>,
    final_answer: &str,
) -> Option<(&'a OrchDecisionOption, DecisionTerminalAction)> {
    let all_options = decision
        .options
        .iter()
        .chain(decision.questions.iter().flat_map(|q| q.options.iter()));

    if let Some(oid) = option_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(opt) = all_options.clone().find(|o| o.id == oid) {
            if let Some(action) = opt.terminal_action() {
                return Some((opt, action));
            }
        }
    }

    let first_line = final_answer.lines().next().unwrap_or("").trim();
    for opt in all_options {
        let Some(action) = opt.terminal_action() else {
            continue;
        };
        let label = opt.label.trim();
        if first_line == label
            || final_answer
                .lines()
                .any(|line| line.trim() == label || line.trim().ends_with(label))
        {
            return Some((opt, action));
        }
    }
    None
}

/// What dismissing a thread's last card does to it.
pub(super) async fn end_dismissed_task(state: &AppState, task_id: &str, kind: &str) -> Result<(), String> {
    match kind {
        "plan" => close_task(state, task_id).await,
        "results" => subthreads::close_parent(state, task_id).await,
        _ => cancel_task_impl(state, task_id).await.map(|_| ()),
    }
}


pub(super) async fn dismiss_decision(
    state: &AppState,
    id: &str,
) -> Result<OrchDecision, (StatusCode, String)> {
    let lock = state.orchestrator.plan_reply_lock_for(id).await;
    let _guard = lock.lock().await;
    let decision = store::get_decision(&state.db, id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Decision not found".to_string()))?;
    if decision.status != "pending" {
        return Err((
            StatusCode::CONFLICT,
            format!("Decision '{id}' is already {}", decision.status),
        ));
    }
    let dismissed = store::resolve_decision(&state.db, id, "dismissed", None)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Decision not found".to_string()))?;
    let _ = store::update_routing_feedback_outcome_by_decision(&state.db, &dismissed.id, "dismissed");
    super::decision_chat::evict_decision_chat_sessions(state, id).await;
    plan_replies::close_open_replies(state, id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    plan_side_chat::close_open_side_chats(state, id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let task = store::get_task(&state.db, &dismissed.task_id)
        .ok()
        .flatten();
    let task_title = task.as_ref().map(|t| t.title.clone()).unwrap_or_default();
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionResolved {
            decision: dismissed.clone(),
            task_title,
        },
    );
    if let Some(t) = task {
        if store::count_pending_decisions_for_task(&state.db, &t.id).unwrap_or(0) == 0
            && !matches!(
                t.status,
                OrchTaskStatus::Testing
                    | OrchTaskStatus::ReadyToShip
                    | OrchTaskStatus::Shipping
                    | OrchTaskStatus::Completed
                    | OrchTaskStatus::Cancelled
                    | OrchTaskStatus::Failed
            )
        {
            end_dismissed_task(state, &t.id, &dismissed.kind)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        }
    }
    Ok(dismissed)
}
