use super::artifacts::append_new_attachments;
use super::decisions::ResolveRefusal;
use super::model_changes;
use super::plan_replies;
use super::presets;
use super::runner::continue_task_turn;
use super::store::{self, CreateOrchDecisionParams, UpdateOrchTaskParams};
use super::task_lifecycle::cancel_task_impl;
use super::types::{
    LoopPhase, LoopStopReason, OrchDecision, OrchDecisionOption, OrchEvent, OrchLoopState,
    OrchTask, OrchTaskMessage, OrchTaskStatus, RoutingSlot, SafeguardBlockInfo,
    SAFEGUARD_REWRITE_OPTION_ID, SAFEGUARD_STOP_OPTION_ID, SAFEGUARD_SWITCH_OPTION_ID,
};
use crate::db::Database;
use crate::models::Attachment;
use crate::state::AppState;
use axum::http::StatusCode;
use roger_protocol::RoutingPick;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const SAFEGUARD_META_KIND: &str = "safeguard_block";
const DEFAULT_SAFEGUARD_REASON: &str = "No reason was given.";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SafeguardDecisionMeta {
    kind: String,
    #[serde(default)]
    blocked_message_id: Option<String>,
    #[serde(default)]
    blocked_prompt: Option<String>,
    #[serde(default)]
    blocked_attachments: Vec<Attachment>,
    #[serde(default)]
    blocked_assistant_message_id: Option<String>,
    #[serde(default)]
    exclude_user_message: bool,
    #[serde(default)]
    exclude_assistant_message: bool,
}

fn provider_display_name(agent_id: &str) -> String {
    match agent_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-cli" => "Claude".to_string(),
        "agy" => "Gemini".to_string(),
        "codex" | "openai" => "Codex".to_string(),
        "" => "Provider".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => "Provider".to_string(),
            }
        }
    }
}

fn alternate_preset_for(agent_id: &str) -> Option<(&'static str, &'static str)> {
    match agent_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-cli" => Some(("Gemini", "Gemini")),
        "agy" => Some(("Claude", "Claude")),
        _ => None,
    }
}

async fn build_switch_option(state: &AppState, task: &OrchTask) -> Option<OrchDecisionOption> {
    let (preset_name, provider_label) = alternate_preset_for(&task.agent_id)?;
    let slot = task.routing_slot.unwrap_or(RoutingSlot::Medium);
    let pick = RoutingPick {
        preset: Some(preset_name.to_string()),
        slot: Some(slot),
    };
    let resolved = presets::resolve_pick(&state.db, task, &pick).ok()?;
    if resolved.agent_id == task.agent_id {
        return None;
    }
    if model_changes::provider_problem(state, task, &resolved.agent_id, &resolved.model)
        .await
        .ok()?
        .is_some()
    {
        return None;
    }
    Some(OrchDecisionOption {
        id: SAFEGUARD_SWITCH_OPTION_ID.to_string(),
        label: format!("Switch to {provider_label} · {}", resolved.slot.as_str()),
        description: Some("Resends the blocked request there".to_string()),
        recommended: true,
        terminal_command: None,
        routing: Some(pick),
    })
}

pub(super) async fn handle_safeguard_block(
    state: &AppState,
    task: &OrchTask,
    sent_message: Option<&OrchTaskMessage>,
    assistant_message_id: Option<&str>,
    explanation: Option<&str>,
) -> Result<(), String> {
    let _ = state.db.delete_acp_sessions_for_chat(&task.id);
    state.orchestrator.clear_queued_merge_state(&task.id).await;

    let reason = explanation
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SAFEGUARD_REASON)
        .to_string();
    let provider = provider_display_name(&task.agent_id);
    let title = format!("Blocked by {provider}'s safeguards");

    let switch_opt = build_switch_option(state, task).await;
    let has_switch = switch_opt.is_some();
    let mut options = Vec::with_capacity(3);
    if let Some(opt) = switch_opt {
        options.push(opt);
    }
    options.push(OrchDecisionOption {
        id: SAFEGUARD_REWRITE_OPTION_ID.to_string(),
        label: "Rewrite the request".to_string(),
        description: Some("Your text replaces the blocked message".to_string()),
        recommended: !has_switch,
        terminal_command: None,
        routing: None,
    });
    options.push(OrchDecisionOption {
        id: SAFEGUARD_STOP_OPTION_ID.to_string(),
        label: "Stop this thread".to_string(),
        description: Some("Keeps the branch and its changes".to_string()),
        recommended: false,
        terminal_command: None,
        routing: None,
    });

    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".to_string()),
            title: title.clone(),
            question: reason.clone(),
            summary: String::new(),
            options,
            questions: Vec::new(),
        },
    )?;

    let meta = SafeguardDecisionMeta {
        kind: SAFEGUARD_META_KIND.to_string(),
        blocked_message_id: sent_message.map(|m| m.id.clone()),
        blocked_prompt: sent_message.map(|m| m.content.clone()),
        blocked_attachments: sent_message
            .map(|m| m.attachments.clone())
            .unwrap_or_default(),
        blocked_assistant_message_id: assistant_message_id.map(str::to_string),
        exclude_user_message: true,
        exclude_assistant_message: true,
    };
    if let Ok(meta_json) = serde_json::to_string(&meta) {
        let _ = store::set_decision_metadata(&state.db, &decision.id, Some(&meta_json));
    }

    let current = store::get_task(&state.db, &task.id)?.unwrap_or_else(|| task.clone());
    let stopped_loop_state = current.has_active_loop().then(|| {
        let mut st = current
            .loop_state
            .clone()
            .unwrap_or_else(OrchLoopState::initial_running);
        st.phase = LoopPhase::Stopped;
        st.stop_reason = Some(LoopStopReason::TurnError);
        st.stop_after_current = false;
        Some(st)
    });

    let block_info = SafeguardBlockInfo {
        agent_id: current.agent_id.clone(),
        model: current.model.clone(),
        reason: reason.clone(),
        message_id: sent_message.map(|m| m.id.clone()),
        at: store::now_rfc3339(),
    };

    let updated = match store::transition_task(
        &state.db,
        &task.id,
        &[
            OrchTaskStatus::Running,
            OrchTaskStatus::NeedsApproval,
            OrchTaskStatus::Testing,
        ],
        OrchTaskStatus::NeedsDecision,
        UpdateOrchTaskParams {
            current_activity: Some(None),
            error: Some(None),
            safeguard_block: Some(Some(block_info)),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            loop_state: stopped_loop_state,
            ..Default::default()
        },
    ) {
        Ok(updated) => updated,
        Err(err) => {
            let _ = store::resolve_decision(&state.db, &decision.id, "dismissed", None);
            return Err(err.to_string());
        }
    };

    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision,
            task_title: updated.title,
            artifacts: Vec::new(),
        },
    );
    Ok(())
}

fn load_safeguard_meta(db: &Database, decision_id: &str) -> Option<SafeguardDecisionMeta> {
    let raw = store::get_decision_metadata(db, decision_id).ok().flatten()?;
    let meta: SafeguardDecisionMeta = serde_json::from_str(&raw).ok()?;
    (meta.kind == SAFEGUARD_META_KIND).then_some(meta)
}

pub fn filter_messages_for_history(
    db: &Database,
    task_id: &str,
    messages: Vec<OrchTaskMessage>,
) -> Vec<OrchTaskMessage> {
    let decisions = match store::list_decisions(db, Some(task_id)) {
        Ok(list) => list,
        Err(_) => return messages,
    };
    let mut excluded: HashSet<String> = HashSet::new();
    for dec in decisions {
        if !dec.is_safeguard_block() {
            continue;
        }
        let Some(meta) = load_safeguard_meta(db, &dec.id) else {
            continue;
        };
        if meta.exclude_user_message {
            if let Some(id) = meta.blocked_message_id {
                excluded.insert(id);
            }
        }
        if meta.exclude_assistant_message {
            if let Some(id) = meta.blocked_assistant_message_id {
                excluded.insert(id);
            }
        }
    }
    if excluded.is_empty() {
        return messages;
    }
    messages
        .into_iter()
        .filter(|m| !excluded.contains(&m.id))
        .collect()
}

pub(super) async fn handle_decision_resolved(
    state: &AppState,
    task: &OrchTask,
    resolved: &OrchDecision,
    option_id: Option<&str>,
    final_answer: &str,
    resume: bool,
    mut attachments: Vec<Attachment>,
) -> Result<bool, ResolveRefusal> {
    if !resolved.is_safeguard_block() {
        return Ok(false);
    }

    let _ = state.db.delete_acp_sessions_for_chat(&task.id);

    let chosen_id = option_id.map(str::trim).filter(|s| !s.is_empty());
    let is_stop = chosen_id == Some(SAFEGUARD_STOP_OPTION_ID)
        || (chosen_id.is_none()
            && resolved.options.iter().any(|o| {
                o.id == SAFEGUARD_STOP_OPTION_ID && final_answer.trim() == o.label.trim()
            }));

    if is_stop {
        cancel_task_impl(state, &task.id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        return Ok(true);
    }

    if !resume || task.status == OrchTaskStatus::Cancelled {
        if let Ok(Some(updated)) = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                safeguard_block: Some(None),
                ..Default::default()
            },
        ) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
        }
        return Ok(false);
    }

    let is_rewrite = chosen_id == Some(SAFEGUARD_REWRITE_OPTION_ID);
    let meta = load_safeguard_meta(&state.db, &resolved.id);

    let prompt = if is_rewrite {
        final_answer.trim().to_string()
    } else {
        let base = meta
            .as_ref()
            .and_then(|m| m.blocked_prompt.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| task.goal.trim())
            .to_string();
        if let Some(m) = meta.as_ref() {
            append_new_attachments(&mut attachments, m.blocked_attachments.iter().cloned());
        }
        if let Some((_, guidance)) = final_answer.split_once("\n\nAdditional guidance:\n") {
            let extra = guidance.trim();
            if !extra.is_empty() {
                format!("{base}\n\n{extra}")
            } else {
                base
            }
        } else {
            base
        }
    };

    let turn_result = match super::ticket_manager::unplaced_on_hub(state, &task.id).await {
        Ok(Some(unplaced)) => {
            super::ticket_manager::place_follow_up(state, &unplaced, &prompt, attachments).await
        }
        Ok(None) => continue_task_turn(state.clone(), task.id.clone(), prompt, attachments).await,
        Err(e) => Err(e),
    };
    if let Err(e) = turn_result {
        plan_replies::reopen_card(state, &resolved.id)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        return Err((
            StatusCode::CONFLICT,
            format!("Could not send your answer to the thread: {e}"),
        )
            .into());
    }
    Ok(true)
}
