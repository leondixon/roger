use super::bus::{
    build_orchestrator_context_block, resolve_orchestrator_dispatcher_agent_and_model,
    DISPATCH_RETRY_INTERVAL,
};
use super::fallback::{self, Retarget};
use super::store;
use super::types::{compact_single_line, OrchEvent, OrchTaskStatus};
use crate::db::Database;
use crate::state::AppState;
use crate::llm::with_paragraph_break;
use crate::workspace::locate::resolve_chat_workspace;
use crate::models::{Chat, ChatMessage};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest, WAKEUP_SESSION_PREFIX};
use crate::runtime::provider_limits::{self, LimitProvider};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const WAKEUP_DEBOUNCE: Duration = Duration::from_secs(2);
const WAKEUP_MAX_WAIT: Duration = Duration::from_secs(6);
const MAX_WAKEUP_RETRIES: u32 = 3;
pub(super) const WAKEUP_TURN_LIMIT: Duration = Duration::from_secs(120);

/// why: `statuses` are the current ones, so a hand-over still under test is not reported as completed.
pub(crate) fn format_wakeup_prompt(
    events: &[OrchEvent],
    statuses: &HashMap<String, OrchTaskStatus>,
) -> String {
    let mut lines = vec![
        "[ORCHESTRATOR_EVENT_WAKEUP]".to_string(),
        "This is a standalone background session: you do not have the user's conversation, and your reply is shown to them only as a one-line status.".to_string(),
        "The following task events arrived from your isolated Orchestrator tasks:".to_string(),
        String::new(),
    ];

    for ev in events {
        match ev {
            OrchEvent::DecisionRequested {
                decision,
                task_title,
                artifacts,
            } => {
                lines.push(format!(
                    "- **[DECISION REQUESTED]** {} (task_id: `{}`, decision_id: `{}`): {}",
                    task_title, decision.task_id, decision.id, decision.question
                ));
                if !decision.summary.trim().is_empty() {
                    lines.push(format!(
                        "  Summary: {}",
                        compact_single_line(&decision.summary, 280)
                    ));
                }
                if !decision.options.is_empty() {
                    let opts: Vec<String> = decision
                        .options
                        .iter()
                        .map(|o| {
                            if o.recommended {
                                format!("{} (recommended)", o.label)
                            } else {
                                o.label.clone()
                            }
                        })
                        .collect();
                    lines.push(format!("  Options: {}", opts.join(" | ")));
                }
                if !artifacts.is_empty() {
                    let refs: Vec<String> = artifacts
                        .iter()
                        .map(|a| format!("{}:{}", a.kind, a.title))
                        .collect();
                    lines.push(format!("  Artifacts: {}", refs.join(", ")));
                }
            }
            OrchEvent::TaskCompleted {
                task_id,
                title,
                summary,
                artifacts,
            } => {
                let status = statuses
                    .get(task_id)
                    .copied()
                    .unwrap_or(OrchTaskStatus::Completed);
                lines.push(format!(
                    "- **[TASK {}]** {} (task_id: `{}`): {}",
                    status.as_str().replace('_', " ").to_uppercase(),
                    title,
                    task_id,
                    compact_single_line(summary, 320)
                ));
                if !artifacts.is_empty() {
                    let refs: Vec<String> = artifacts
                        .iter()
                        .map(|a| format!("{}:{}", a.kind, a.title))
                        .collect();
                    lines.push(format!("  Artifacts: {}", refs.join(", ")));
                }
            }
            OrchEvent::TaskTurnFinished {
                task_id,
                title,
                summary,
                assistant_message,
            } => {
                let preview = if !summary.trim().is_empty() {
                    compact_single_line(summary, 280)
                } else {
                    compact_single_line(assistant_message, 280)
                };
                lines.push(format!(
                    "- **[TASK TURN FINISHED]** {} (task_id: `{}`): {}",
                    title, task_id, preview
                ));
            }
            OrchEvent::TaskFailed {
                task_id,
                title,
                error,
            } => {
                lines.push(format!(
                    "- **[TASK FAILED]** {} (task_id: `{}`): {}",
                    title,
                    task_id,
                    compact_single_line(error, 280)
                ));
            }
            _ => {}
        }
    }

    lines.push(String::new());
    lines.push(
        "The user reviews work via Cards in the Card Deck (not a long chat transcript). Keep any status line ultra-brief (1 sentence max). Use `task_get` only if you need details; if a finished thread returned a plan or open questions without a card yet, call `task_publish_decision` (use `kind: \"plan\"` with discrete `questions[]` and a `spec` artifact for plans, or `kind: \"decision\"` for mid-flight choices)."
            .to_string(),
    );
    lines.join("\n")
}

/// why: a session row only outlives its batch when the backend stopped mid-turn.
pub fn delete_leftover_sessions(db: &Database) {
    let deleted = db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM acp_sessions WHERE chat_id GLOB ?1",
            [format!("{WAKEUP_SESSION_PREFIX}*")],
        )
        .map_err(|e| e.to_string())
    });
    if let Err(e) = deleted {
        eprintln!("[orchestrator] cannot delete leftover wakeup sessions: {e}");
    }
}

/// why: runs a whole batch before returning, so batches never overlap; new events queue meanwhile.
pub(super) async fn try_flush_wakeups(state: &AppState) -> Option<Duration> {
    let now = Instant::now();
    let (chat, events) = {
        let mut guard = state.orchestrator.wakeup_queue.lock().await;
        state.orchestrator.drain_staged_wakeups(&mut guard);
        if guard.events.is_empty() {
            return None;
        }
        if let Some(retry_after) = guard.retry_after {
            if now < retry_after {
                return Some(
                    retry_after
                        .duration_since(now)
                        .max(Duration::from_millis(50)),
                );
            }
        }
        let since_last = guard
            .last_enqueued_at
            .map(|t| now.duration_since(t))
            .unwrap_or(WAKEUP_DEBOUNCE);
        let since_first = guard
            .first_enqueued_at
            .map(|t| now.duration_since(t))
            .unwrap_or(WAKEUP_MAX_WAIT);
        if since_last < WAKEUP_DEBOUNCE && since_first < WAKEUP_MAX_WAIT {
            let rem_last = WAKEUP_DEBOUNCE.saturating_sub(since_last);
            let rem_first = WAKEUP_MAX_WAIT.saturating_sub(since_first);
            return Some(rem_last.min(rem_first).max(Duration::from_millis(50)));
        }

        if state.orchestrator.update_hold().holds(true) {
            return Some(DISPATCH_RETRY_INTERVAL);
        }

        let Ok(Some(chat)) = state.db.get_active_orchestrator_chat() else {
            return Some(DISPATCH_RETRY_INTERVAL);
        };

        let events = std::mem::take(&mut guard.events);
        guard.first_enqueued_at = None;
        guard.last_enqueued_at = None;
        (chat, events)
    };

    let session_id = format!("{WAKEUP_SESSION_PREFIX}{}", Uuid::new_v4());
    let result = run_wakeup_turn(state, &session_id, chat, &events).await;
    state.acp_manager.evict_chat_sessions(&session_id).await;
    match result {
        Ok(text) => {
            let mut guard = state.orchestrator.wakeup_queue.lock().await;
            guard.consecutive_failures = 0;
            guard.retry_after = None;
            drop(guard);
            if !text.is_empty() {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::WakeupStatus { text });
            }
            None
        }
        Err(e) => {
            let mut guard = state.orchestrator.wakeup_queue.lock().await;
            state.orchestrator.drain_staged_wakeups(&mut guard);
            guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
            if guard.consecutive_failures <= MAX_WAKEUP_RETRIES {
                let backoff = Duration::from_secs(2u64 << (guard.consecutive_failures - 1));
                eprintln!(
                    "[orchestrator] wakeup turn failed (attempt {}/{}), retrying {} event(s) in {}s: {e}",
                    guard.consecutive_failures,
                    MAX_WAKEUP_RETRIES,
                    events.len(),
                    backoff.as_secs()
                );
                guard.requeue_failed_batch(events);
                guard.retry_after = Some(Instant::now() + backoff);
                drop(guard);
                state.orchestrator.wakeup_notify.notify_one();
                Some(backoff)
            } else {
                eprintln!(
                    "[orchestrator] dropping {} wakeup event(s) after {} failed turn(s): {e}",
                    events.len(),
                    guard.consecutive_failures
                );
                guard.consecutive_failures = 0;
                guard.retry_after = None;
                None
            }
        }
    }
}

async fn run_wakeup_turn(
    state: &AppState,
    session_id: &str,
    chat: Chat,
    events: &[OrchEvent],
) -> Result<String, String> {
    let statuses: HashMap<String, OrchTaskStatus> = events
        .iter()
        .filter_map(OrchEvent::task_id)
        .filter_map(|id| store::get_task(&state.db, id).ok().flatten())
        .map(|task| (task.id, task.status))
        .collect();
    let prompt = ChatMessage {
        id: Uuid::new_v4().to_string(),
        chat_id: session_id.to_string(),
        role: "user".to_string(),
        content: format_wakeup_prompt(events, &statuses),
        model: None,
        attachments: Vec::new(),
        thoughts: Vec::new(),
        tool_calls: Vec::new(),
        plan: Vec::new(),
        context_items: Vec::new(),
        hidden: false,
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    let (agent_id, model) = if chat.agent_id == "mock" {
        (chat.agent_id.clone(), chat.model.clone())
    } else {
        resolve_orchestrator_dispatcher_agent_and_model(&state.db)
    };
    let settings = state.db.get_settings().unwrap_or_default();
    let project = chat
        .project_id
        .as_deref()
        .and_then(|id| state.db.get_project(id).ok().flatten());
    let request = AcpTurnRequest {
        chat_id: session_id.to_string(),
        agent_id,
        model: Some(model),
        project,
        workspace_override: Some(resolve_chat_workspace(&state.db, &chat, &settings)),
        branch: chat.branch.clone(),
        extra_dirs: Vec::new(),
        history: vec![prompt],
        context_block: build_orchestrator_context_block(state).await,
        settings,
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };

    let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(128);
    // why: dropping the sender reads as a cancel, so it has to live as long as the turn.
    let (cancel_tx, cancel_rx) = oneshot::channel();
    let retarget = {
        let state = state.clone();
        move || async move { retarget_wakeup(&state).await }
    };
    let _turn = state.orchestrator.begin_local_turn().await;
    let turn = tokio::spawn(fallback::run_turn_with_fallback(
        state.clone(),
        request,
        tx,
        cancel_rx,
        retarget,
    ));

    let collect = async {
        let mut text = String::new();
        let mut error = None;
        let mut after_tool_call = false;
        while let Some(event) = rx.recv().await {
            match event {
                AcpStreamEvent::Delta(delta) => {
                    let delta = with_paragraph_break(delta, &mut after_tool_call, &text);
                    text.push_str(&delta);
                }
                AcpStreamEvent::ToolCall(_) => after_tool_call = true,
                AcpStreamEvent::Error(e) => error = Some(e),
                _ => {}
            }
        }
        (text, error)
    };
    tokio::pin!(collect);

    let limit = state.orchestrator.wakeup_turn_limit;
    let Ok((text, error)) = tokio::time::timeout(limit, &mut collect).await else {
        let _ = cancel_tx.send(());
        collect.await;
        let _ = turn.await;
        return Err(format!("stopped after {}s", limit.as_secs()));
    };
    let outcome = turn.await.map_err(|e| format!("turn aborted: {e}"))?;
    match error {
        Some(e) => Err(e),
        None => outcome.result.map(|()| text.trim().to_string()),
    }
}

async fn retarget_wakeup(state: &AppState) -> Option<Retarget> {
    let (agent_id, model) = resolve_orchestrator_dispatcher_agent_and_model(&state.db);
    if LimitProvider::from_agent(&agent_id)
        .is_some_and(|p| provider_limits::is_exhausted(&state.db, p))
    {
        return None;
    }
    Some(Retarget {
        agent_id,
        model,
        context_block: build_orchestrator_context_block(state).await,
    })
}
