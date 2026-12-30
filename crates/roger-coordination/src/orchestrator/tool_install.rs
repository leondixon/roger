use super::routes::merges::api_merge_task;
use super::routes::tasks::api_resume_task;
use super::store;
use super::terminal_card::{TerminalCardError, UiOnly};
use super::types::{MergeCheckState, OrchTask, OrchTaskStatus};
use crate::state::AppState;
use crate::worker::protocol::{WorkerNodeStatus, WorkerNodeView};
use axum::body::{to_bytes, Bytes};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use roger_protocol::{
    tool_fix_for_error, AfterInstall, InstallToolReq, StartTerminalCardReq, TerminalAction,
    TerminalCard, TerminalTarget, ToolId, ToolInstall,
};

const LOCAL_MACHINE: &str = "local";
const MAX_ERROR_BODY: usize = 64 * 1024;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/machines/{machine}/tools/{tool}/install", post(install))
}

async fn install(
    _: UiOnly,
    State(state): State<AppState>,
    Path((machine, slug)): Path<(String, String)>,
    Json(req): Json<InstallToolReq>,
) -> Response {
    match start(&state, &machine, &slug, req).await {
        Ok(card) => Json(card).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn start(
    state: &AppState,
    machine: &str,
    slug: &str,
    req: InstallToolReq,
) -> Result<TerminalCard, TerminalCardError> {
    let tool = ToolId::parse(slug).ok_or_else(|| {
        TerminalCardError::Invalid(format!("Roger doesn't know how to install '{slug}'."))
    })?;
    let install = plan(tool, &req);
    let target = if machine == LOCAL_MACHINE {
        TerminalTarget::Local
    } else {
        let (_, _, view) = state
            .workers
            .lookup_worker_for_terminal(state, machine)
            .map_err(TerminalCardError::NotFound)?;
        ensure_installs(&view, &install)?;
        TerminalTarget::Worker { node_id: view.id }
    };
    let source = match &req.then {
        Some(next) => {
            let task = store::get_task(&state.db, next.task_id())
                .map_err(TerminalCardError::Failed)?
                .ok_or_else(|| TerminalCardError::NotFound("That thread is gone.".into()))?;
            if !is_waiting(&task, next, tool, &target) {
                return Err(TerminalCardError::Conflict(format!(
                    "This thread is no longer waiting for {}.",
                    tool.name()
                )));
            }
            Some(task)
        }
        None => None,
    };
    let action = TerminalAction::InstallTool {
        tool,
        install,
        then: req.then.into_iter().collect(),
    };
    let size = StartTerminalCardReq {
        cols: req.cols,
        rows: req.rows,
    };
    state
        .terminal_cards
        .run_install(state, target, source.as_ref(), action, size)
        .await
}

fn plan(tool: ToolId, req: &InstallToolReq) -> ToolInstall {
    let retries_agent = matches!(req.then, Some(AfterInstall::RetryThread { .. }));
    // why: Claude Code runs on Node.js, so a thread needs both before it can start.
    let needs_both = retries_agent && matches!(tool, ToolId::Node | ToolId::ClaudeCode);
    let tools = if needs_both && !req.sign_in_only {
        vec![ToolId::Node, ToolId::ClaudeCode]
    } else {
        vec![tool]
    };
    ToolInstall {
        sign_in: tools.iter().any(|tool| tool.can_sign_in()),
        tools,
    }
}

fn ensure_installs(view: &WorkerNodeView, install: &ToolInstall) -> Result<(), TerminalCardError> {
    let name = &view.name;
    let refusal = if !view.enabled || view.status == WorkerNodeStatus::Offline {
        format!("{name} is offline. Bring it back online, then try again.")
    } else if !view.capabilities.supports_terminal {
        format!(
            "Terminals are off on {name}. Run this there: {}",
            install.command_text()
        )
    } else if !view.capabilities.supports_tool_install {
        format!("Update {name} to install from here.")
    } else {
        return Ok(());
    };
    Err(TerminalCardError::Conflict(refusal))
}

fn is_waiting(
    task: &OrchTask,
    next: &AfterInstall,
    tool: ToolId,
    target: &TerminalTarget,
) -> bool {
    let machine = match target {
        TerminalTarget::Worker { node_id } => Some(node_id.as_str()),
        _ => None,
    };
    match next {
        AfterInstall::RunMergeAgain { .. } => {
            !task.merge_queued
                && task.merge_blocker.is_some()
                && task.merge_check.as_ref().is_some_and(|check| {
                    check.state == MergeCheckState::Unavailable
                        && check.missing_tool.as_ref().is_some_and(|missing| {
                            missing.tool == tool && missing.node_id.as_deref() == machine
                        })
                })
        }
        AfterInstall::RetryThread { .. } => {
            let runs_on = task
                .node_id
                .as_deref()
                .map(str::trim)
                .filter(|node| !node.is_empty() && *node != LOCAL_MACHINE);
            task.status == OrchTaskStatus::Failed
                && runs_on == machine
                && task
                    .error
                    .as_deref()
                    .and_then(tool_fix_for_error)
                    .is_some_and(|fix| fix.tool == tool)
        }
    }
}

pub(super) async fn carry_on(
    state: &AppState,
    target: &TerminalTarget,
    tool: ToolId,
    then: Vec<AfterInstall>,
) {
    match target {
        TerminalTarget::Worker { node_id } => {
            // why: a thread is only sent to a worker whose last report says its agent works.
            if let Err(e) = state.workers.test_node(state, node_id).await {
                eprintln!("[tool_install] could not check {node_id} again: {e}");
            }
        }
        _ => crate::runtime::engine_probe::forget_engine("claude"),
    }
    for next in then {
        let id = next.task_id().to_string();
        let task = match store::get_task(&state.db, &id) {
            Ok(Some(task)) => task,
            Ok(None) => continue,
            Err(e) => {
                eprintln!("[tool_install] could not load {id}: {e}");
                continue;
            }
        };
        if !is_waiting(&task, &next, tool, target) {
            continue;
        }
        let response = match next {
            AfterInstall::RunMergeAgain { .. } => {
                api_merge_task(State(state.clone()), Path(id.clone()), Bytes::new()).await
            }
            AfterInstall::RetryThread { .. } => {
                api_resume_task(State(state.clone()), Path(id.clone()), Bytes::new()).await
            }
        };
        if !response.status().is_success() {
            let status = response.status();
            let body = to_bytes(response.into_body(), MAX_ERROR_BODY)
                .await
                .unwrap_or_default();
            eprintln!(
                "[tool_install] {id} did not carry on ({status}): {}",
                String::from_utf8_lossy(&body)
            );
        }
    }
}
