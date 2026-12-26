use super::fallback;
use super::activity_summary;
use super::artifact_side_chat;
use super::blockers;
use super::linear_blockers;
use super::review_jobs::{self, ReviewJob};
use super::bus::{
    ensure_active_orchestrator_chat, has_remaining_pending_gates, infer_model_tier_for_task,
    normalize_routing_tier, resolve_agent_for_model_switch, resolve_model_for_tier,
    resolve_orchestrator_agent_and_model, resolve_orchestrator_dispatcher_agent_and_model,
    resolve_orchestrator_sub_agent_and_model,
};
use super::runner::{
    continue_task_turn, drain_queued_messages, ensure_task_worktree, resolve_task_workspace,
    send_or_queue_task_message, spawn_resolution_turn, spawn_task_turn_with_attachments,
    OUTSIDE_WORKTREE_REFUSAL, PROJECT_FOLDER_MISSING,
};
use super::plan_change_summary::{self, ChangeSummaryError, ChangeSummaryRequest};
use super::plan_explainer;
use super::plan_replies;
use super::plan_side_chat;
use super::standalone_chat;
use super::status_refs;
use super::settle::{
    close_handed_back_turn, close_task, resume_shipping, settle_finished_task,
    settle_interrupted_checks, settle_legacy_completed, status_without_merge,
    summary_without_resolution_note,
};
use super::store::{
    self, CreateOrchAnnotationParams, CreateOrchRoutingFeedbackParams, CreateOrchTaskParams,
    UpdateOrchAnnotationParams, UpdateOrchArtifactParams, UpdateOrchTaskParams,
};
use super::media_snapshot;
use super::subthreads;
use super::sleep::stop_thread_processes;
use super::waits::{self, WaitRule};
use super::types::{
    cap_text, compact_single_line, AfterResolve, ConflictResolution, OrchArtifact,
    AutonomyMode, LoopPhase, LoopStopReason, OrchArtifactAnnotation, OrchDecision, OrchEvent,
    OrchLoopConfig, OrchLoopState, OrchTask, OrchTaskStatus, StartTaskTestRunReq,
    TaskRunTargetsResponse,
};
use crate::coordination::sandbox;
use crate::http::ws::ServerEvent;
use crate::http::workspace::stream_file_range;
use crate::http::AppState;
use crate::models::{Attachment, ChangeGuideResponse, GitDiffResponse, RankingState, UpdateChatReq};
use crate::workspace::{
    git_diff::{
        self, MergeBlockerCode, MergeBlockerInfo, MergeStrategy, MergeWorktreeError,
        MergeWorktreeOptions, MergeWorktreeResult,
    },
    markdown_files, review_ranking,
    terminal::{
        is_shell_script_artifact, resolve_script_interpreter, write_temp_shell_script,
    },
};
use base64::Engine;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::future::Future;
use std::path::{Component, Path as FsPath, PathBuf};
use std::pin::Pin;
use std::time::Duration;

const MAX_FILE_READ_BYTES: usize = 512 * 1024;
const MAX_PREVIEW_BYTES: u64 = 5 * 1024 * 1024;
pub(super) const MAX_IMAGE_READ_BYTES: u64 = 25 * 1024 * 1024;
pub(super) const MAX_ARTIFACT_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

/// Dedicated CSP for isolated HTML mockup previews served over HTTP so `<iframe sandbox="allow-scripts">`
/// does not inherit the parent app's strict `script-src 'self'` policy (which blocks inline `<script>`
/// inside `iframe[srcdoc]`). Enforces an opaque origin (`sandbox allow-scripts`, no `allow-same-origin`)
/// and blocks fetch, XHR and WebSocket (`connect-src 'none'`). Remote scripts, styles, images and
/// fonts still load, so it does not stop a mockup from sending data out in their URLs.
pub const MOCKUP_PREVIEW_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' data: blob: http: https:; style-src 'unsafe-inline' data: blob: http: https:; img-src data: blob: http: https:; media-src data: blob: http: https:; font-src data: blob: http: https:; connect-src 'none'";

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn blocker_err_resp(
    status: StatusCode,
    msg: impl Into<String>,
    blocker: MergeBlockerInfo,
) -> Response {
    (
        status,
        Json(json!({
            "error": msg.into(),
            "blocker": blocker,
        })),
    )
        .into_response()
}

pub fn orchestrator_router() -> Router<AppState> {
    Router::new()
        .merge(super::slack_threads::router())
        .route("/api/orchestrator", get(api_get_orchestrator))
        .route(
            "/api/orchestrator/repo-activity",
            get(api_get_orchestrator_repo_activity),
        )
        .route("/api/orchestrator/reset", post(api_reset_orchestrator))
        .route("/api/orchestrator/status", get(api_get_status))
        .route(
            "/api/orchestrator/worktrees/orphans",
            get(api_list_orphan_worktrees),
        )
        .route(
            "/api/orchestrator/worktrees/prune",
            post(api_prune_orphan_worktrees),
        )
        .route("/api/orchestrator/tasks", get(api_list_tasks))
        .route(
            "/api/orchestrator/tasks/{id}",
            get(api_get_task).delete(api_delete_task),
        )
        .route(
            "/api/orchestrator/tasks/{id}/cancel",
            post(api_cancel_task),
        )
        .route("/api/orchestrator/tasks/{id}/stop", post(api_stop_task))
        .route(
            "/api/orchestrator/tasks/{id}/resume",
            post(api_resume_task),
        )
        .route(
            "/api/orchestrator/tasks/{id}/start-now",
            post(api_start_task_now),
        )
        .route(
            "/api/orchestrator/tickets/waves",
            get(api_get_ticket_waves),
        )
        .route(
            "/api/orchestrator/tickets/spawn",
            post(api_spawn_ticket_batch),
        )
        .route(
            "/api/orchestrator/tasks/{id}/blockers",
            post(api_block_task),
        )
        .route(
            "/api/orchestrator/tasks/{id}/unblock",
            post(api_unblock_task),
        )
        .route(
            "/api/orchestrator/tasks/{id}/autonomy",
            post(api_set_task_autonomy),
        )
        .route(
            "/api/orchestrator/tasks/{id}/loop",
            post(api_set_task_loop),
        )
        .route(
            "/api/orchestrator/tasks/{id}/loop/stop",
            post(api_stop_task_loop),
        )
        .route(
            "/api/orchestrator/tasks/{id}/send",
            post(api_send_task_message),
        )
        .route(
            "/api/orchestrator/tasks/{id}/queued-messages/drain",
            post(api_drain_queued_messages),
        )
        .route(
            "/api/orchestrator/tasks/{id}/queued-messages/{message_id}",
            patch(api_update_queued_message).delete(api_delete_queued_message),
        )
        .route(
            "/api/orchestrator/tasks/{id}/spawn-followup",
            post(api_spawn_followup_task),
        )
        .route(
            "/api/orchestrator/tasks/{id}/merge",
            post(api_merge_task).delete(api_cancel_queued_merge),
        )
        .route(
            "/api/orchestrator/tasks/{id}/merge-check",
            post(api_check_task_merge),
        )
        .route(
            "/api/orchestrator/tasks/{id}/accept",
            post(api_accept_task),
        )
        .route(
            "/api/orchestrator/tasks/{id}/run-targets",
            get(api_task_run_targets),
        )
        .route(
            "/api/orchestrator/tasks/{id}/run-test",
            get(api_task_get_test_run)
                .post(api_task_start_test_run)
                .delete(api_task_stop_test_run),
        )
        .route(
            "/api/orchestrator/tasks/{id}/run-test/{run_id}",
            delete(api_task_stop_test_run_by_id),
        )
        .route("/api/orchestrator/tasks/{id}/diff", get(api_task_diff))
        .route("/api/orchestrator/tasks/{id}/file", get(api_task_file))
        .route("/api/orchestrator/tasks/{id}/image", get(api_task_image))
        .route("/api/orchestrator/tasks/{id}/guide", get(api_task_guide))
        .route("/api/orchestrator/tasks/{id}/guide/generate", post(api_task_guide_generate))
        .route(
            "/api/orchestrator/tasks/{id}/activity-summary",
            get(api_task_activity_summary),
        )
        .route(
            "/api/orchestrator/tasks/{id}/routing-feedback",
            post(api_create_task_routing_feedback),
        )
        .route(
            "/api/orchestrator/routing-feedback",
            get(api_list_routing_feedback).delete(api_clear_routing_feedback),
        )
        .route(
            "/api/orchestrator/routing-feedback/{id}",
            delete(api_delete_routing_feedback),
        )
        .route(
            "/api/orchestrator/artifacts/{id}",
            get(api_get_artifact).patch(api_update_artifact),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/revisions",
            get(api_list_artifact_revisions),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/change-summary",
            post(api_artifact_change_summary),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/revisions/{version}/restore",
            post(api_restore_artifact_revision),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/annotations",
            get(api_list_artifact_annotations).post(api_create_artifact_annotation),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/annotations/mark-sent",
            post(api_mark_artifact_annotations_sent),
        )
        .route(
            "/api/orchestrator/annotations/{id}",
            patch(api_update_artifact_annotation).delete(api_delete_artifact_annotation),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/still",
            get(api_artifact_still),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/preview",
            get(api_artifact_preview),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/content",
            get(api_artifact_content),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/media",
            get(api_artifact_media),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/download",
            get(api_artifact_download),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/run-terminal",
            post(api_artifact_run_terminal),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats",
            get(artifact_side_chat::api_list_side_chats)
                .post(artifact_side_chat::api_create_side_chat),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats/{chat_id}",
            patch(artifact_side_chat::api_patch_side_chat),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats/{chat_id}/stream",
            post(artifact_side_chat::api_stream_side_chat),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats/{chat_id}/edits/{edit_id}/undo",
            post(artifact_side_chat::api_undo_side_chat_edit),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats/{chat_id}/apply",
            post(artifact_side_chat::api_apply_side_chat),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats/{chat_id}/send-to-thread",
            post(artifact_side_chat::api_send_side_chat_to_thread),
        )
        .route(
            "/api/orchestrator/artifacts/{id}/side-chats/{chat_id}/discard",
            post(artifact_side_chat::api_discard_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/resolve",
            post(api_resolve_decision),
        )
        .route(
            "/api/orchestrator/decisions/{id}/dismiss",
            post(api_dismiss_decision),
        )
        .route(
            "/api/orchestrator/decisions/{id}/continue",
            post(api_continue_results),
        )
        .route(
            "/api/orchestrator/decisions/{id}/explainer/retry",
            post(api_retry_plan_explainer),
        )
        .route(
            "/api/orchestrator/tasks/{id}/show-results",
            post(api_show_results),
        )
        .route(
            "/api/orchestrator/decisions/{id}/chat",
            get(super::decision_chat::api_list_decision_chat)
                .post(super::decision_chat::api_stream_decision_chat)
                .delete(super::decision_chat::api_clear_decision_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/replies",
            post(plan_replies::api_create_plan_replies),
        )
        .route(
            "/api/orchestrator/decisions/{id}/replies/note",
            post(plan_replies::api_create_plan_note),
        )
        .route(
            "/api/orchestrator/plan-replies/{id}/messages",
            post(plan_replies::api_send_plan_reply_message),
        )
        .route(
            "/api/orchestrator/plan-replies/{id}/retry",
            post(plan_replies::api_retry_plan_reply),
        )
        .route(
            "/api/orchestrator/plan-replies/{id}/apply",
            post(plan_replies::api_apply_plan_reply),
        )
        .route(
            "/api/orchestrator/plan-replies/{id}/dismiss",
            post(plan_replies::api_dismiss_plan_reply),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats",
            get(plan_side_chat::api_list_side_chats).post(plan_side_chat::api_create_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}",
            patch(plan_side_chat::api_patch_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/stream",
            post(plan_side_chat::api_stream_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/edits/{edit_id}/undo",
            post(plan_side_chat::api_undo_side_chat_edit),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/merge",
            post(plan_side_chat::api_merge_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/discard",
            post(plan_side_chat::api_discard_side_chat),
        )
        .merge(standalone_chat::router())
}

#[derive(Debug, Deserialize, Default)]
struct PathQuery {
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize, Default)]
struct GuideQuery {
    scope: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct ActivitySummaryQuery {
    #[serde(default)]
    refresh: bool,
}

#[derive(Debug, Deserialize)]
pub struct ResolveDecisionBody {
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub option_id: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub resume: Option<bool>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ContinueResultsBody {
    #[serde(default)]
    pub picked_ids: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ResumeTaskBody {
    #[serde(default)]
    pub prompt: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SendTaskMessageBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateQueuedMessageBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Option<Vec<Attachment>>,
}

#[derive(Debug, Deserialize)]
pub struct SpawnFollowupTaskBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub action_id: Option<String>,
    /// Titles of the other items being started from the same card.
    #[serde(default)]
    pub sibling_titles: Vec<String>,
    #[serde(default)]
    pub start_in_plan_mode: Option<bool>,
    #[serde(default)]
    pub model_tier: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SafeReadFileResponse {
    pub path: String,
    pub display_path: String,
    pub content: String,
    pub truncated: bool,
}

pub enum SafeFileError {
    BadRequest(String),
    Forbidden(String),
    NotFound(String),
    Internal(String),
}

pub fn resolve_safe_workspace_path(
    workspace: &FsPath,
    requested: &str,
) -> Result<(PathBuf, String), SafeFileError> {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return Err(SafeFileError::BadRequest("path is required".to_string()));
    }
    if trimmed.contains('\0') {
        return Err(SafeFileError::BadRequest("invalid path".to_string()));
    }
    let req_path = FsPath::new(trimmed);
    for comp in req_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SafeFileError::Forbidden(
                "Path traversal outside task workspace is not allowed".to_string(),
            ));
        }
    }

    let canon_root = std::fs::canonicalize(workspace)
        .map_err(|e| SafeFileError::Internal(format!("Workspace unavailable: {e}")))?;
    let candidate = if req_path.is_absolute() {
        req_path.to_path_buf()
    } else {
        canon_root.join(req_path)
    };
    let canon_target = std::fs::canonicalize(&candidate).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SafeFileError::NotFound(format!("File not found: {trimmed}"))
        } else {
            SafeFileError::Internal(format!("Failed to access file: {e}"))
        }
    })?;

    if !canon_target.starts_with(&canon_root) {
        return Err(SafeFileError::Forbidden(
            "Path escapes task workspace".to_string(),
        ));
    }
    let meta = std::fs::metadata(&canon_target)
        .map_err(|e| SafeFileError::Internal(format!("Failed to read file metadata: {e}")))?;
    if !meta.is_file() {
        return Err(SafeFileError::BadRequest(format!(
            "Not a regular file: {trimmed}"
        )));
    }
    let display_path = canon_target
        .strip_prefix(&canon_root)
        .unwrap_or(&canon_target)
        .to_string_lossy()
        .replace('\\', "/");
    Ok((canon_target, display_path))
}

pub fn read_safe_workspace_text(
    workspace: &FsPath,
    requested: &str,
) -> Result<SafeReadFileResponse, SafeFileError> {
    let (resolved, display_path) = resolve_safe_workspace_path(workspace, requested)?;
    read_text_file(&resolved, display_path)
}

fn read_text_file(
    resolved: &FsPath,
    display_path: String,
) -> Result<SafeReadFileResponse, SafeFileError> {
    let bytes = std::fs::read(resolved)
        .map_err(|e| SafeFileError::Internal(format!("Failed to read file: {e}")))?;
    let truncated = bytes.len() > MAX_FILE_READ_BYTES;
    let slice = if truncated {
        &bytes[..MAX_FILE_READ_BYTES]
    } else {
        &bytes[..]
    };
    let content = String::from_utf8_lossy(slice).to_string();
    Ok(SafeReadFileResponse {
        path: display_path.clone(),
        display_path,
        content,
        truncated,
    })
}

pub fn write_safe_workspace_text(
    workspace: &FsPath,
    requested: &str,
    content: &str,
) -> Result<String, SafeFileError> {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return Err(SafeFileError::BadRequest("path is required".to_string()));
    }
    if trimmed.contains('\0') {
        return Err(SafeFileError::BadRequest("invalid path".to_string()));
    }
    let req_path = FsPath::new(trimmed);
    for comp in req_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SafeFileError::Forbidden(
                "Path traversal outside task workspace is not allowed".to_string(),
            ));
        }
    }
    let canon_root = std::fs::canonicalize(workspace)
        .map_err(|e| SafeFileError::Internal(format!("Workspace unavailable: {e}")))?;
    let candidate = if req_path.is_absolute() {
        req_path.to_path_buf()
    } else {
        canon_root.join(req_path)
    };
    let canon_target = if candidate.exists() {
        let resolved = std::fs::canonicalize(&candidate)
            .map_err(|e| SafeFileError::Internal(format!("Failed to access file: {e}")))?;
        if !resolved.starts_with(&canon_root) {
            return Err(SafeFileError::Forbidden(
                "Path escapes task workspace".to_string(),
            ));
        }
        let meta = std::fs::metadata(&resolved)
            .map_err(|e| SafeFileError::Internal(format!("Failed to read file metadata: {e}")))?;
        if !meta.is_file() {
            return Err(SafeFileError::BadRequest(format!(
                "Not a regular file: {trimmed}"
            )));
        }
        resolved
    } else {
        let parent = candidate.parent().ok_or_else(|| {
            SafeFileError::BadRequest(format!("Invalid file path: {trimmed}"))
        })?;
        let canon_parent = std::fs::canonicalize(parent).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                SafeFileError::NotFound(format!("Parent directory not found: {trimmed}"))
            } else {
                SafeFileError::Internal(format!("Failed to access parent directory: {e}"))
            }
        })?;
        if !canon_parent.starts_with(&canon_root) {
            return Err(SafeFileError::Forbidden(
                "Path escapes task workspace".to_string(),
            ));
        }
        let file_name = candidate.file_name().ok_or_else(|| {
            SafeFileError::BadRequest(format!("Invalid file name: {trimmed}"))
        })?;
        canon_parent.join(file_name)
    };

    std::fs::write(&canon_target, content.as_bytes())
        .map_err(|e| SafeFileError::Internal(format!("Failed to write file: {e}")))?;
    let display_path = canon_target
        .strip_prefix(&canon_root)
        .unwrap_or(&canon_target)
        .to_string_lossy()
        .replace('\\', "/");
    Ok(display_path)
}

pub(super) fn image_content_type(path: &FsPath) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

impl SafeFileError {
    fn into_parts(self) -> (StatusCode, String) {
        match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Self::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            Self::NotFound(m) => (StatusCode::NOT_FOUND, m),
            Self::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        }
    }
}

fn map_safe_file_err(err: SafeFileError) -> Response {
    let (status, message) = err.into_parts();
    err_resp(status, message)
}

fn spawn_background_repo_reindex(state: &AppState, project_id: Option<&str>) {
    let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let Ok(Some(project)) = state.db.get_project(pid) else {
        return;
    };
    let trimmed = project.path.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    let state_clone = state.clone();
    tokio::spawn(async move {
        let pid = project.id.clone();
        let name = project.name.clone();
        let path = PathBuf::from(trimmed);
        let built = tokio::task::spawn_blocking(move || {
            crate::workspace::repo_index::build_repo_index(&pid, &name, &path)
        })
        .await;
        if let Ok(Ok(index)) = built {
            if state_clone.db.upsert_repo_index(&index).is_ok() {
                state_clone
                    .events
                    .publish(ServerEvent::RepoIndexUpdated(index));
            }
        }
    });
}

async fn collect_live_task_activity(
    state: &AppState,
    tasks: &[OrchTask],
) -> serde_json::Value {
    let transcripts = state.orchestrator.snapshot_live_transcripts().await;
    let mut map = serde_json::Map::new();

    // Collect worktree paths for running/attention tasks so we can inspect git modified & added files.
    let worktree_targets: Vec<(String, PathBuf, Option<String>)> = tasks
        .iter()
        .filter(|t| {
            matches!(
                t.status,
                OrchTaskStatus::Running
                    | OrchTaskStatus::Testing
                    | OrchTaskStatus::NeedsDecision
                    | OrchTaskStatus::NeedsApproval
            )
        })
        .filter_map(|t| {
            let wt = t.worktree_path.as_deref()?.trim();
            if wt.is_empty() {
                None
            } else {
                Some((t.id.clone(), PathBuf::from(wt), t.base_branch.clone()))
            }
        })
        .collect();

    let changes_by_task: std::collections::HashMap<
        String,
        crate::workspace::repo_index::WorktreeFileChanges,
    > = if worktree_targets.is_empty() {
        std::collections::HashMap::new()
    } else {
        tokio::task::spawn_blocking(move || {
            let mut res = std::collections::HashMap::new();
            for (tid, path, base_branch) in worktree_targets {
                let changes = crate::workspace::repo_index::list_worktree_file_changes(
                    &path,
                    base_branch.as_deref(),
                );
                if !changes.modified_files.is_empty() || !changes.added_files.is_empty() {
                    res.insert(tid, changes);
                }
            }
            res
        })
        .await
        .unwrap_or_default()
    };

    for task in tasks {
        let is_live_or_waiting = matches!(
            task.status,
            OrchTaskStatus::Running
                | OrchTaskStatus::Testing
                | OrchTaskStatus::NeedsDecision
                | OrchTaskStatus::NeedsApproval
        );
        if !is_live_or_waiting {
            continue;
        }
        let transcript = transcripts.get(&task.id);
        let wt_changes = changes_by_task.get(&task.id);
        let modified = wt_changes
            .map(|c| c.modified_files.clone())
            .unwrap_or_default();
        let added = wt_changes
            .map(|c| c.added_files.clone())
            .unwrap_or_default();
        let mut tool_calls = transcript
            .map(|tr| tr.tool_calls.clone())
            .unwrap_or_else(|| {
                // Fall back to persisted tool calls from the latest assistant turn if transcript is empty
                store::list_task_messages(&state.db, &task.id)
                    .ok()
                    .and_then(|msgs| {
                        msgs.into_iter()
                            .rev()
                            .find(|m| !m.tool_calls.is_empty())
                            .map(|m| m.tool_calls)
                    })
                    .unwrap_or_default()
            });
        // why: outputs can hold megabytes of screenshots that no activity view renders.
        for call in &mut tool_calls {
            call.output = None;
        }

        if !tool_calls.is_empty() || !modified.is_empty() || !added.is_empty() || transcript.is_some() {
            map.insert(
                task.id.clone(),
                json!({
                    "activity": transcript.map(|tr| tr.activity.clone()).unwrap_or_else(|| task.current_activity.clone().unwrap_or_default()),
                    "tool_calls": tool_calls,
                    "modified_files": modified,
                    "added_files": added,
                }),
            );
        }
    }

    serde_json::Value::Object(map)
}

async fn api_get_orchestrator_repo_activity(State(state): State<AppState>) -> Response {
    let tasks = store::list_tasks(&state.db, None, None, None).unwrap_or_default();
    let task_activity = collect_live_task_activity(&state, &tasks).await;
    Json(json!({ "task_activity": task_activity })).into_response()
}

async fn api_get_orchestrator(State(state): State<AppState>) -> Response {
    let (chat, created) = match ensure_active_orchestrator_chat(&state).await {
        Ok(res) => res,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if created {
        state.events.publish(ServerEvent::ChatUpdated(chat.clone()));
    }
    let tasks = store::list_tasks(&state.db, None, None, None).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, None).unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, None).unwrap_or_default();
    let events = store::list_events(&state.db, 200).unwrap_or_default();
    let live_task_activity = collect_live_task_activity(&state, &tasks).await;
    let pending_permissions = state.acp_manager.list_pending_permissions().await;
    let pending_approvals = state.approval_gate.list_pending().await;

    Json(json!({
        "chat": chat,
        "tasks": tasks,
        "decisions": decisions,
        "artifacts": artifacts,
        "pending_permissions": pending_permissions,
        "pending_approvals": pending_approvals,
        "events": events,
        "live_task_activity": live_task_activity,
        "plan_replies": plan_replies::list_for_snapshot(&state.db),
        "plan_side_chats": plan_side_chat::list_for_snapshot(&state.db),
        "standalone_chats": standalone_chat::list_for_snapshot(&state.db),
    }))
    .into_response()
}

async fn api_reset_orchestrator(State(state): State<AppState>) -> Response {
    let _guard = state.orchestrator.orch_chat_lock.lock().await;
    let previous = match state.db.get_active_orchestrator_chat() {
        Ok(prev) => prev,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let previous_chat_id = previous.as_ref().map(|c| c.id.clone());

    if let Some(prev) = previous {
        if let Some(entry) = state.active_streams.lock().await.remove(&prev.id) {
            if let Some(cancel) = entry.cancel_tx {
                let _ = cancel.send(());
            }
        }
        if let Ok(Some(archived)) = state.db.update_chat(
            &prev.id,
            UpdateChatReq {
                archived: Some(true),
                ..Default::default()
            },
        ) {
            state.events.publish(ServerEvent::ChatUpdated(archived));
        }
    }

    let (agent_id, model) = resolve_orchestrator_dispatcher_agent_and_model(&state.db);
    let chat = match state.db.create_orchestrator_chat(&agent_id, &model) {
        Ok(c) => c,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state.events.publish(ServerEvent::ChatUpdated(chat.clone()));

    Json(json!({
        "chat": chat,
        "previous_chat_id": previous_chat_id,
    }))
    .into_response()
}

async fn api_list_tasks(State(state): State<AppState>) -> Response {
    match store::list_tasks(&state.db, None, None, None) {
        Ok(tasks) => Json(json!({ "tasks": tasks })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_get_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let messages =
        store::list_task_messages_without_tool_payloads(&state.db, &id).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, Some(&id)).unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, Some(&id)).unwrap_or_default();
    Json(json!({
        "task": task,
        "messages": messages,
        "decisions": decisions,
        "artifacts": artifacts,
    }))
    .into_response()
}

fn stopped_loop_state_for(
    task: &OrchTask,
    reason: LoopStopReason,
) -> Option<Option<OrchLoopState>> {
    let has_active_config = task
        .loop_config
        .as_ref()
        .is_some_and(OrchLoopConfig::is_active);
    let current = task.loop_state.as_ref();
    let is_active_loop = match current {
        Some(state) => state.phase != LoopPhase::Stopped,
        None => has_active_config,
    };
    if !is_active_loop {
        return None;
    }
    let mut next = current.cloned().unwrap_or_else(OrchLoopState::initial_running);
    next.phase = LoopPhase::Stopped;
    next.stop_after_current = false;
    next.stop_reason = Some(reason);
    Some(Some(next))
}

pub async fn cancel_task_impl(state: &AppState, id: &str) -> Result<Option<super::types::OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    let stopped_loop_state = stopped_loop_state_for(&task, LoopStopReason::Cancelled);
    let leftovers = state.acp_manager.snapshot_chat_processes(id).await;
    state.test_runner.stop_task_run(state, id, None).await;
    state.orchestrator.stop_active_task(id).await;
    state.orchestrator.clear_queued_merge_state(id).await;
    let _ = store::clear_queued_messages(&state.db, id);
    let _ = store::set_queue_reason(&state.db, id, None);
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Cancelled),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            loop_state: stopped_loop_state,
            ..Default::default()
        },
    )?;
    if let Some(ref task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskCancelled {
                task_id: task.id.clone(),
                title: task.title.clone(),
            },
        );
    }
    blockers::settle(state, id);
    state
        .acp_manager
        .terminate_chat_processes(id, leftovers)
        .await;
    if let (Some(node_id), Some(project_id), Some(branch)) = (
        task.node_id.clone(),
        task.project_id.clone(),
        task.branch.clone(),
    ) {
        let workers = state.workers.clone();
        tokio::spawn(async move {
            let _ = workers
                .cleanup_remote_worktree(&node_id, &project_id, &branch)
                .await;
        });
    }
    Ok(updated)
}

async fn api_cancel_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match subthreads::cancel_with_subthreads(&state, &id).await {
        Ok(Some(task)) => Json(task).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Interrupts the current turn but leaves the task resumable, unlike `cancel_task_impl`.
/// The returned flag says whether a live turn was actually interrupted.
pub async fn stop_task_impl(
    state: &AppState,
    id: &str,
) -> Result<Option<(super::types::OrchTask, bool)>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    if let Some(resolution) = without_auto_merge(&task) {
        store::update_task(
            &state.db,
            id,
            UpdateOrchTaskParams {
                conflict_resolution: Some(Some(resolution)),
                ..Default::default()
            },
        )?;
    }
    let stopped = state.orchestrator.stop_active_task(id).await;
    let merging = task.merge_in_progress || state.orchestrator.is_merge_active(id).await;
    if !merging {
        state.orchestrator.clear_queued_merge_state(id).await;
    }
    let should_pause = matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval | OrchTaskStatus::Queued
    );
    let testing = task.status == OrchTaskStatus::Testing;
    let stopped_loop_state = stopped_loop_state_for(&task, LoopStopReason::UserStopped);
    if !should_pause && (!task.merge_queued || merging) {
        let mut current_task = task;
        if let Some(loop_state) = stopped_loop_state {
            if let Some(updated) = store::update_task(
                &state.db,
                id,
                UpdateOrchTaskParams {
                    loop_state: Some(loop_state),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
                current_task = updated;
            }
        }
        if testing {
            let settled = settle_finished_task(state, id, None).await?;
            return Ok(Some((settled.unwrap_or(current_task), stopped)));
        }
        return Ok(Some((current_task, stopped)));
    }
    if should_pause {
        let _ = store::set_queue_reason(&state.db, id, None);
    }
    let next_status = if should_pause {
        Some(OrchTaskStatus::Paused)
    } else {
        (task.status == OrchTaskStatus::Shipping).then(|| status_without_merge(state, &task))
    };
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: next_status,
            current_activity: Some(should_pause.then(|| "Stopped".to_string())),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            loop_state: stopped_loop_state,
            ..Default::default()
        },
    )?;
    let Some(updated) = updated else {
        return Ok(None);
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    if testing {
        let settled = settle_finished_task(state, id, None).await?;
        return Ok(Some((settled.unwrap_or(updated), stopped)));
    }
    Ok(Some((updated, stopped)))
}

async fn api_stop_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match subthreads::stop_with_subthreads(&state, &id).await {
        Ok(Some((task, _))) => Json(task).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) const DEFAULT_RESUME_PROMPT: &str = "The previous turn was paused or interrupted. Please review your recent messages and progress in this workspace and continue from where you left off.";

/// The UI reports every 500 as a fault to fix, so refusals the user has to act on must not be one.
fn turn_start_error_status(error: &str) -> StatusCode {
    if error.contains("already running")
        || error.starts_with(PROJECT_FOLDER_MISSING)
        || error.starts_with(OUTSIDE_WORKTREE_REFUSAL)
    {
        StatusCode::CONFLICT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

async fn api_resume_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let resume_body: ResumeTaskBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            ResumeTaskBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return err_resp(
                        StatusCode::BAD_REQUEST,
                        format!("Invalid resume request body: {e}"),
                    )
                }
            }
        };

    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if let Some(refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    if task.status == OrchTaskStatus::Queued
        && (task.queue_reason.is_some() || task.compute_paused_at.is_some())
    {
        return match super::ticket_manager::force_start_queued_task(&state, &id).await {
            Ok(updated) => Json(updated).into_response(),
            Err(e) => err_resp(start_now_error_status(&e), e),
        };
    }
    if state.orchestrator.is_task_busy(&id).await {
        return err_resp(StatusCode::CONFLICT, format!("Task '{id}' is already running"));
    }
    match subthreads::resume_held(&state, &id).await {
        Ok(Some(resumed)) => return Json(resumed).into_response(),
        Ok(None) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    if task.status == OrchTaskStatus::NeedsDecision
        && store::count_pending_decisions_for_task(&state.db, &id).unwrap_or(0) > 0
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision — resolve or dismiss it before resuming",
        );
    }
    if task.status == OrchTaskStatus::NeedsApproval
        && has_remaining_pending_gates(&state, &id).await
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending approval or permission request — resolve it before resuming",
        );
    }

    let prompt = resume_body
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_RESUME_PROMPT)
        .to_string();

    match continue_task_turn(state, id, prompt, Vec::new()).await {
        Ok(updated) => Json(updated).into_response(),
        Err(e) => err_resp(turn_start_error_status(&e), e),
    }
}

#[derive(Debug, Deserialize, Default)]
struct TicketWavesQuery {
    assignee: Option<String>,
    force: Option<bool>,
}

async fn api_get_ticket_waves(
    State(state): State<AppState>,
    Query(query): Query<TicketWavesQuery>,
) -> Response {
    let scope = match query.assignee.as_deref().map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("all") => {
            crate::integrations::external::LinearIssueScope::All
        }
        _ => crate::integrations::external::LinearIssueScope::Me,
    };
    let force = query.force.unwrap_or(false);
    Json(super::ticket_manager::get_ticket_waves(&state, scope, force).await).into_response()
}

async fn api_spawn_ticket_batch(
    State(state): State<AppState>,
    Json(req): Json<super::ticket_manager::TicketBatchSpawnRequest>,
) -> Response {
    match super::ticket_manager::spawn_ticket_batch(&state, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

fn start_now_error_status(err: &str) -> StatusCode {
    let lower = err.to_ascii_lowercase();
    if lower.contains("not found") {
        StatusCode::NOT_FOUND
    } else if lower.contains("already running") || lower.contains("blocked") {
        StatusCode::CONFLICT
    } else {
        StatusCode::BAD_REQUEST
    }
}

async fn api_start_task_now(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match super::ticket_manager::force_start_queued_task(&state, &id).await {
        Ok(task) => Json(task).into_response(),
        Err(e) => err_resp(start_now_error_status(&e), e),
    }
}

async fn api_send_task_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SendTaskMessageBody>,
) -> Response {
    let content = body.content.trim().to_string();
    if content.is_empty() && body.attachments.is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(ref refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal.clone());
    }
    if let Some(ref req_node) = body.requested_node_id {
        let _ = store::update_task(
            &state.db,
            &id,
            UpdateOrchTaskParams {
                requested_node_id: Some(Some(req_node.clone())),
                ..Default::default()
            },
        );
    }
    match send_or_queue_task_message(state, id, content, body.attachments).await {
        Ok((task, _queued)) => Json(task).into_response(),
        Err(e) => err_resp(turn_start_error_status(&e), e),
    }
}

async fn api_update_queued_message(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
    Json(body): Json<UpdateQueuedMessageBody>,
) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let existing = match store::get_queued_message(&state.db, &id, &message_id) {
        Ok(Some(msg)) => msg,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Queued message not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let content = body.content.trim().to_string();
    let attachments = body.attachments.as_deref();
    if content.is_empty() && attachments.unwrap_or(&existing.attachments).is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }
    match store::update_queued_message(&state.db, &id, &message_id, &content, attachments) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Queued message not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
    Json(task).into_response()
}

async fn api_delete_queued_message(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::delete_queued_message(&state.db, &id, &message_id) {
        Ok(true) => {}
        Ok(false) => return err_resp(StatusCode::NOT_FOUND, "Queued message not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
    Json(task).into_response()
}

async fn api_drain_queued_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    if state.orchestrator.is_task_busy(&id).await {
        return err_resp(StatusCode::CONFLICT, format!("Task '{id}' is already running"));
    }
    if state.orchestrator.is_merge_active(&id).await {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Task '{id}' is already running a merge — try again when it finishes"),
        );
    }
    match drain_queued_messages(state, id).await {
        Ok(Some(updated)) => Json(updated).into_response(),
        Ok(None) => Json(task).into_response(),
        Err(e) => err_resp(turn_start_error_status(&e), e),
    }
}

#[derive(Debug, Deserialize)]
struct BlockTaskBody {
    blocker_task_ids: Vec<String>,
    #[serde(default)]
    note: Option<String>,
}

async fn api_block_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BlockTaskBody>,
) -> Response {
    match blockers::block(&state, &id, &body.blocker_task_ids, body.note.as_deref()).await {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

#[derive(Debug, Deserialize)]
struct UnblockTaskBody {
    /// Leave out to stop waiting for every thread.
    #[serde(default)]
    blocker_task_ids: Option<Vec<String>>,
}

async fn api_unblock_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UnblockTaskBody>,
) -> Response {
    match blockers::unblock(&state, &id, body.blocker_task_ids.as_deref()) {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

const MAX_FOLLOWUP_ARTIFACT_EXCERPT_CHARS: usize = 14_000;
const MAX_FOLLOWUP_QUOTED_ARTIFACTS: usize = 4;

/// One of the source card's artifacts, with its text when that text is worth quoting in the prompt.
pub struct FollowupArtifact {
    pub kind: String,
    pub title: String,
    pub location: Option<String>,
    pub excerpt: Option<String>,
}

/// The card's documents are quoted newest first; everything else is listed so the new thread knows
/// it exists. A card with no documents quotes its newest artifact that has text.
fn collect_followup_artifacts(
    state: &AppState,
    source: &super::types::OrchTask,
) -> Result<Vec<FollowupArtifact>, String> {
    let artifacts = store::list_artifacts(&state.db, Some(&source.id))?;
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, source, &settings);
    let read_text = |art: &super::types::OrchArtifact| {
        match (&art.content, &art.path) {
            (Some(content), _) => Some(content.clone()),
            (None, Some(path)) => read_artifact_text(state, source, art, path)
                .ok()
                .map(|r| r.content),
            (None, None) => None,
        }
        .filter(|text| !text.trim().is_empty())
    };

    let is_document = |kind: &str| matches!(kind, "doc" | "spec" | "mermaid");
    let has_documents = artifacts.iter().any(|a| is_document(&a.kind));
    let quote_limit = if has_documents { MAX_FOLLOWUP_QUOTED_ARTIFACTS } else { 1 };
    let mut quoted = 0;
    Ok(artifacts
        .iter()
        .map(|art| {
            let eligible = quoted < quote_limit && (!has_documents || is_document(&art.kind));
            let excerpt = if eligible { read_text(art) } else { None };
            quoted += usize::from(excerpt.is_some());
            FollowupArtifact {
                kind: art.kind.clone(),
                title: art.title.clone(),
                location: art.path.as_deref().map(|p| {
                    if p.contains("://") {
                        p.to_string()
                    } else {
                        workspace.join(p).to_string_lossy().into_owned()
                    }
                }),
                excerpt,
            }
        })
        .collect())
}

pub fn build_seeded_followup_prompt(
    source: &super::types::OrchTask,
    requested_prompt: &str,
    artifacts: &[FollowupArtifact],
    start_in_plan_mode: bool,
) -> String {
    let mut parts = Vec::new();
    parts.push(requested_prompt.trim().to_string());
    parts.push(String::new());
    parts.push(format!(
        "## Seeded Context from Audit Thread: \"{}\" (`{}`)",
        source.title, source.id
    ));
    if !source.latest_summary.trim().is_empty() {
        parts.push(String::new());
        parts.push("### Audit Summary".to_string());
        parts.push(source.latest_summary.trim().to_string());
    }
    for art in artifacts {
        if let Some(excerpt) = art.excerpt.as_deref() {
            parts.push(String::new());
            parts.push(format!("### Source Artifact ({}: {})", art.kind, art.title));
            parts.push(cap_text(excerpt, MAX_FOLLOWUP_ARTIFACT_EXCERPT_CHARS));
        }
    }
    let unquoted: Vec<String> = artifacts
        .iter()
        .filter(|art| art.excerpt.is_none())
        .map(|art| match art.location.as_deref() {
            Some(location) => format!("- {}: {} (`{location}`)", art.kind, art.title),
            None => format!("- {}: {}", art.kind, art.title),
        })
        .collect();
    if !unquoted.is_empty() {
        parts.push(String::new());
        parts.push("### Other Artifacts on the Source Card".to_string());
        parts.extend(unquoted);
    }
    if start_in_plan_mode {
        parts.push(String::new());
        parts.push("Start in Stage 1 (read-only — do NOT edit repository files yet). Produce a clear domain-first proposed Plan (`spec` artifact structured around Domains & Subdomains, Data Contracts, and a compact 1–2 line Why / Mental model note in Overview) and pause via `task_request_decision` (`kind: \"plan\"`, setting `section_heading` on any discrete open questions in `questions[]`) so the user can walk through and approve the plan before implementation.".to_string());
    }
    parts.join("\n")
}

fn sibling_scope_note(sibling_titles: &[String]) -> Option<String> {
    let siblings: Vec<String> = sibling_titles
        .iter()
        .map(|t| compact_single_line(t, 140))
        .filter(|t| !t.is_empty())
        .take(8)
        .map(|t| format!("- {t}"))
        .collect();
    if siblings.is_empty() {
        return None;
    }
    Some(format!(
        "## Stay on Your Own Item\nThese items were started at the same time in separate threads. Do not plan or build them here:\n{}",
        siblings.join("\n")
    ))
}

/// How a follow-up thread starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FollowupKind {
    Plan,
    Research,
    Run,
}

impl FollowupKind {
    /// Only the saved action can ask to run directly, so a request cannot skip the plan by itself.
    fn resolve(start_in_plan_mode: Option<bool>, action_kind: Option<&str>) -> Self {
        match (start_in_plan_mode, action_kind) {
            (Some(true), _) => Self::Plan,
            (_, Some("run")) => Self::Run,
            (Some(false), _) | (None, Some("research")) => Self::Research,
            (None, _) => Self::Plan,
        }
    }

    fn task_class(self) -> &'static str {
        match self {
            Self::Plan => "spec",
            Self::Research => "audit",
            Self::Run => "run",
        }
    }
}

const RUN_DIRECTLY_NOTE: &str = "## Run This Directly\nThe user picked this operation to run now, so do it without proposing a plan first. Do only this operation. Permission and approval prompts still apply: never work around one. Check the current state first. If it no longer matches the description above, if the operation would affect more than described, or if it turns out to need code changes, stop and ask with `task_request_decision` before going on.";

/// Remove a thread that never started so it neither lingers in the list nor holds its item.
pub(crate) async fn discard_unstarted_task(state: &AppState, task_id: &str) {
    let task = store::get_task(&state.db, task_id).ok().flatten();
    if let Some(task) = task.as_ref() {
        if let Some(wt_path) = task.worktree_path.as_deref() {
            let repo_dir = resolve_task_primary_repo_dir(state, task).unwrap_or_default();
            if let Err(e) = git_diff::remove_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                FsPath::new(wt_path),
                task.branch.as_deref(),
            )
            .await
            {
                eprintln!("Failed to remove worktree of unstarted task {task_id}: {e}");
            }
        }
    }
    if let Err(e) = cancel_task_impl(state, task_id).await {
        eprintln!("Failed to cancel unstarted task {task_id}: {e}");
    }
    match store::delete_task(&state.db, task_id) {
        // Cancelling announced the thread, so the UI has to be told that it is gone.
        Ok(true) => {
            if let Some(task) = task {
                publish_task_deleted(state, task);
            }
        }
        Ok(false) => {}
        Err(e) => eprintln!("Failed to delete unstarted task {task_id}: {e}"),
    }
    blockers::settle(state, task_id);
}

async fn api_spawn_followup_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SpawnFollowupTaskBody>,
) -> Response {
    let source = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Source task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let matched_action = body
        .action_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|aid| source.suggested_actions.iter().find(|a| a.id == aid));

    let requested_prompt = {
        let direct = body.prompt.trim();
        if !direct.is_empty() {
            direct.to_string()
        } else if let Some(act) = matched_action {
            act.prompt.trim().to_string()
        } else if !body.attachments.is_empty() {
            "Review the attached files in the context of this audit and create a Stage-1 Plan."
                .to_string()
        } else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "prompt, valid action_id, or attachments is required",
            );
        }
    };

    let title = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| cap_text(s, 140))
        .or_else(|| matched_action.map(|a| cap_text(&a.label, 140)))
        .unwrap_or_else(|| compact_single_line(&requested_prompt, 84));

    let kind = FollowupKind::resolve(
        body.start_in_plan_mode,
        matched_action.map(|a| a.kind.as_str()),
    );
    let start_in_plan_mode = kind == FollowupKind::Plan;

    let source_artifacts = match collect_followup_artifacts(&state, &source) {
        Ok(found) => found,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut seeded_prompt = build_seeded_followup_prompt(
        &source,
        &requested_prompt,
        &source_artifacts,
        start_in_plan_mode,
    );

    if kind == FollowupKind::Run {
        seeded_prompt.push_str("\n\n");
        seeded_prompt.push_str(RUN_DIRECTLY_NOTE);
    }
    if let Some(note) = sibling_scope_note(&body.sibling_titles) {
        seeded_prompt.push_str("\n\n");
        seeded_prompt.push_str(&note);
    }

    // Smart follow-up routing:
    // - Explicit `model_tier` overrides the default tier.
    // - Research follow-ups route to the Sub-agent model (`orchestration_sub_model`).
    // - Plan follow-ups route to the Main model (`orchestration_main_model`),
    //   even when spawned from an audit thread that ran on the Sub-agent model.
    // - Run follow-ups also use the Main model: permission modes are set per provider, so the
    //   Sub-agent provider could push without the prompts the same work gets from a plan thread.
    let (tier_agent, tier_model) = if let Some(raw_tier) = body
        .model_tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match resolve_model_for_tier(&state.db, Some(raw_tier)) {
            Ok(pair) => pair,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
        }
    } else if kind != FollowupKind::Research {
        resolve_orchestrator_agent_and_model(&state.db)
    } else {
        resolve_orchestrator_sub_agent_and_model(&state.db)
    };
    let explicit_model = body
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let model = explicit_model.clone().unwrap_or(tier_model);
    let agent_id = if explicit_model.is_some() {
        resolve_agent_for_model_switch(&tier_agent, None, &model)
    } else {
        tier_agent
    };

    let resolved_tier_name = if let Some(raw_tier) = body
        .model_tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        normalize_routing_tier(Some(raw_tier)).ok().flatten()
    } else if kind != FollowupKind::Research {
        Some("main".to_string())
    } else {
        Some("sub".to_string())
    };
    let work_key = matched_action.map(|a| a.assignment_key(&source.id));
    if let Some(ref key) = work_key {
        if let Err(e) = store::check_work_key_free(&state.db, key, None) {
            return err_resp(StatusCode::CONFLICT, e);
        }
    }
    let resolved_blockers = if let Some(key) =
        work_key.as_deref().and_then(|k| linear_blockers::linear_work_key(Some(k)))
    {
        linear_blockers::resolve_work_key_blockers(&state, &key, None).await
    } else {
        linear_blockers::ResolvedLinearBlockers::default()
    };
    let has_blockers = !resolved_blockers.is_empty();
    let created = match store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title,
            goal: requested_prompt,
            project_id: source.project_id.clone(),
            branch: if has_blockers {
                None
            } else {
                source.base_branch.clone().or(source.branch.clone())
            },
            base_branch: source.base_branch.clone(),
            worktree_path: None,
            agent_id,
            model,
            task_class: Some(kind.task_class().to_string()),
            model_tier: if explicit_model.is_some() && body.model_tier.is_none() {
                None
            } else {
                resolved_tier_name
            },
            work_key,
            allow_duplicate_work_key: false,
            parent_task_id: None,
            requested_node_id: body.requested_node_id.clone(),
        },
    ) {
        Ok(t) => t,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if has_blockers {
        let note = linear_blockers::format_block_note(&resolved_blockers);
        return match linear_blockers::apply_initial_holds(
            &state,
            &created.id,
            &seeded_prompt,
            &resolved_blockers.thread_ids,
            &resolved_blockers.linear_blockers,
            note.as_deref(),
        )
        .await
        {
            Ok(blocked_task) => {
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::TaskCreated {
                        task: blocked_task.clone(),
                    },
                );
                Json(blocked_task).into_response()
            }
            Err(e) => {
                discard_unstarted_task(&state, &created.id).await;
                err_resp(StatusCode::CONFLICT, e)
            }
        };
    }

    // Create the worktree before announcing the thread, so a failure leaves nothing on screen.
    let created = match ensure_task_worktree(&state, &created).await {
        Ok(promoted) => promoted.unwrap_or(created),
        Err(e) => {
            if let Err(del) = store::delete_task(&state.db, &created.id) {
                eprintln!("Failed to delete unstarted task {}: {del}", created.id);
            }
            return err_resp(StatusCode::CONFLICT, e);
        }
    };

    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskCreated {
            task: created.clone(),
        },
    );

    match super::ticket_manager::start_new_thread(
        &state,
        &created.id,
        seeded_prompt,
        body.attachments,
    )
    .await
    {
        Ok(running) => Json(running).into_response(),
        Err(e) => {
            discard_unstarted_task(&state, &created.id).await;
            err_resp(StatusCode::CONFLICT, e)
        }
    }
}

pub(super) fn resolve_task_base_branch_hint(state: &AppState, task: &super::types::OrchTask) -> Option<String> {
    if let Some(b) = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(b.to_string());
    }
    task.project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .and_then(|p| p.default_branch)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_task_auto_push_on_merge(state: &AppState, task: &super::types::OrchTask) -> bool {
    task.project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.auto_push_on_merge)
        .unwrap_or(true)
}

fn primary_repo_of_worktree(worktree: &str) -> Option<PathBuf> {
    let worktree = FsPath::new(worktree.trim());
    let link = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let git_dir = worktree.join(link.trim().strip_prefix("gitdir:")?.trim());
    if !git_dir.is_dir() {
        return None;
    }
    let common_dir = git_dir.parent()?.parent()?;
    if common_dir.file_name()? != ".git" {
        return None;
    }
    common_dir.parent().map(FsPath::to_path_buf)
}

pub(super) fn resolve_task_primary_repo_dir(state: &AppState, task: &super::types::OrchTask) -> Option<PathBuf> {
    if let Some(pid) = task.project_id.as_deref() {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            let trimmed = proj.path.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    if let Some(repo) = task.worktree_path.as_deref().and_then(primary_repo_of_worktree) {
        return Some(repo);
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let cfg_dir = settings.antigravity_working_dir.trim();
    if !cfg_dir.is_empty() {
        let p = PathBuf::from(cfg_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

pub async fn capture_task_git_diff(state: &AppState, task: &super::types::OrchTask) -> GitDiffResponse {
    if let Some(node_id) = task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let base_hint = resolve_task_base_branch_hint(state, task);
        return match state
            .workers
            .fetch_remote_diff(node_id, &task.id, base_hint)
            .await
        {
            Ok(diff) => diff,
            Err(err) => GitDiffResponse {
                available: false,
                repo_root: None,
                branch: task.branch.clone(),
                files: Vec::new(),
                raw_diff: String::new(),
                truncated: false,
                summary: String::new(),
                error: Some(err),
                commits_ahead: 0,
            },
        };
    }
    if let Some(wt) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let wt_path = FsPath::new(wt);
        if wt_path.is_dir() {
            let base_hint = resolve_task_base_branch_hint(state, task);
            return git_diff::capture_worktree_diff(wt_path, base_hint.as_deref()).await;
        }
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, task, &settings);
    git_diff::capture_git_diff(&workspace).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeTaskStrategy {
    #[default]
    Default,
    StashAndMerge,
    CommitWipAndMerge,
    RebaseInThread,
    RetryPush,
}

#[derive(Debug, Default, Deserialize)]
pub struct MergeTaskBody {
    #[serde(default)]
    pub strategy: MergeTaskStrategy,
    #[serde(default)]
    pub wip_commit_message: Option<String>,
    #[serde(default)]
    pub conflict_files: Vec<String>,
    /// With `rebase_in_thread`: what happens once the conflicts are resolved.
    #[serde(default)]
    pub after_resolve: Option<AfterResolve>,
    #[serde(default)]
    pub cancel: bool,
    /// Stop a `testing` thread's final checks and merge at once.
    #[serde(default)]
    pub ship_now: bool,
}

fn canonical_repo_lock_key(repo_dir: &FsPath) -> String {
    std::fs::canonicalize(repo_dir)
        .unwrap_or_else(|_| repo_dir.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn parse_queued_merge_strategy(raw: Option<&str>) -> MergeStrategy {
    match raw.map(str::trim).unwrap_or("") {
        "stash_and_merge" => MergeStrategy::StashAndMerge,
        "commit_wip_and_merge" => MergeStrategy::CommitWipAndMerge,
        _ => MergeStrategy::Default,
    }
}

/// The resolution carries on, but the user looks at it before it merges.
fn without_auto_merge(task: &OrchTask) -> Option<ConflictResolution> {
    task.conflict_resolution
        .clone()
        .filter(|r| r.mode == AfterResolve::Merge)
        .map(|r| ConflictResolution {
            mode: AfterResolve::Review,
            ..r
        })
}

pub async fn cancel_queued_merge_impl(
    state: &AppState,
    id: &str,
) -> Result<Option<OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    // A merge that is already running cannot be cancelled.
    if task.merge_in_progress || state.orchestrator.is_merge_active(id).await {
        return Ok(Some(task));
    }
    state.orchestrator.clear_queued_merge_state(id).await;
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: (task.status == OrchTaskStatus::Shipping)
                .then(|| status_without_merge(state, &task)),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: if matches!(
                task.status,
                OrchTaskStatus::Shipping | OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
            ) {
                Some(None)
            } else {
                without_auto_merge(&task).map(Some)
            },
            ..Default::default()
        },
    )?;
    if let Some(ref task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    }
    Ok(updated)
}

async fn api_cancel_queued_merge(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match cancel_queued_merge_impl(&state, &id).await {
        Ok(Some(task)) => cancelled_merge_resp(task),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn cancelled_merge_resp(task: OrchTask) -> Response {
    let merging = task.merge_in_progress;
    Json(json!({
        "task": task,
        "merge": null,
        "queued": merging,
        "merging": merging,
        "cancelled": !merging,
    }))
    .into_response()
}

/// Takes a thread out of `shipping` after its merge did not happen.
async fn release_unmerged_task(
    state: &AppState,
    task: &OrchTask,
    blocker: Option<MergeBlockerInfo>,
) -> OrchTask {
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    let status = status_without_merge(state, task);
    let updated = match store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(status),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            merge_blocker: Some(blocker.clone()),
            conflict_resolution: Some(None),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        other => {
            if let Err(e) = other {
                eprintln!("[orchestrator] failed to release unmerged {}: {e}", task.id);
            }
            let mut t = task.clone();
            t.status = status;
            t.merge_queued = false;
            t.merge_queued_strategy = None;
            t.merge_in_progress = false;
            t.merge_blocker = blocker;
            t.conflict_resolution = None;
            t
        }
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    updated
}

async fn clear_queued_merge_and_emit_blocked(
    state: &AppState,
    task: &OrchTask,
    error: String,
    blocker: Option<MergeBlockerInfo>,
) {
    let updated = release_unmerged_task(state, task, blocker.clone()).await;
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskMergeBlocked {
            task_id: updated.id,
            title: updated.title,
            error,
            blocker,
        },
    );
}

async fn finalize_merged_task(
    state: &AppState,
    task: &OrchTask,
    merge_res: MergeWorktreeResult,
    emit_merge_completed: bool,
    preserve_updated_at: bool,
) -> OrchTask {
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    stop_thread_processes(state, &task.id).await;
    let _ = state.acp_manager.evict_chat_sessions(&task.id).await;
    let now = store::now_rfc3339();
    let push_error = merge_res
        .push_error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let acknowledged_at = if push_error.is_some() {
        None
    } else {
        Some(now.clone())
    };
    if let Err(e) = store::reset_files_changed(&state.db, &task.id) {
        eprintln!("[orchestrator] failed to reset file changes of {}: {e}", task.id);
    }
    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            current_activity: Some(None),
            error: Some(None),
            worktree_path: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            merged_at: Some(Some(now)),
            acknowledged_at: Some(acknowledged_at.clone()),
            merge_push_error: Some(push_error.clone()),
            preserve_updated_at,
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or_else(|| {
        let mut t = task.clone();
        t.status = OrchTaskStatus::Completed;
        t.current_activity = None;
        t.error = None;
        t.worktree_path = None;
        t.merge_queued = false;
        t.merge_queued_strategy = None;
        t.merge_in_progress = false;
        t.merge_blocker = None;
        t.conflict_resolution = None;
        t.merged_at = Some(store::now_rfc3339());
        t.acknowledged_at = acknowledged_at;
        t.merge_push_error = push_error;
        t
    });
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    if emit_merge_completed {
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskMergeCompleted {
                task_id: updated.id.clone(),
                title: updated.title.clone(),
                merge: merge_res,
            },
        );
    }
    spawn_background_repo_reindex(state, updated.project_id.as_deref());
    if let (Some(node_id), Some(project_id), Some(branch)) = (
        task.node_id.clone(),
        task.project_id.clone(),
        task.branch.clone(),
    ) {
        let workers = state.workers.clone();
        tokio::spawn(async move {
            let _ = workers
                .cleanup_remote_worktree(&node_id, &project_id, &branch)
                .await;
        });
    }
    blockers::settle(state, &updated.id);
    updated
}

/// Reconcile any merges interrupted by a backend restart/crash or pre-fix HTTP-disconnect
/// zombie worktrees whose branch already landed on `base_branch`.
pub async fn reconcile_interrupted_merges(state: AppState) -> usize {
    let Ok(tasks) = store::list_tasks(&state.db, None, None, None) else {
        return 0;
    };
    let mut reconciled = 0usize;

    for task in tasks {
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }

        let is_in_progress = task.merge_in_progress;
        let is_zombie_candidate = !is_in_progress
            && matches!(
                task.status,
                OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
            )
            && task.merged_at.is_none()
            && task
                .worktree_path
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            && task
                .branch
                .as_deref()
                .map(str::trim)
                .is_some_and(git_diff::is_thread_branch);

        if !is_in_progress && !is_zombie_candidate {
            continue;
        }

        let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
            if is_in_progress {
                let _ = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        current_activity: Some(None),
                        preserve_updated_at: task.status == OrchTaskStatus::Completed,
                        ..Default::default()
                    },
                );
            }
            continue;
        };

        let wt_path_opt = task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let wt_branch_opt = task
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let base_hint = resolve_task_base_branch_hint(&state, &task);

        // Quick pre-check before taking per-repo lock for pre-fix zombie candidates.
        if is_zombie_candidate {
            let (Some(wt_path), Some(wt_branch)) = (wt_path_opt.as_ref(), wt_branch_opt.as_deref())
            else {
                continue;
            };
            if git_diff::detect_already_merged_zombie_worktree(
                &repo_dir,
                wt_path,
                wt_branch,
                base_hint.as_deref(),
                false,
            )
            .await
            .is_none()
            {
                continue;
            }
        }

        let repo_key = canonical_repo_lock_key(&repo_dir);
        let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;
        let merge_guard = repo_lock.lock_owned().await;

        if !state.orchestrator.try_claim_active_merge(&task.id).await {
            drop(merge_guard);
            continue;
        }

        // Re-read task under lock in case it changed concurrently.
        let Some(fresh) = store::get_task(&state.db, &task.id).ok().flatten() else {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            continue;
        };
        if state.orchestrator.is_task_active(&fresh.id).await || fresh.merged_at.is_some() {
            if fresh.merge_in_progress {
                let _ = store::update_task(
                    &state.db,
                    &fresh.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        preserve_updated_at: fresh.merged_at.is_some()
                            || fresh.status == OrchTaskStatus::Completed,
                        ..Default::default()
                    },
                );
            }
            state.orchestrator.release_active_merge(&fresh.id).await;
            drop(merge_guard);
            continue;
        }

        let fresh_wt = fresh
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let fresh_branch = fresh
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let fresh_base = resolve_task_base_branch_hint(&state, &fresh);

        let landed_info = match (fresh_wt.as_ref(), fresh_branch.as_deref()) {
            (Some(wt_path), Some(wt_branch)) => {
                git_diff::detect_already_merged_zombie_worktree(
                    &repo_dir,
                    wt_path,
                    wt_branch,
                    fresh_base.as_deref(),
                    fresh.merge_in_progress,
                )
                .await
            }
            _ => None,
        };

        if let Some(info) = landed_info {
            let cleaned = if let Some(ref wt_path) = fresh_wt {
                git_diff::remove_git_worktree(
                    &info.repo_root,
                    &state.db.worktrees_dir,
                    wt_path,
                    Some(&info.source_branch),
                )
                .await
                .is_ok()
            } else {
                true
            };
            let mut synced_from_origin = false;
            let mut pushed_to_origin = false;
            let mut remote_name = None;
            let mut push_error = None;
            if fresh.merge_in_progress
                && resolve_task_auto_push_on_merge(&state, &fresh)
                && git_diff::has_git_remote(&info.repo_root, "origin").await
            {
                remote_name = Some("origin".to_string());
                match git_diff::push_base_branch_to_origin(
                    &info.repo_root,
                    Some(&info.base_branch),
                )
                .await
                {
                    Ok(push_res) => {
                        synced_from_origin = push_res.synced_from_origin;
                        pushed_to_origin = push_res.pushed_to_origin;
                    }
                    Err(err) => {
                        push_error = Some(format!(
                            "Merged locally into '{}', but pushing to origin/{} failed: {err}",
                            info.base_branch, info.base_branch
                        ));
                    }
                }
            }
            let res = MergeWorktreeResult {
                merged: true,
                noop: false,
                base_branch: info.base_branch,
                source_branch: info.source_branch,
                merge_commit: Some(info.merge_commit),
                auto_committed: false,
                cleaned_worktree: cleaned,
                strategy_used: None,
                stashed_primary: false,
                stash_restored: false,
                stash_ref: None,
                wip_commit: None,
                warning: None,
                synced_from_origin,
                pushed_to_origin,
                remote_name,
                push_error,
            };
            state.orchestrator.release_active_merge(&fresh.id).await;
            drop(merge_guard);
            let preserve_updated_at =
                !fresh.merge_in_progress && fresh.status == OrchTaskStatus::Completed;
            finalize_merged_task(&state, &fresh, res, false, preserve_updated_at).await;
            reconciled += 1;
        } else if fresh.merge_in_progress {
            // If `merge_in_progress` was set and the worktree directory was already removed
            // (e.g. noop merge finished deleting the worktree right before shutdown), close cleanly.
            let wt_already_gone = fresh_wt.as_ref().is_none_or(|p| !p.is_dir());
            if wt_already_gone {
                if let Some(ref wt_path) = fresh_wt {
                    let _ = git_diff::remove_git_worktree(
                        &repo_dir,
                        &state.db.worktrees_dir,
                        wt_path,
                        fresh_branch.as_deref(),
                    )
                    .await;
                }
                let res = MergeWorktreeResult {
                    merged: true,
                    noop: true,
                    base_branch: fresh_base.unwrap_or_else(|| "main".to_string()),
                    source_branch: fresh_branch.unwrap_or_default(),
                    merge_commit: None,
                    auto_committed: false,
                    cleaned_worktree: true,
                    strategy_used: None,
                    stashed_primary: false,
                    stash_restored: false,
                    stash_ref: None,
                    wip_commit: None,
                    warning: None,
                    synced_from_origin: false,
                    pushed_to_origin: false,
                    remote_name: None,
                    push_error: None,
                };
                state.orchestrator.release_active_merge(&fresh.id).await;
                drop(merge_guard);
                finalize_merged_task(&state, &fresh, res, false, false).await;
                reconciled += 1;
            } else {
                // Backend stopped before git merge landed — reset flag so the user can safely retry.
                let updated = store::update_task(
                    &state.db,
                    &fresh.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        current_activity: Some(None),
                        preserve_updated_at: fresh.status == OrchTaskStatus::Completed,
                        ..Default::default()
                    },
                )
                .ok()
                .flatten();
                state.orchestrator.release_active_merge(&fresh.id).await;
                drop(merge_guard);
                if let Some(t) = updated {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: t });
                }
                reconciled += 1;
            }
        } else {
            state.orchestrator.release_active_merge(&fresh.id).await;
            drop(merge_guard);
        }
    }

    reconciled
}

/// Reconcile orphaned `running`, `needs_approval`, `needs_decision`, and stale `queued` tasks
/// on backend startup (skipping tasks handed off by a planned dev reload).
pub async fn reconcile_interrupted_tasks(state: &AppState, skip_task_ids: &HashSet<String>) -> usize {
    let Ok(tasks) = store::list_tasks(&state.db, None, None, None) else {
        return 0;
    };
    let mut reconciled = 0usize;

    for task in tasks {
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }

        // On hold before it started: unblocking starts it with the prompt it was created with.
        if task.status == OrchTaskStatus::Queued && task.is_blocked() {
            continue;
        }

        // These have no turn to resume, so a dev reload handoff does not cover them.
        let finished = match task.status {
            OrchTaskStatus::Testing => Some(settle_interrupted_checks(state, &task).await),
            OrchTaskStatus::Shipping => Some(resume_shipping(state, &task).await),
            OrchTaskStatus::Completed => Some(settle_legacy_completed(state, &task).await),
            _ => None,
        };
        if let Some(result) = finished {
            match result {
                Ok(true) => reconciled += 1,
                Ok(false) => {}
                Err(e) => eprintln!("[orchestrator] failed to reconcile {}: {e}", task.id),
            }
            continue;
        }
        if skip_task_ids.contains(&task.id) {
            continue;
        }

        match task.status {
            OrchTaskStatus::Running => {
                state.orchestrator.clear_queued_merge_state(&task.id).await;
                state.orchestrator.clear_live_transcript(&task.id).await;
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        status: Some(OrchTaskStatus::Paused),
                        current_activity: Some(Some("Interrupted by backend restart".to_string())),
                        merge_queued: Some(false),
                        merge_queued_strategy: Some(None),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    reconciled += 1;
                }
            }
            OrchTaskStatus::NeedsApproval => {
                if !has_remaining_pending_gates(state, &task.id).await {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                    state.orchestrator.clear_live_transcript(&task.id).await;
                    if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Paused),
                            current_activity: Some(Some(
                                "Interrupted while waiting for approval".to_string(),
                            )),
                            merge_queued: Some(false),
                            merge_queued_strategy: Some(None),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        reconciled += 1;
                    }
                }
            }
            OrchTaskStatus::NeedsDecision => {
                let pending = store::count_pending_decisions_for_task(&state.db, &task.id)
                    .unwrap_or(0);
                if pending == 0 {
                    let latest_dismissed = store::list_decisions(&state.db, Some(&task.id))
                        .ok()
                        .and_then(|ds| ds.into_iter().next())
                        .filter(|d| d.status == "dismissed");
                    if let Some(dismissed) = latest_dismissed {
                        if end_dismissed_task(state, &task.id, &dismissed.kind).await.is_ok() {
                            reconciled += 1;
                        }
                    } else if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Paused),
                            current_activity: Some(Some(
                                "Paused — no pending decision".to_string(),
                            )),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        reconciled += 1;
                    }
                }
            }
            OrchTaskStatus::Queued => {
                let pending = store::count_pending_decisions_for_task(&state.db, &task.id)
                    .unwrap_or(0);
                let latest_dismissed = store::list_decisions(&state.db, Some(&task.id))
                    .ok()
                    .and_then(|ds| ds.into_iter().next())
                    .filter(|d| pending == 0 && d.status == "dismissed");
                if let Some(dismissed) = latest_dismissed {
                    if end_dismissed_task(state, &task.id, &dismissed.kind).await.is_ok() {
                        reconciled += 1;
                    }
                } else {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                    if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Paused),
                            current_activity: Some(Some("Paused".to_string())),
                            merge_queued: Some(false),
                            merge_queued_strategy: Some(None),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        reconciled += 1;
                    }
                }
            }
            OrchTaskStatus::Paused
            | OrchTaskStatus::Testing
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Shipping
            | OrchTaskStatus::Completed
            | OrchTaskStatus::Failed
            | OrchTaskStatus::Cancelled => {}
        }
        if matches!(
            task.status,
            OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval | OrchTaskStatus::Queued
        ) {
            if let Err(e) = subthreads::hold_parent_of(state, &task) {
                eprintln!("[orchestrator] failed to hold the parent of {}: {e}", task.id);
            }
        }
    }

    reconciled
}

/// Periodic runtime watchdog to recover any task stuck in `running`, `needs_approval`, `testing`
/// or `shipping` without an in-memory worker handle, merge or pending permission/approval gate.
pub async fn reconcile_stale_runtime_tasks(state: &AppState, min_stale_age: Duration) -> usize {
    if state.orchestrator.in_startup_recovery() {
        return 0;
    }
    let Ok(tasks) = store::list_tasks(&state.db, None, None, None) else {
        return 0;
    };
    let now = chrono::Utc::now();
    let mut reconciled = 0usize;

    for task in tasks {
        if !matches!(
            task.status,
            OrchTaskStatus::Running
                | OrchTaskStatus::NeedsApproval
                | OrchTaskStatus::Testing
                | OrchTaskStatus::Shipping
        ) {
            continue;
        }
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }
        let is_old_enough = chrono::DateTime::parse_from_rfc3339(&task.updated_at)
            .ok()
            .and_then(|dt| (now - dt.with_timezone(&chrono::Utc)).to_std().ok())
            .is_some_and(|age| age >= min_stale_age);
        if !is_old_enough {
            continue;
        }

        let finished = match task.status {
            OrchTaskStatus::Testing => Some(settle_interrupted_checks(state, &task).await),
            OrchTaskStatus::Shipping => Some(
                if state.orchestrator.has_queued_merge_runner(&task.id).await {
                    Ok(false)
                } else {
                    resume_shipping(state, &task).await
                },
            ),
            _ => None,
        };
        if let Some(result) = finished {
            match result {
                Ok(true) => reconciled += 1,
                Ok(false) => {}
                Err(e) => eprintln!("[orchestrator] failed to reconcile {}: {e}", task.id),
            }
            continue;
        }

        let reason = match task.status {
            OrchTaskStatus::Running => "Worker stopped unexpectedly — click Resume to continue",
            OrchTaskStatus::NeedsApproval => {
                if has_remaining_pending_gates(state, &task.id).await {
                    continue;
                }
                "Approval request expired — click Resume to continue"
            }
            _ => continue,
        };

        state.orchestrator.clear_queued_merge_state(&task.id).await;
        state.orchestrator.clear_live_transcript(&task.id).await;
        if let Ok(Some(updated)) = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                current_activity: Some(Some(reason.to_string())),
                merge_queued: Some(false),
                merge_queued_strategy: Some(None),
                ..Default::default()
            },
        ) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            reconciled += 1;
        }
    }

    reconciled
}

/// Returns the thread when its merge met new conflicts that the worker should resolve by itself.
async fn run_queued_merge_inner(state: &AppState, task_id: &str) -> Option<ConflictRetry> {
    let Some(initial_task) = store::get_task(&state.db, task_id).ok().flatten() else {
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return None;
    };
    if !initial_task.merge_queued {
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return None;
    }
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, &initial_task) else {
        clear_queued_merge_and_emit_blocked(
            state,
            &initial_task,
            "Cannot locate primary repository directory for this task".to_string(),
            None,
        )
        .await;
        return None;
    };

    let repo_key = canonical_repo_lock_key(&repo_dir);
    let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;
    let merge_guard = repo_lock.lock_owned().await;

    // Re-read task after acquiring per-repo lock in case it was cancelled, resumed, or paused.
    let Some(task) = store::get_task(&state.db, task_id).ok().flatten() else {
        drop(merge_guard);
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return None;
    };
    if !task.merge_queued {
        drop(merge_guard);
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return None;
    }
    if state.orchestrator.is_task_active(&task.id).await {
        // Task became active again while waiting for lock; turn completion will re-trigger if still queued.
        drop(merge_guard);
        return None;
    }
    let has_pending_decision =
        store::count_pending_decisions_for_task(&state.db, &task.id).unwrap_or(0) > 0;
    let has_pending_gate = has_remaining_pending_gates(state, &task.id).await;
    if !matches!(
        task.status,
        OrchTaskStatus::Completed
            | OrchTaskStatus::Testing
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Shipping
            | OrchTaskStatus::Paused
            | OrchTaskStatus::Queued
    ) || has_pending_decision
        || has_pending_gate
    {
        drop(merge_guard);
        let _ = cancel_queued_merge_impl(state, &task.id).await;
        return None;
    }

    let wt_path_str = match task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    {
        Some(path) => path,
        None if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty()) => String::new(),
        None => {
            drop(merge_guard);
            let _ = cancel_queued_merge_impl(state, &task.id).await;
            return None;
        }
    };
    let Some(wt_branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        drop(merge_guard);
        clear_queued_merge_and_emit_blocked(
            state,
            &task,
            "Task does not have a worktree branch to merge".to_string(),
            None,
        )
        .await;
        return None;
    };

    if !state.orchestrator.try_claim_active_merge(&task.id).await {
        drop(merge_guard);
        return None;
    }
    // A turn may have registered, or the queue been cancelled, before the claim was taken.
    let turn_started = state.orchestrator.is_task_active(&task.id).await;
    let claimed = store::get_task(&state.db, &task.id)
        .ok()
        .flatten()
        .filter(|t| t.merge_queued && !turn_started);
    let Some(task) = claimed else {
        state.orchestrator.release_active_merge(&task.id).await;
        drop(merge_guard);
        return None;
    };

    // Persist merge intent before touching git so startup reconciliation can finish cleanup
    // if the backend restarts or is killed mid-merge.
    let task = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            merge_in_progress: Some(true),
            merge_blocker: Some(None),
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or(task);
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });

    let base_hint = resolve_task_base_branch_hint(state, &task);
    let git_strategy = parse_queued_merge_strategy(task.merge_queued_strategy.as_deref());
    let wip_commit_message = state
        .orchestrator
        .take_queued_merge_wip_message(&task.id)
        .await;

    let auto_push_to_origin = resolve_task_auto_push_on_merge(state, &task);
    media_snapshot::refresh(&state.db, &task.id);
    let merge_wt_path = match prepare_merge_worktree(state, &task, &repo_dir, &wt_path_str, &wt_branch).await {
        Ok(p) => p,
        Err(msg) => {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            clear_queued_merge_and_emit_blocked(state, &task, msg, None).await;
            return None;
        }
    };
    let merge_res = git_diff::merge_worktree_to_base_with_options(
        &repo_dir,
        &state.db.worktrees_dir,
        &merge_wt_path,
        &wt_branch,
        base_hint.as_deref(),
        &task.title,
        MergeWorktreeOptions {
            strategy: git_strategy,
            wip_commit_message,
            auto_push_to_origin,
        },
    )
    .await;

    match merge_res {
        Ok(res) => {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            finalize_merged_task(state, &task, res, true, false).await;
        }
        Err(MergeWorktreeError::Conflict { message, blocker }) => {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            let retry = task.conflict_resolution.clone().filter(|r| {
                r.mode == AfterResolve::Merge
                    && r.attempts < MAX_RESOLUTION_ATTEMPTS
                    && blocker.code == MergeBlockerCode::MergeConflict
                    && !blocker.files.is_empty()
            });
            if let Some(resolution) = retry {
                return Some(ConflictRetry {
                    task,
                    resolution,
                    message,
                    blocker,
                });
            }
            clear_queued_merge_and_emit_blocked(state, &task, message, Some(blocker)).await;
        }
        Err(MergeWorktreeError::BadRequest(msg) | MergeWorktreeError::Internal(msg)) => {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            clear_queued_merge_and_emit_blocked(state, &task, msg, None).await;
        }
    }
    None
}

/// The first resolution, and one more if the base branch moved in the meantime.
const MAX_RESOLUTION_ATTEMPTS: u32 = 2;

struct ConflictRetry {
    task: OrchTask,
    resolution: ConflictResolution,
    message: String,
    blocker: MergeBlockerInfo,
}

struct ResolutionRequest {
    after: AfterResolve,
    attempts: u32,
    original_summary: String,
    /// Used when the conflicts cannot be worked out again.
    known_files: Vec<String>,
}

fn build_resolution_prompt(
    branch: &str,
    base_branch: &str,
    base_ref: &str,
    files: &[String],
    after: AfterResolve,
) -> String {
    let files_clause = if files.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nConflicting files:\n{}",
            files
                .iter()
                .map(|f| format!("- `{f}`"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let next = match after {
        AfterResolve::Merge => format!("Roger then merges this branch into `{base_branch}` automatically, without another review"),
        AfterResolve::Review => "The user then reviews the result".to_string(),
    };
    format!(
        "This worktree branch (`{branch}`) conflicts with `{base_branch}`. Resolve the conflicts so it can merge.{files_clause}\n\n\
        1. Commit any uncommitted changes in this worktree first so nothing is lost.\n\
        2. Run `git rebase {base_ref}` (or `git merge {base_ref}` if a rebase is unsuitable) and resolve every conflict, keeping the intent of both sides.\n\
        3. Look for breakage git cannot see: names, IDs, files or numbered documents and migrations that `{base_branch}` renamed, moved or also added, and that this branch still uses the old way.\n\
        4. Run the relevant build, lint and test checks.\n\
        5. Leave no rebase or merge in progress, no conflict markers and nothing uncommitted. Do not merge into `{base_branch}` or push it yourself.\n\n\
        If both sides changed the same behaviour and it is not clear which should win, or checks fail and you cannot fix them, call `task_request_decision` instead of guessing.\n\
        Only when the checks pass, call `task_complete` with one or two sentences on how the conflicts were settled. {next}."
    )
}

async fn start_conflict_resolution(
    state: AppState,
    task: OrchTask,
    request: ResolutionRequest,
) -> Result<OrchTask, String> {
    let repo_dir = resolve_task_primary_repo_dir(&state, &task)
        .ok_or("Cannot locate primary repository directory for this task")?;
    let branch = task
        .branch
        .clone()
        .ok_or("Task does not have a worktree branch to merge")?;
    let base_branch = resolve_task_merge_base(&state, &task, &repo_dir).await;
    let syncs = resolve_task_auto_push_on_merge(&state, &task);
    let base_ref = git_diff::resolve_merge_base_ref(&repo_dir, &base_branch, syncs, true).await;
    let files = match git_diff::find_merge_conflicts(&repo_dir, &base_ref, &branch).await {
        Ok(files) if !files.is_empty() => files,
        Ok(_) => request.known_files,
        Err(e) => {
            eprintln!("[orchestrator] {}: {e}", task.id);
            request.known_files
        }
    };
    let prompt = build_resolution_prompt(&branch, &base_branch, &base_ref, &files, request.after);
    let resolution = ConflictResolution {
        mode: request.after,
        base_branch,
        files,
        attempts: request.attempts,
        handed_over: false,
        original_summary: request.original_summary,
    };
    spawn_resolution_turn(state, task.id, prompt, resolution).await
}

/// Boxed because a turn can end in a queued merge, whose retry starts a turn again.
fn retry_conflict_resolution(
    state: &AppState,
    retry: ConflictRetry,
) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
    Box::pin(async move {
        let request = ResolutionRequest {
            after: retry.resolution.mode,
            attempts: retry.resolution.attempts + 1,
            original_summary: retry.resolution.original_summary.clone(),
            known_files: retry.blocker.files.iter().map(|f| f.path.clone()).collect(),
        };
        if let Err(e) = start_conflict_resolution(state.clone(), retry.task.clone(), request).await
        {
            eprintln!(
                "[orchestrator] could not resolve new conflicts of {}: {e}",
                retry.task.id
            );
            clear_queued_merge_and_emit_blocked(
                state,
                &retry.task,
                retry.message,
                Some(retry.blocker),
            )
            .await;
        }
    })
}

pub(super) async fn resolve_task_merge_base(state: &AppState, task: &OrchTask, repo_dir: &FsPath) -> String {
    match resolve_task_base_branch_hint(state, task) {
        Some(base) => base,
        None => git_diff::current_git_branch(repo_dir)
            .await
            .unwrap_or_else(|| "main".to_string()),
    }
}

#[derive(Debug, Default, Deserialize)]
struct MergeCheckBody {
    /// The user asked: fetch first, and look again at a resolution that stopped short.
    #[serde(default)]
    recheck: bool,
}

/// Records on the thread whether its branch conflicts with the base branch right now.
async fn api_check_task_merge(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MergeCheckBody>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let checked = match find_current_merge_blocker(&state, &task, body.recheck).await {
        Ok(checked) => checked,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    // The thread may have started a turn or a merge while git ran, and those own the blocker.
    let stored = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let blocker = match checked {
        Some(blocker) if stored.updated_at == task.updated_at => blocker,
        _ => return Json(json!({ "task": stored })).into_response(),
    };
    if blocker == stored.merge_blocker {
        return Json(json!({ "task": stored })).into_response();
    }
    match store::set_merge_blocker(&state.db, &id, blocker.as_ref()) {
        Ok(Some(updated)) => {
            state
                .orchestrator
                .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
            Json(json!({ "task": updated })).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// `None` when the check does not apply to the thread as it stands.
async fn find_current_merge_blocker(
    state: &AppState,
    task: &OrchTask,
    recheck: bool,
) -> Result<Option<Option<MergeBlockerInfo>>, String> {
    let waits_for_user = matches!(
        task.status,
        OrchTaskStatus::Testing | OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
    );
    if !waits_for_user
        || task.merge_queued
        || task.merge_in_progress
        || task.conflict_resolution.is_some()
        || state.orchestrator.is_task_busy(&task.id).await
        || state.orchestrator.is_merge_active(&task.id).await
    {
        return Ok(None);
    }
    let incomplete = match task.merge_blocker.as_ref().map(|b| &b.code) {
        None | Some(MergeBlockerCode::MergeConflict) => None,
        Some(MergeBlockerCode::ResolutionIncomplete) if recheck => task.merge_blocker.clone(),
        Some(_) => return Ok(None),
    };
    let (Some(worktree), Some(branch)) = (
        task.worktree_path.as_deref().map(FsPath::new).filter(|p| p.is_dir()),
        task.branch.as_deref(),
    ) else {
        return Ok(None);
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) else {
        return Ok(None);
    };
    let base_branch = resolve_task_merge_base(state, task, &repo_dir).await;
    if let Some(previous) = incomplete {
        let files: Vec<String> = previous.files.iter().map(|f| f.path.clone()).collect();
        if let Some(reason) = git_diff::find_resolution_problem(worktree, &files).await? {
            return Ok(Some(Some(git_diff::resolution_incomplete_blocker(
                &base_branch,
                branch,
                &files,
                reason,
            ))));
        }
    }
    let syncs = resolve_task_auto_push_on_merge(state, task);
    let base_ref =
        git_diff::resolve_merge_base_ref(&repo_dir, &base_branch, syncs, recheck).await;
    let conflicts = git_diff::find_merge_conflicts(&repo_dir, &base_ref, branch).await?;
    Ok(Some((!conflicts.is_empty()).then(|| {
        git_diff::merge_conflict_blocker(&base_branch, branch, None, &conflicts)
    })))
}

pub(crate) async fn maybe_run_queued_merge(state: AppState, task_id: String) {
    let Some(task) = store::get_task(&state.db, &task_id).ok().flatten() else {
        return;
    };
    if !task.merge_queued {
        return;
    }
    if !state
        .orchestrator
        .try_claim_queued_merge_runner(&task_id)
        .await
    {
        return;
    }
    tokio::spawn(async move {
        let retry = run_queued_merge_inner(&state, &task_id).await;
        state
            .orchestrator
            .release_queued_merge_runner(&task_id)
            .await;
        // Only now: a quick turn queues its own merge, which needs the runner released.
        if let Some(retry) = retry {
            retry_conflict_resolution(&state, retry).await;
        }
    });
}

async fn api_merge_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let merge_body: MergeTaskBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            MergeTaskBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return err_resp(
                        StatusCode::BAD_REQUEST,
                        format!("Invalid merge request body: {e}"),
                    )
                }
            }
        };

    if merge_body.cancel {
        return match cancel_queued_merge_impl(&state, &id).await {
            Ok(Some(task)) => cancelled_merge_resp(task),
            Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
    }

    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if task.parent_task_id.is_some() {
        return err_resp(StatusCode::CONFLICT, subthreads::MERGE_REFUSAL);
    }
    if let Err(refusal) = refuse_open_subthreads(&state, &id) {
        return refusal;
    }

    // Idempotent response when a merge is already in flight (e.g. retry during reload)
    // or already finalized on the server.
    if state.orchestrator.is_merge_active(&id).await || task.merge_in_progress {
        return merging_resp(task);
    }
    if let Some(refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    // Dedicated retry-push path for tasks whose local merge already landed and worktree was
    // cleaned up, but pushing to origin/<base_branch> previously failed.
    let worktree_empty = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_none_or(|s| s.is_empty());
    let is_retry_push = merge_body.strategy == MergeTaskStrategy::RetryPush
        || (merge_body.strategy == MergeTaskStrategy::Default
            && worktree_empty
            && task.merged_at.is_some()
            && task
                .merge_push_error
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty()));

    if is_retry_push {
        let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Cannot locate primary repository directory for this task",
            );
        };
        let base_hint = resolve_task_base_branch_hint(&state, &task);
        let fallback_base = base_hint.clone().unwrap_or_else(|| "main".to_string());
        let source_branch = task.branch.clone().unwrap_or_default();

        let repo_key = canonical_repo_lock_key(&repo_dir);
        let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;

        if !state.orchestrator.try_claim_active_merge(&id).await {
            return merging_resp(task);
        }

        let task_pushing = store::update_task(
            &state.db,
            &id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Shipping),
                merge_in_progress: Some(true),
                ..Default::default()
            },
        )
        .ok()
        .flatten()
        .unwrap_or(task);
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskUpdated {
                task: task_pushing.clone(),
            },
        );

        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<(OrchTask, MergeWorktreeResult)>();
        let bg_state = state.clone();
        let bg_id = id.clone();
        let bg_repo_dir = repo_dir.clone();
        let bg_base_hint = base_hint.clone();

        tokio::spawn(async move {
            let merge_guard = repo_lock.lock_owned().await;
            let push_res =
                git_diff::push_base_branch_to_origin(&bg_repo_dir, bg_base_hint.as_deref()).await;
            let now = store::now_rfc3339();
            match push_res {
                Ok(res) => {
                    let merged_at = task_pushing.merged_at.clone().unwrap_or_else(|| now.clone());
                    let updated = store::update_task(
                        &bg_state.db,
                        &bg_id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Completed),
                            current_activity: Some(None),
                            error: Some(None),
                            merge_in_progress: Some(false),
                            merge_push_error: Some(None),
                            merged_at: Some(Some(merged_at)),
                            acknowledged_at: Some(Some(now)),
                            ..Default::default()
                        },
                    )
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        let mut t = task_pushing.clone();
                        t.status = OrchTaskStatus::Completed;
                        t.merge_in_progress = false;
                        t.merge_push_error = None;
                        t.acknowledged_at = Some(store::now_rfc3339());
                        t
                    });
                    let merge_result = MergeWorktreeResult {
                        merged: true,
                        noop: res.noop,
                        base_branch: res.base_branch,
                        source_branch,
                        merge_commit: None,
                        auto_committed: false,
                        cleaned_worktree: true,
                        strategy_used: Some("retry_push".to_string()),
                        stashed_primary: false,
                        stash_restored: false,
                        stash_ref: None,
                        wip_commit: None,
                        warning: None,
                        synced_from_origin: res.synced_from_origin,
                        pushed_to_origin: res.pushed_to_origin,
                        remote_name: Some(res.remote_name),
                        push_error: None,
                    };
                    bg_state.orchestrator.release_active_merge(&bg_id).await;
                    drop(merge_guard);
                    bg_state.orchestrator.publish_event(
                        &bg_state,
                        OrchEvent::TaskUpdated {
                            task: updated.clone(),
                        },
                    );
                    bg_state.orchestrator.publish_event(
                        &bg_state,
                        OrchEvent::TaskMergeCompleted {
                            task_id: updated.id.clone(),
                            title: updated.title.clone(),
                            merge: merge_result.clone(),
                        },
                    );
                    let _ = done_tx.send((updated, merge_result));
                }
                Err(err_msg) => {
                    let updated = store::update_task(
                        &bg_state.db,
                        &bg_id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Completed),
                            merge_in_progress: Some(false),
                            merge_push_error: Some(Some(err_msg.clone())),
                            acknowledged_at: Some(None),
                            ..Default::default()
                        },
                    )
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        let mut t = task_pushing.clone();
                        t.status = OrchTaskStatus::Completed;
                        t.merge_in_progress = false;
                        t.merge_push_error = Some(err_msg.clone());
                        t.acknowledged_at = None;
                        t
                    });
                    let merge_result = MergeWorktreeResult {
                        merged: true,
                        noop: true,
                        base_branch: fallback_base,
                        source_branch,
                        merge_commit: None,
                        auto_committed: false,
                        cleaned_worktree: true,
                        strategy_used: Some("retry_push".to_string()),
                        stashed_primary: false,
                        stash_restored: false,
                        stash_ref: None,
                        wip_commit: None,
                        warning: None,
                        synced_from_origin: false,
                        pushed_to_origin: false,
                        remote_name: Some("origin".to_string()),
                        push_error: Some(err_msg),
                    };
                    bg_state.orchestrator.release_active_merge(&bg_id).await;
                    drop(merge_guard);
                    bg_state.orchestrator.publish_event(
                        &bg_state,
                        OrchEvent::TaskUpdated {
                            task: updated.clone(),
                        },
                    );
                    let _ = done_tx.send((updated, merge_result));
                }
            }
        });

        return match done_rx.await {
            Ok((updated, merge_res)) => Json(json!({
                "queued": false,
                "task": updated,
                "merge": merge_res,
            }))
            .into_response(),
            Err(_) => err_resp(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Retry push task terminated unexpectedly",
            ),
        };
    }

    if task.merged_at.is_some()
        && worktree_empty
        && task
            .merge_push_error
            .as_deref()
            .map(str::trim)
            .is_none_or(|s| s.is_empty())
    {
        let base_branch = resolve_task_base_branch_hint(&state, &task)
            .unwrap_or_else(|| "main".to_string());
        let source_branch = task.branch.clone().unwrap_or_default();
        return Json(json!({
            "queued": false,
            "task": task,
            "merge": MergeWorktreeResult {
                merged: true,
                noop: true,
                base_branch,
                source_branch,
                merge_commit: None,
                auto_committed: false,
                cleaned_worktree: true,
                strategy_used: None,
                stashed_primary: false,
                stash_restored: false,
                stash_ref: None,
                wip_commit: None,
                warning: None,
                synced_from_origin: false,
                pushed_to_origin: false,
                remote_name: None,
                push_error: None,
            },
        }))
        .into_response();
    }

    let wt_path_str = match task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    {
        Some(path) => path,
        None if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty()) => String::new(),
        None => {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Task does not have an active worktree to merge",
            );
        }
    };
    let Some(wt_branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Task does not have a worktree branch to merge",
        );
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Cannot locate primary repository directory for this task",
        );
    };

    let base_hint = resolve_task_base_branch_hint(&state, &task);

    if merge_body.strategy == MergeTaskStrategy::RebaseInThread {
        if state.orchestrator.is_task_busy(&id).await {
            let msg =
                "Task is currently running — wait for it to finish or cancel it before rebasing"
                    .to_string();
            return blocker_err_resp(
                StatusCode::CONFLICT,
                msg.clone(),
                MergeBlockerInfo {
                    code: MergeBlockerCode::TaskRunning,
                    summary: msg,
                    primary_branch: None,
                    base_branch: base_hint,
                    source_branch: task.branch.clone(),
                    in_progress_op: None,
                    files: vec![],
                    total_files: 0,
                    suggested_strategies: vec![],
                },
            );
        }
        let wt_path = FsPath::new(&wt_path_str);
        if !wt_path.is_dir() {
            let msg = format!("Worktree directory no longer exists: {wt_path_str}");
            return blocker_err_resp(
                StatusCode::CONFLICT,
                msg.clone(),
                MergeBlockerInfo {
                    code: MergeBlockerCode::WorktreeMissing,
                    summary: msg,
                    primary_branch: None,
                    base_branch: base_hint,
                    source_branch: Some(wt_branch.clone()),
                    in_progress_op: None,
                    files: vec![],
                    total_files: 0,
                    suggested_strategies: vec![],
                },
            );
        }
        if let Some(after) = merge_body.after_resolve {
            let request = ResolutionRequest {
                after,
                attempts: 1,
                original_summary: summary_without_resolution_note(&task.latest_summary).to_string(),
                known_files: task
                    .merge_blocker
                    .as_ref()
                    .map(|b| b.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>())
                    .filter(|files| !files.is_empty())
                    .unwrap_or(merge_body.conflict_files),
            };
            return match start_conflict_resolution(state, task, request).await {
                Ok(updated) => Json(json!({
                    "task": updated,
                    "merge": null,
                    "rebased_in_thread": true,
                }))
                .into_response(),
                Err(e) if e.contains("already running") => err_resp(StatusCode::CONFLICT, e),
                Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            };
        }
        let target_base = match base_hint {
            Some(b) => b,
            None => git_diff::current_git_branch(&repo_dir)
                .await
                .unwrap_or_else(|| "main".to_string()),
        };
        let files_clean: Vec<String> = merge_body
            .conflict_files
            .into_iter()
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
            .take(12)
            .collect();
        let files_clause = if files_clean.is_empty() {
            String::new()
        } else {
            format!(" in: {}", files_clean.join(", "))
        };
        let prompt = format!(
            "Merging this worktree branch (`{wt_branch}`) into `{target_base}` hit merge conflicts{files_clause}.\n\n\
            Please update this worktree onto the latest `{target_base}` and resolve the conflicts cleanly:\n\
            1. Commit any uncommitted changes in this worktree first so nothing is lost.\n\
            2. Run `git rebase {target_base}` (or `git merge {target_base}` if rebase is unsuitable) inside this worktree and resolve all conflicts while preserving both `{target_base}`'s recent changes and this task's work.\n\
            3. Run the relevant build/lint/test checks to verify everything passes.\n\
            4. When clean and ready to merge, call `task_complete` with a short summary of how the conflicts were resolved."
        );
        return match spawn_task_turn_with_attachments(state, id, prompt, Vec::new()).await {
            Ok(updated) => Json(json!({
                "task": updated,
                "merge": null,
                "rebased_in_thread": true,
            }))
            .into_response(),
            Err(e) if e.contains("already running") => err_resp(StatusCode::CONFLICT, e),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
    }

    let git_strategy = match merge_body.strategy {
        MergeTaskStrategy::Default => MergeStrategy::Default,
        MergeTaskStrategy::StashAndMerge => MergeStrategy::StashAndMerge,
        MergeTaskStrategy::CommitWipAndMerge => MergeStrategy::CommitWipAndMerge,
        MergeTaskStrategy::RebaseInThread | MergeTaskStrategy::RetryPush => unreachable!(),
    };

    // Never queue or execute a merge while the thread is paused on a decision/permission/approval.
    let has_pending_decision =
        store::count_pending_decisions_for_task(&state.db, &id).unwrap_or(0) > 0;
    let has_pending_gate = has_remaining_pending_gates(&state, &id).await;
    if matches!(
        task.status,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
    ) || has_pending_decision
        || has_pending_gate
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision or approval — resolve it before merging",
        );
    }

    if merge_body.ship_now {
        if state.orchestrator.is_task_busy(&id).await || task.status == OrchTaskStatus::Running {
            return still_working_resp();
        }
        if task.status == OrchTaskStatus::Testing {
            return ship_testing_task(
                state,
                task,
                repo_dir,
                PathBuf::from(wt_path_str),
                wt_branch,
                git_strategy,
                merge_body.wip_commit_message,
            )
            .await;
        }
    }

    // Queue the merge while the thread has a turn open, including its final checks.
    let task_busy = state.orchestrator.is_task_active(&id).await
        || matches!(
            task.status,
            OrchTaskStatus::Running | OrchTaskStatus::Testing
        );
    if task_busy {
        let mut updated = match queue_merge(
            &state,
            &id,
            git_strategy,
            merge_body.wip_commit_message,
            None,
        )
        .await
        {
            Ok(t) => t,
            Err(resp) => return resp,
        };

        // The turn may have finished between the busy check and the write.
        if !state.orchestrator.is_task_active(&id).await {
            match store::get_task(&state.db, &id) {
                Ok(Some(fresh))
                    if fresh.merge_queued
                        && matches!(
                            fresh.status,
                            OrchTaskStatus::Testing
                                | OrchTaskStatus::Completed
                                | OrchTaskStatus::ReadyToShip
                        ) =>
                {
                    match settle_finished_task(&state, &id, None).await {
                        Ok(Some(settled)) => updated = settled,
                        Ok(None) => {}
                        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
                    }
                }
                Ok(_) => {}
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }

        return queued_resp(updated);
    }

    merge_now(
        state,
        task,
        repo_dir,
        PathBuf::from(wt_path_str),
        wt_branch,
        git_strategy,
        merge_body.wip_commit_message,
    )
    .await
}

fn merging_resp(task: OrchTask) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "queued": true,
            "merging": true,
            "task": task,
            "merge": null,
        })),
    )
        .into_response()
}

fn queued_resp(task: OrchTask) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "queued": true,
            "task": task,
            "merge": null,
        })),
    )
        .into_response()
}

fn still_working_resp() -> Response {
    err_resp(
        StatusCode::CONFLICT,
        "Thread is still working — it can be shipped now once it is testing",
    )
}

async fn queue_merge(
    state: &AppState,
    id: &str,
    strategy: MergeStrategy,
    wip_commit_message: Option<String>,
    status: Option<OrchTaskStatus>,
) -> Result<OrchTask, Response> {
    state
        .orchestrator
        .set_queued_merge_wip_message(id, wip_commit_message)
        .await;
    let updated = match store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status,
            merge_queued: Some(true),
            merge_queued_strategy: Some(Some(strategy.as_str().to_string())),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        Ok(None) => return Err(err_resp(StatusCode::NOT_FOUND, "Task not found")),
        Err(e) => return Err(err_resp(StatusCode::INTERNAL_SERVER_ERROR, e)),
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    Ok(updated)
}

/// Merges the thread's worktree now, or queues it behind another merge in the same repository.
async fn merge_now(
    state: AppState,
    task: OrchTask,
    repo_dir: PathBuf,
    wt_path: PathBuf,
    wt_branch: String,
    strategy: MergeStrategy,
    wip_commit_message: Option<String>,
) -> Response {
    let id = task.id.clone();
    let base_hint = resolve_task_base_branch_hint(&state, &task);

    // Serialize merges per repository so parallel threads never collide on `.git/index.lock`.
    let repo_key = canonical_repo_lock_key(&repo_dir);
    let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;
    let Ok(merge_guard) = repo_lock.try_lock_owned() else {
        let updated = match queue_merge(
            &state,
            &id,
            strategy,
            wip_commit_message,
            Some(OrchTaskStatus::Shipping),
        )
        .await
        {
            Ok(t) => t,
            Err(resp) => return resp,
        };
        maybe_run_queued_merge(state.clone(), id).await;
        return queued_resp(updated);
    };

    if !state.orchestrator.try_claim_active_merge(&id).await {
        drop(merge_guard);
        return merging_resp(task);
    }
    // Pairs with the check in `spawn_task_turn`: a turn and a merge never start together.
    if state.orchestrator.is_task_active(&id).await {
        state.orchestrator.release_active_merge(&id).await;
        return err_resp(StatusCode::CONFLICT, format!("Task '{id}' is already running"));
    }

    // Persist merge intent in SQLite BEFORE running git merge so an app reload or backend
    // restart mid-merge keeps the Review Card closed and resumes or reconciles it on boot.
    let task_merging = match store::update_task(
        &state.db,
        &id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            merge_queued: Some(true),
            merge_queued_strategy: Some(Some(strategy.as_str().to_string())),
            merge_in_progress: Some(true),
            merge_blocker: Some(None),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        other => {
            state.orchestrator.release_active_merge(&id).await;
            return match other {
                Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
                _ => err_resp(StatusCode::NOT_FOUND, "Task not found"),
            };
        }
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskUpdated {
            task: task_merging.clone(),
        },
    );

    // why: run git merge, worktree removal, session eviction, SQLite finalization, and event
    // broadcast inside a DETACHED tokio task so a mid-merge client disconnect (such as Vite
    // triggering a full renderer reload after merging into `roger`) can NEVER drop the
    // future or SIGKILL `git worktree remove --force`.
    let (done_tx, done_rx) =
        tokio::sync::oneshot::channel::<Result<(OrchTask, MergeWorktreeResult), MergeWorktreeError>>(
        );
    let bg_state = state.clone();
    let bg_id = id;
    let auto_push_to_origin = resolve_task_auto_push_on_merge(&state, &task_merging);
    tokio::spawn(async move {
        bg_state
            .test_runner
            .stop_task_run(&bg_state, &bg_id, None)
            .await;
        media_snapshot::refresh(&bg_state.db, &task_merging.id);
        let wt_str = wt_path.to_string_lossy().to_string();
        let merge_wt_path = match prepare_merge_worktree(
            &bg_state,
            &task_merging,
            &repo_dir,
            &wt_str,
            &wt_branch,
        )
        .await
        {
            Ok(p) => p,
            Err(msg) => {
                clear_queued_merge_and_emit_blocked(&bg_state, &task_merging, msg.clone(), None)
                    .await;
                bg_state.orchestrator.release_active_merge(&bg_id).await;
                drop(merge_guard);
                let _ = done_tx.send(Err(MergeWorktreeError::Internal(msg)));
                return;
            }
        };
        let merge_res = git_diff::merge_worktree_to_base_with_options(
            &repo_dir,
            &bg_state.db.worktrees_dir,
            &merge_wt_path,
            &wt_branch,
            base_hint.as_deref(),
            &task_merging.title,
            MergeWorktreeOptions {
                strategy,
                wip_commit_message,
                auto_push_to_origin,
            },
        )
        .await;

        match merge_res {
            Ok(res) => {
                bg_state.orchestrator.release_active_merge(&bg_id).await;
                drop(merge_guard);
                let updated =
                    finalize_merged_task(&bg_state, &task_merging, res.clone(), true, false).await;
                let _ = done_tx.send(Ok((updated, res)));
            }
            Err(err) => {
                let (message, blocker) = match &err {
                    MergeWorktreeError::Conflict { message, blocker } => {
                        (message.clone(), Some(blocker.clone()))
                    }
                    MergeWorktreeError::BadRequest(m) | MergeWorktreeError::Internal(m) => {
                        (m.clone(), None)
                    }
                };
                clear_queued_merge_and_emit_blocked(&bg_state, &task_merging, message, blocker)
                    .await;
                bg_state.orchestrator.release_active_merge(&bg_id).await;
                drop(merge_guard);
                let _ = done_tx.send(Err(err));
            }
        }
    });

    match done_rx.await {
        Ok(Ok((updated, merge_res))) => Json(json!({
            "queued": false,
            "task": updated,
            "merge": merge_res,
        }))
        .into_response(),
        Ok(Err(MergeWorktreeError::BadRequest(m))) => err_resp(StatusCode::BAD_REQUEST, m),
        Ok(Err(MergeWorktreeError::Conflict { message, blocker })) => {
            blocker_err_resp(StatusCode::CONFLICT, message, blocker)
        }
        Ok(Err(MergeWorktreeError::Internal(m))) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, m),
        Err(_) => err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Merge task terminated unexpectedly",
        ),
    }
}

const UNCOMMITTED_CHECK_FILES_MESSAGE: &str = "The thread's final checks left uncommitted files, so nothing was merged. Click Merge again to include them.";

/// Ends a `testing` thread's final checks and merges. Detached so that a dropped request cannot
/// strand the thread half way.
async fn ship_testing_task(
    state: AppState,
    task: OrchTask,
    repo_dir: PathBuf,
    wt_path: PathBuf,
    wt_branch: String,
    strategy: MergeStrategy,
    wip_commit_message: Option<String>,
) -> Response {
    let handle = tokio::spawn(async move {
        let id = task.id.clone();
        // Held while the checks are stopped, so no other merge or turn can slip in.
        if !state.orchestrator.try_claim_active_merge(&id).await {
            return merging_resp(task);
        }
        let ended = end_checks_for_ship(&state, &id, &wt_path).await;
        state.orchestrator.release_active_merge(&id).await;
        let (queued_strategy, queued_wip) = match ended {
            Ok(queued) => queued,
            Err(resp) => return resp,
        };
        let strategy = match strategy {
            MergeStrategy::Default => queued_strategy.unwrap_or(MergeStrategy::Default),
            requested => requested,
        };
        merge_now(
            state,
            task,
            repo_dir,
            wt_path,
            wt_branch,
            strategy,
            wip_commit_message.or(queued_wip),
        )
        .await
    });
    handle.await.unwrap_or_else(|_| {
        err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Ship task terminated unexpectedly",
        )
    })
}

/// Returns the strategy and WIP message of an already queued merge, or why nothing may be merged.
/// The caller holds the active-merge claim.
async fn end_checks_for_ship(
    state: &AppState,
    id: &str,
    wt_path: &FsPath,
) -> Result<(Option<MergeStrategy>, Option<String>), Response> {
    let internal = |e: String| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    let not_found = || err_resp(StatusCode::NOT_FOUND, "Task not found");
    let task = store::get_task(&state.db, id)
        .map_err(internal)?
        .ok_or_else(not_found)?;
    if state.orchestrator.is_task_busy(id).await || task.status == OrchTaskStatus::Running {
        return Err(still_working_resp());
    }
    // The checks finished on their own since the request was read.
    if task.status != OrchTaskStatus::Testing {
        return Ok((None, None));
    }
    let queued_strategy = task
        .merge_queued
        .then(|| parse_queued_merge_strategy(task.merge_queued_strategy.as_deref()));
    let queued_wip = state.orchestrator.take_queued_merge_wip_message(id).await;

    // Not queued until the worktree is verified, so a restart here cannot merge unchecked files.
    let shipping = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            current_activity: Some(None),
            merge_queued: Some(false),
            ..Default::default()
        },
    )
    .map_err(internal)?
    .ok_or_else(not_found)?;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: shipping });

    close_handed_back_turn(state, id).await;

    if let Err(resp) = verify_ended_checks(state, id, wt_path).await {
        // Nothing is going to merge, so the thread must not stay in `shipping`.
        match store::get_task(&state.db, id) {
            Ok(Some(task)) if task.status == OrchTaskStatus::Shipping => {
                release_unmerged_task(state, &task, None).await;
            }
            Ok(_) => {}
            Err(e) => eprintln!("[orchestrator] failed to release unshipped {id}: {e}"),
        }
        return Err(resp);
    }
    Ok((queued_strategy, queued_wip))
}

/// Whether the worktree may be merged now that the checks were stopped.
async fn verify_ended_checks(
    state: &AppState,
    id: &str,
    wt_path: &FsPath,
) -> Result<(), Response> {
    let internal = |e: String| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    let not_found = || err_resp(StatusCode::NOT_FOUND, "Task not found");
    if state.orchestrator.is_task_active(id).await {
        return Err(still_working_resp());
    }
    // The worker may have asked for something before its turn closed.
    if store::count_pending_decisions_for_task(&state.db, id).map_err(internal)? > 0
        || has_remaining_pending_gates(state, id).await
    {
        return Err(err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision or approval — resolve it before merging",
        ));
    }

    if wt_path.is_dir() {
        let (message, resp) = match git_diff::worktree_has_uncommitted_files(wt_path).await {
            Ok(false) => return Ok(()),
            Ok(true) => (
                Some(UNCOMMITTED_CHECK_FILES_MESSAGE.to_string()),
                err_resp(StatusCode::CONFLICT, UNCOMMITTED_CHECK_FILES_MESSAGE),
            ),
            Err(e) => (None, internal(e)),
        };
        let stopped = store::update_task(
            &state.db,
            id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::ReadyToShip),
                current_activity: Some(message),
                conflict_resolution: Some(None),
                ..Default::default()
            },
        )
        .map_err(internal)?
        .ok_or_else(not_found)?;
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: stopped });
        return Err(resp);
    }
    Ok(())
}

#[derive(Debug, Default, Deserialize)]
pub struct AcceptTaskBody {
    /// Close the thread with its unmerged work kept in the worktree.
    #[serde(default)]
    pub close_unmerged: bool,
}

/// What accepting would leave behind.
enum AcceptWorktree {
    None,
    Clean {
        repo_dir: PathBuf,
        wt_path: PathBuf,
        branch: String,
    },
    /// Holds unmerged work, or cannot be verified. Carries the refusal.
    Unmerged(Response),
}

async fn inspect_accept_worktree(state: &AppState, task: &OrchTask) -> AcceptWorktree {
    let Some(wt_path) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
    else {
        return AcceptWorktree::None;
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) else {
        return AcceptWorktree::Unmerged(err_resp(
            StatusCode::BAD_REQUEST,
            "Cannot locate primary repository directory for this task",
        ));
    };
    let Some(branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return AcceptWorktree::Unmerged(err_resp(
            StatusCode::BAD_REQUEST,
            "Task does not have a worktree branch to verify",
        ));
    };
    let base_hint = resolve_task_base_branch_hint(state, task);
    match git_diff::worktree_has_repo_changes(&repo_dir, &wt_path, &branch, base_hint.as_deref())
        .await
    {
        Ok(true) => AcceptWorktree::Unmerged(err_resp(
            StatusCode::CONFLICT,
            "Worktree has repository changes — review Diff or Merge instead",
        )),
        Err(e) => AcceptWorktree::Unmerged(err_resp(
            StatusCode::CONFLICT,
            format!("Could not verify worktree is clean before accepting: {e}"),
        )),
        Ok(false) => AcceptWorktree::Clean {
            repo_dir,
            wt_path,
            branch,
        },
    }
}

async fn api_accept_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let accept_body: AcceptTaskBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            AcceptTaskBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return err_resp(
                        StatusCode::BAD_REQUEST,
                        format!("Invalid accept request body: {e}"),
                    )
                }
            }
        };

    // Detached so a client disconnect cannot interrupt worktree removal or leave the card open.
    // The merge claim keeps merges and new turns off the worktree meanwhile.
    let handle = tokio::spawn(async move {
        if !state.orchestrator.try_claim_active_merge(&id).await {
            return err_resp(StatusCode::CONFLICT, "Thread is merging");
        }
        let resp = accept_claimed_task(&state, &id, accept_body.close_unmerged).await;
        state.orchestrator.release_active_merge(&id).await;
        // A refusal must not leave a thread whose turn has ended stuck in `testing`.
        if !resp.status().is_success() {
            if let Ok(Some(task)) = store::get_task(&state.db, &id) {
                if task.status == OrchTaskStatus::Testing {
                    if let Err(e) = settle_finished_task(&state, &id, None).await {
                        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
                    }
                }
            }
        }
        resp
    });
    handle.await.unwrap_or_else(|_| {
        err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Accept task terminated unexpectedly",
        )
    })
}

/// why: A parent ends through its results card, which also closes its sub-threads.
fn refuse_open_subthreads(state: &AppState, id: &str) -> Result<(), Response> {
    let open = subthreads::open_subthreads(&state.db, id)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if open.is_empty() {
        return Ok(());
    }
    Err(err_resp(
        StatusCode::CONFLICT,
        "This thread still has open sub-threads. Continue or close its results first.",
    ))
}

async fn accept_claimed_task(state: &AppState, id: &str, close_unmerged: bool) -> Response {
    let task = match store::get_task(&state.db, id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err(refusal) = refuse_open_subthreads(state, id) {
        return refusal;
    }
    let running_resp = || {
        err_resp(
            StatusCode::CONFLICT,
            "Thread is currently running — wait for it to finish before accepting",
        )
    };

    if task.merge_in_progress {
        return err_resp(StatusCode::CONFLICT, "Thread is merging");
    }
    if state.orchestrator.is_task_busy(id).await || task.status == OrchTaskStatus::Running {
        return running_resp();
    }

    let has_pending_decision =
        store::count_pending_decisions_for_task(&state.db, id).unwrap_or(0) > 0;
    let has_pending_gate = has_remaining_pending_gates(state, id).await;
    if matches!(
        task.status,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
    ) || has_pending_decision
        || has_pending_gate
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision or approval — resolve it before accepting",
        );
    }

    let had_worktree = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let mut worktree = inspect_accept_worktree(state, &task).await;

    // A turn still open here has handed back. A refusal leaves it running; only an accept stops it.
    if state.orchestrator.is_task_active(id).await
        && (close_unmerged || !matches!(worktree, AcceptWorktree::Unmerged(_)))
    {
        if let Err(e) = cancel_queued_merge_for_accept(state, id).await {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
        close_handed_back_turn(state, id).await;
        if state.orchestrator.is_task_active(id).await {
            return running_resp();
        }
        // The checks may have written files before they stopped.
        worktree = inspect_accept_worktree(state, &task).await;
    }

    let (remove_target, keep_worktree) = match worktree {
        AcceptWorktree::Unmerged(refusal) if !close_unmerged => return refusal,
        AcceptWorktree::Unmerged(_) => (None, true),
        AcceptWorktree::Clean {
            repo_dir,
            wt_path,
            branch,
        } => (Some((repo_dir, wt_path, branch)), false),
        AcceptWorktree::None => (None, false),
    };

    state.test_runner.stop_task_run(state, id, None).await;
    stop_thread_processes(state, id).await;
    let cleaned_worktree = if let Some((repo_dir, wt_path, wt_branch)) = remove_target {
        media_snapshot::refresh(&state.db, id);
        git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &wt_path,
            Some(&wt_branch),
        )
        .await
        .is_ok()
    } else {
        false
    };

    state.orchestrator.clear_queued_merge_state(id).await;
    if had_worktree && !keep_worktree {
        let _ = state.acp_manager.evict_chat_sessions(id).await;
    }

    let now = store::now_rfc3339();
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            current_activity: Some(None),
            error: Some(None),
            worktree_path: (!keep_worktree).then_some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            acknowledged_at: Some(Some(now)),
            merge_push_error: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            ..Default::default()
        },
    );
    let updated = match updated {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    blockers::settle(state, id);
    Json(json!({
        "task": updated,
        "cleaned_worktree": cleaned_worktree,
    }))
    .into_response()
}

/// Accepting overrides a queued merge, which must not fire once the checks are stopped.
async fn cancel_queued_merge_for_accept(state: &AppState, id: &str) -> Result<(), String> {
    state.orchestrator.clear_queued_merge_state(id).await;
    store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            merge_queued: Some(false),
            conflict_resolution: Some(None),
            ..Default::default()
        },
    )
    .map(|_| ())
}

fn publish_task_deleted(state: &AppState, task: super::types::OrchTask) {
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskDeleted {
            merged: task.merged_at.is_some(),
            task_id: task.id,
            title: task.title,
        },
    );
}

async fn api_task_run_targets(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let cwd = super::test_runner::resolve_task_base_dir(&state, &task);
    let project_commands = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.run_commands)
        .unwrap_or_default();
    let targets = crate::workspace::run_targets::resolve_task_run_targets(
        &task.run_targets,
        &project_commands,
        cwd.as_deref(),
    );
    let active_run = state.test_runner.get_run(&id);
    Json(TaskRunTargetsResponse {
        task_id: id,
        cwd: cwd.map(|p| p.to_string_lossy().to_string()),
        targets,
        active_run,
    })
    .into_response()
}

async fn api_task_get_test_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => Json(json!({ "run": state.test_runner.get_run(&id) })).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_task_start_test_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let req: StartTaskTestRunReq =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            StartTaskTestRunReq::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
            }
        };
    match state.test_runner.start_run(&state, &task, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

async fn api_task_stop_test_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {
            let stopped = state.test_runner.stop_task_run(&state, &id, None).await;
            Json(json!({ "stopped": stopped })).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_task_stop_test_run_by_id(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {
            let stopped = state
                .test_runner
                .stop_task_run(&state, &id, Some(&run_id))
                .await;
            Json(json!({ "stopped": stopped })).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_delete_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut threads = match store::list_subthreads(&state.db, &id) {
        Ok(subs) => subs,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    // why: Otherwise the parent would start a turn once its first sub-thread is gone.
    if let Err(e) = waits::remove_waits(&state.db, &id, None, WaitRule::Finished) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let parent_id = task.parent_task_id.clone();
    threads.push(task);
    let mut deleted_ids = Vec::with_capacity(threads.len());
    let mut cleaned_worktree = false;
    for thread in threads {
        match delete_thread(&state, &thread).await {
            Ok(cleaned) => cleaned_worktree = cleaned,
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
        deleted_ids.push(thread.id);
    }
    if let Some(parent_id) = parent_id {
        if let Err(e) = subthreads::on_subthread_deleted(&state, &parent_id).await {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    }
    Json(json!({
        "deleted": true,
        "id": id,
        "deleted_ids": deleted_ids,
        "cleaned_worktree": cleaned_worktree,
    }))
    .into_response()
}

async fn delete_thread(state: &AppState, task: &OrchTask) -> Result<bool, String> {
    let id = task.id.as_str();
    let leftovers = state.acp_manager.snapshot_chat_processes(id).await;
    state.test_runner.stop_task_run(state, id, None).await;
    state.orchestrator.stop_active_task(id).await;
    state.orchestrator.clear_queued_merge_state(id).await;
    state.orchestrator.cleanup_task_summary_state(id).await;
    state
        .acp_manager
        .terminate_chat_processes(id, leftovers)
        .await;
    let _ = state.acp_manager.evict_chat_sessions(id).await;
    state.session_tokens.revoke_for_chat(id);
    plan_replies::stop_task_replies(state, id).await;
    plan_side_chat::stop_task_side_chats(state, id).await;
    artifact_side_chat::stop_task_side_chats(state, id).await;

    let mut cleaned_worktree = false;
    if let (Some(node_id), Some(project_id), Some(branch)) = (
        task.node_id.clone(),
        task.project_id.clone(),
        task.branch.clone(),
    ) {
        let workers = state.workers.clone();
        tokio::spawn(async move {
            let _ = workers
                .cleanup_remote_worktree(&node_id, &project_id, &branch)
                .await;
        });
    }
    if let Some(wt_path_str) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let repo_dir = resolve_task_primary_repo_dir(state, task).unwrap_or_default();
        cleaned_worktree = git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            FsPath::new(wt_path_str),
            task.branch.as_deref(),
        )
        .await
        .is_ok();
    }

    if store::delete_task(&state.db, id)? {
        publish_task_deleted(state, task.clone());
        blockers::settle(state, id);
        if let Some(key) = task.work_key.as_deref() {
            state.auto_fix.mute_deleted(key).await;
        }
    }
    Ok(cleaned_worktree)
}

#[derive(Deserialize)]
struct StatusQuery {
    #[serde(default)]
    refs: String,
}

async fn api_get_status(State(state): State<AppState>, Query(q): Query<StatusQuery>) -> Response {
    let refs: Vec<String> = q.refs.split(',').map(str::to_string).collect();
    match status_refs::lookup(&state, &refs).await {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err((status, message)) => err_resp(status, message),
    }
}

async fn api_task_diff(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let diff = capture_task_git_diff(&state, &task).await;
    Json(diff).into_response()
}

async fn prepare_merge_worktree(
    state: &AppState,
    task: &OrchTask,
    repo_dir: &FsPath,
    wt_path_str: &str,
    wt_branch: &str,
) -> Result<PathBuf, String> {
    if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty()) {
        let pid = task
            .project_id
            .as_deref()
            .ok_or_else(|| "Remote task has no project".to_string())?;
        let project = state
            .db
            .get_project(pid)?
            .ok_or_else(|| format!("Project '{pid}' not found"))?;
        state
            .workers
            .export_remote_branch_to_hub(state, task, &project)
            .await?;
        if !wt_path_str.is_empty() && FsPath::new(wt_path_str).is_dir() {
            return Ok(PathBuf::from(wt_path_str));
        }
        let tmp_wt = state
            .db
            .worktrees_dir
            .join(format!("remote-merge-{}", task.id));
        if tmp_wt.exists() {
            let _ = git_diff::remove_git_worktree(
                repo_dir,
                &state.db.worktrees_dir,
                &tmp_wt,
                None,
            )
            .await;
            let _ = std::fs::remove_dir_all(&tmp_wt);
        }
        let out = tokio::process::Command::new("git")
            .arg("-C")
            .arg(repo_dir)
            .args([
                "worktree",
                "add",
                tmp_wt.to_str().unwrap_or(""),
                wt_branch,
            ])
            .output()
            .await
            .map_err(|e| format!("Failed to materialize remote merge worktree: {e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("Failed to materialize remote merge worktree: {stderr}"));
        }
        return Ok(tmp_wt);
    }
    Ok(PathBuf::from(wt_path_str))
}

async fn api_task_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PathQuery>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(node_id) = task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let trimmed = q.path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return err_resp(StatusCode::BAD_REQUEST, "invalid path");
        }
        if FsPath::new(trimmed)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return err_resp(
                StatusCode::FORBIDDEN,
                "Path traversal outside task workspace is not allowed",
            );
        }
        return match state
            .workers
            .fetch_remote_file(node_id, &task.id, trimmed.to_string())
            .await
        {
            Ok(content) => {
                let truncated = content.len() > MAX_FILE_READ_BYTES;
                let final_content = if truncated {
                    content.chars().take(MAX_FILE_READ_BYTES).collect()
                } else {
                    content
                };
                Json(SafeReadFileResponse {
                    path: trimmed.to_string(),
                    display_path: trimmed.to_string(),
                    content: final_content,
                    truncated,
                })
                .into_response()
            }
            Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
        };
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(&state, &task, &settings);
    match read_safe_workspace_text(&workspace, &q.path) {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => map_safe_file_err(e),
    }
}

async fn api_task_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PathQuery>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(&state, &task, &settings);
    let (resolved, _) = match resolve_safe_workspace_path(&workspace, &q.path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    let Some(mime) = image_content_type(&resolved) else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Unsupported image extension (expected .png, .jpg, .jpeg, .webp, .gif, .svg)",
        );
    };
    match std::fs::metadata(&resolved) {
        Ok(meta) if meta.len() > MAX_IMAGE_READ_BYTES => {
            return err_resp(StatusCode::PAYLOAD_TOO_LARGE, "Image exceeds size limit");
        }
        Ok(_) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to stat image: {e}")),
    }
    let bytes = match std::fs::read(&resolved) {
        Ok(b) => b,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to read image: {e}")),
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response()
}

/// The diff a thread's review is built from, and the folder it was read in.
pub(crate) async fn capture_task_review_diff(
    state: &AppState,
    task: &OrchTask,
    requested_scope: &str,
) -> (git_diff::ScopedGitDiff, PathBuf) {
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, task, &settings);
    let has_worktree = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|wt| !wt.is_empty() && FsPath::new(wt).is_dir());
    let diff = if has_worktree {
        let base_hint = resolve_task_base_branch_hint(state, task);
        git_diff::capture_scoped_git_diff_with_base_hint(&workspace, requested_scope, base_hint.as_deref()).await
    } else {
        git_diff::capture_scoped_git_diff(&workspace, requested_scope).await
    };
    (diff, workspace)
}

/// Reading never generates: it returns the guide the user asked for, if the diff still matches it.
async fn api_task_guide(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<GuideQuery>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let requested_scope = git_diff::normalize_guide_scope(q.scope.as_deref());
    let (scoped, workspace) = capture_task_review_diff(&state, &task, requested_scope).await;
    Json(task_guide(&state, &task.id, &workspace, &scoped).await).into_response()
}

/// The user's request for a guide: rules answer straight away and the AI pass follows.
async fn api_task_guide_generate(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let (scoped, workspace) = capture_task_review_diff(&state, &task, "auto").await;
    if scoped.available && !scoped.files.is_empty() {
        let subject = review_jobs::ranking_subject(&task.id);
        if let Err(e) = review_ranking::mark_generated(&state, &subject, &scoped.diff_fingerprint) {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
        review_jobs::schedule_ranking(&state, &task.id);
    }
    Json(task_guide(&state, &task.id, &workspace, &scoped).await).into_response()
}

async fn task_guide(
    state: &AppState,
    task_id: &str,
    workspace: &FsPath,
    diff: &git_diff::ScopedGitDiff,
) -> ChangeGuideResponse {
    let subject = review_jobs::ranking_subject(task_id);
    let mut guide = review_ranking::saved_guide(state, workspace, diff, &subject, vec![]).await;
    if guide.review.state == RankingState::RulesOnly {
        match review_jobs::job_for(state, task_id) {
            Some(ReviewJob::Running { .. }) => guide.review.state = RankingState::Pending,
            Some(ReviewJob::Failed { key, error }) if key == guide.diff_fingerprint => {
                guide.review.state = RankingState::Failed;
                guide.review.error = Some(error);
            }
            _ => {}
        }
    }
    guide
}

async fn api_task_activity_summary(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ActivitySummaryQuery>,
) -> Response {
    match activity_summary::get_or_generate_activity_summary(&state, &id, q.refresh).await {
        Ok(Some(summary)) => Json(summary).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Debug, Deserialize, Default)]
struct PreviewQuery {
    #[serde(default)]
    variant: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    /// Connects the preview to this running sandbox.
    #[serde(default)]
    sandbox: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct UpdateArtifactBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    sync_to_file: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
struct CreateAnnotationBody {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    quote: Option<String>,
    #[serde(default)]
    heading: Option<String>,
    #[serde(default)]
    line_start: Option<i64>,
    #[serde(default)]
    line_end: Option<i64>,
    #[serde(default)]
    variant_id: Option<String>,
    #[serde(default)]
    x_pct: Option<f64>,
    #[serde(default)]
    y_pct: Option<f64>,
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    element_label: Option<String>,
    #[serde(default)]
    viewport: Option<String>,
    #[serde(default)]
    attachments: Vec<Attachment>,
}

#[derive(Debug, Deserialize, Default)]
struct UpdateAnnotationBody {
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<Attachment>>,
    #[serde(default)]
    status: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct MarkAnnotationsSentBody {
    #[serde(default)]
    ids: Option<Vec<String>>,
}

fn sanitize_bridge_nonce(raw: Option<&str>) -> String {
    raw.unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect()
}

fn escape_html_text(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn build_design_bundle_html(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let variants = val.get("variants")?.as_array()?;
    if variants.is_empty() {
        return None;
    }
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Design Prototype");
    let shared_css = val
        .get("css")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut templates = String::new();
    for (idx, item) in variants.iter().enumerate() {
        let obj = item.as_object()?;
        let label = obj
            .get("label")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Variant");
        let vid = obj
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("variant-{}", idx + 1));
        let v_html = obj.get("html").and_then(|v| v.as_str()).unwrap_or("");
        let v_css = obj.get("css").and_then(|v| v.as_str()).unwrap_or("");
        templates.push_str(&format!(
            "<template data-variant=\"{}\" data-variant-id=\"{}\">{}{}</template>\n",
            escape_html_text(label),
            escape_html_text(&vid),
            if v_css.is_empty() {
                String::new()
            } else {
                format!("<style>{v_css}</style>")
            },
            v_html
        ));
    }
    Some(format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1.0\"><title>{}</title><style>:root{{color-scheme:dark;font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif}}body{{margin:0;background:#101012;color:#eef0f2;min-height:100vh}}{}</style></head><body><div id=\"roger-variant-mount\"></div>{}</body></html>",
        escape_html_text(title),
        shared_css,
        templates
    ))
}

fn build_design_bridge_script(nonce: &str, variant: Option<&str>, mode: Option<&str>) -> String {
    let init_cfg = json!({
        "nonce": nonce,
        "variant": variant.unwrap_or(""),
        "mode": if mode == Some("annotate") { "annotate" } else { "interact" },
    });
    let init_json = serde_json::to_string(&init_cfg)
        .unwrap_or_else(|_| "{\"nonce\":\"\",\"variant\":\"\",\"mode\":\"interact\"}".to_string())
        .replace("</", "<\\/");
    format!(
        r#"<script data-roger-design-bridge>
(function() {{
  var cfg = {init_json};
  var NONCE = cfg.nonce || '';
  var mode = cfg.mode === 'annotate' ? 'annotate' : 'interact';
  var activeVariantId = '';
  var variants = [];
  var pins = [];
  var selectedPinId = null;
  var hoverEl = null;
  var focusTimer = null;
  var lastSelectionKey = '';

  var uiRoot = document.createElement('div');
  uiRoot.setAttribute('data-roger-bridge-ui', 'true');
  uiRoot.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483640;';

  var hoverBox = document.createElement('div');
  hoverBox.setAttribute('data-roger-bridge-ui', 'true');
  hoverBox.style.cssText = 'position:fixed;display:none;pointer-events:none;border:2px solid #d99b52;border-radius:4px;background:rgba(217,155,82,0.08);box-sizing:border-box;z-index:2147483641;';

  var hoverLabel = document.createElement('div');
  hoverLabel.setAttribute('data-roger-bridge-ui', 'true');
  hoverLabel.style.cssText = 'position:fixed;display:none;pointer-events:none;padding:2px 6px;border-radius:4px;background:#d99b52;color:#141210;font:600 10px/1.3 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:nowrap;z-index:2147483642;max-width:260px;overflow:hidden;text-overflow:ellipsis;';

  var pinLayer = document.createElement('div');
  pinLayer.setAttribute('data-roger-bridge-ui', 'true');
  pinLayer.style.cssText = 'position:absolute;inset:0;pointer-events:none;z-index:2147483643;';

  function ensureUiMounted() {{
    if (!document.body) return;
    if (!uiRoot.parentNode) document.body.appendChild(uiRoot);
    if (!hoverBox.parentNode) uiRoot.appendChild(hoverBox);
    if (!hoverLabel.parentNode) uiRoot.appendChild(hoverLabel);
    if (!pinLayer.parentNode) uiRoot.appendChild(pinLayer);
  }}

  function isBridgeNode(el) {{
    if (!el || el.nodeType !== 1) return false;
    return Boolean(el.closest && el.closest('[data-roger-bridge-ui]'));
  }}

  function slugify(s, fallback) {{
    var out = String(s || '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
    return out || fallback;
  }}

  function collectVariants() {{
    var tpls = Array.prototype.slice.call(document.querySelectorAll('template[data-variant]'));
    variants = tpls.map(function(tpl, idx) {{
      var label = tpl.getAttribute('data-variant') || ('Variant ' + (idx + 1));
      var id = tpl.getAttribute('data-variant-id') || slugify(label, 'variant-' + (idx + 1));
      tpl.setAttribute('data-variant-id', id);
      return {{ id: id, label: label, tpl: tpl }};
    }});
    return variants;
  }}

  function getOrCreateMount() {{
    var mount = document.getElementById('roger-variant-mount');
    if (mount) return mount;
    mount = document.createElement('div');
    mount.id = 'roger-variant-mount';
    var body = document.body;
    if (body) {{
      body.insertBefore(mount, body.firstChild);
    }}
    return mount;
  }}

  function mountVariant(requestedId) {{
    collectVariants();
    if (variants.length === 0) {{
      activeVariantId = 'default';
      return;
    }}
    var target = variants[0];
    if (requestedId) {{
      for (var i = 0; i < variants.length; i++) {{
        if (variants[i].id === requestedId || variants[i].label === requestedId) {{
          target = variants[i];
          break;
        }}
      }}
    }}
    activeVariantId = target.id;
    var mount = getOrCreateMount();
    mount.innerHTML = '';
    var frag = target.tpl.content.cloneNode(true);
    mount.appendChild(frag);
    ensureUiMounted();
    renderPins();
  }}

  function post(type, payload) {{
    try {{
      var msg = Object.assign({{ type: type, nonce: NONCE }}, payload || {{}});
      window.parent.postMessage(msg, '*');
    }} catch (_) {{}}
  }}

  function computeSelector(el) {{
    if (!el || el.nodeType !== 1) return '';
    if (el.id && /^[A-Za-z][A-Za-z0-9_-]*$/.test(el.id)) {{
      return '#' + el.id;
    }}
    var dt = el.getAttribute('data-target') || el.getAttribute('data-testid');
    if (dt) {{
      var safeDt = String(dt).replace(/"/g, '\\"');
      return '[' + (el.hasAttribute('data-target') ? 'data-target' : 'data-testid') + '="' + safeDt + '"]';
    }}
    var parts = [];
    var cur = el;
    var depth = 0;
    while (cur && cur.nodeType === 1 && cur !== document.body && cur !== document.documentElement && depth < 5) {{
      var tag = cur.tagName.toLowerCase();
      if (cur.id && /^[A-Za-z][A-Za-z0-9_-]*$/.test(cur.id)) {{
        parts.unshift('#' + cur.id);
        break;
      }}
      var cls = Array.prototype.slice.call(cur.classList || []).filter(function(c) {{
        return /^[A-Za-z][A-Za-z0-9_-]*$/.test(c);
      }}).slice(0, 2);
      var seg = tag + (cls.length ? '.' + cls.join('.') : '');
      var parent = cur.parentElement;
      if (parent) {{
        var siblings = Array.prototype.filter.call(parent.children, function(s) {{
          return s.tagName === cur.tagName;
        }});
        if (siblings.length > 1) {{
          seg += ':nth-of-type(' + (siblings.indexOf(cur) + 1) + ')';
        }}
      }}
      parts.unshift(seg);
      cur = parent;
      depth++;
    }}
    return parts.join(' > ');
  }}

  function computeLabel(el) {{
    if (!el || el.nodeType !== 1) return 'Element';
    var explicit = el.getAttribute('data-target') || el.getAttribute('aria-label');
    if (explicit && explicit.trim()) return explicit.trim().slice(0, 64);
    var tag = el.tagName.toLowerCase();
    var text = (el.textContent || '').replace(/\s+/g, ' ').trim();
    if (text && text.length <= 42) return tag + ': ' + text;
    if (text) return tag + ': ' + text.slice(0, 39) + '…';
    if (el.classList && el.classList.length) return tag + '.' + el.classList[0];
    return tag;
  }}

  function renderHover(el, forceShow) {{
    if ((!forceShow && mode !== 'annotate') || !el || el === document.body || el === document.documentElement || isBridgeNode(el)) {{
      hoverBox.style.display = 'none';
      hoverLabel.style.display = 'none';
      return;
    }}
    var r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) {{
      hoverBox.style.display = 'none';
      hoverLabel.style.display = 'none';
      return;
    }}
    hoverBox.style.display = 'block';
    hoverBox.style.left = Math.max(0, r.left - 1) + 'px';
    hoverBox.style.top = Math.max(0, r.top - 1) + 'px';
    hoverBox.style.width = (r.width + 2) + 'px';
    hoverBox.style.height = (r.height + 2) + 'px';

    hoverLabel.textContent = computeLabel(el);
    hoverLabel.style.display = 'block';
    hoverLabel.style.left = Math.max(4, Math.min(window.innerWidth - 180, r.left)) + 'px';
    var labelTop = r.top > 24 ? r.top - 22 : Math.min(window.innerHeight - 24, r.bottom + 4);
    hoverLabel.style.top = Math.max(4, labelTop) + 'px';
  }}

  function isEditableOrBridge(node) {{
    if (!node) return false;
    var el = node.nodeType === 1 ? node : node.parentElement;
    if (!el) return false;
    if (isBridgeNode(el)) return true;
    return Boolean(el.closest && el.closest('input, textarea, [contenteditable="true"], [contenteditable=""]'));
  }}

  function extractHtmlSnippet(el) {{
    try {{
      var clone = el.cloneNode(true);
      if (clone.querySelectorAll) {{
        Array.prototype.slice.call(clone.querySelectorAll('[data-roger-bridge-ui]')).forEach(function(n) {{ n.remove(); }});
      }}
      return String(clone.outerHTML || '').replace(/\s+/g, ' ').trim().slice(0, 400);
    }} catch (_) {{
      return '';
    }}
  }}

  function extractTextSnippet(el) {{
    return String((el && (el.innerText || el.textContent)) || '').replace(/\s+/g, ' ').trim().slice(0, 240);
  }}

  function clearTextSelectionNotice() {{
    if (lastSelectionKey !== '') {{
      lastSelectionKey = '';
      post('roger:text-selection', {{ text: '', rect: null }});
    }}
  }}

  function reportTextSelection() {{
    if (mode !== 'interact') {{
      clearTextSelectionNotice();
      return;
    }}
    var sel = window.getSelection ? window.getSelection() : null;
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed) {{
      clearTextSelectionNotice();
      return;
    }}
    var text = String(sel.toString() || '').replace(/\s+/g, ' ').trim();
    if (!text) {{
      clearTextSelectionNotice();
      return;
    }}
    var range = sel.getRangeAt(0);
    if (isEditableOrBridge(range.startContainer) || isEditableOrBridge(range.endContainer) || isEditableOrBridge(range.commonAncestorContainer)) {{
      clearTextSelectionNotice();
      return;
    }}
    var ancestor = range.commonAncestorContainer;
    var el = ancestor && ancestor.nodeType === 1 ? ancestor : (ancestor && ancestor.parentElement ? ancestor.parentElement : document.body);
    var r = range.getBoundingClientRect();
    if (!r || (r.width === 0 && r.height === 0)) {{
      clearTextSelectionNotice();
      return;
    }}
    var rect = {{
      left: Math.round(r.left),
      top: Math.round(r.top),
      right: Math.round(r.right),
      bottom: Math.round(r.bottom),
      width: Math.round(r.width),
      height: Math.round(r.height)
    }};
    var selector = computeSelector(el);
    var key = activeVariantId + '|' + selector + '|' + text + '|' + rect.left + ',' + rect.top + ',' + rect.width + ',' + rect.height;
    if (key === lastSelectionKey) return;
    lastSelectionKey = key;
    post('roger:text-selection', {{
      text: text.slice(0, 1000),
      selector: selector,
      elementLabel: computeLabel(el),
      variantId: activeVariantId,
      rect: rect
    }});
  }}

  function renderPins() {{
    ensureUiMounted();
    pinLayer.innerHTML = '';
    var vw = Math.max(1, window.innerWidth);
    var vh = Math.max(1, window.innerHeight);
    var activePins = pins.filter(function(p) {{
      if (p.status === 'resolved') return false;
      if (variants.length > 1 && p.variant_id && p.variant_id !== activeVariantId) return false;
      return true;
    }});
    activePins.forEach(function(p, idx) {{
      var x = (typeof p.x_pct === 'number' ? p.x_pct : 50) / 100 * vw;
      var y = (typeof p.y_pct === 'number' ? p.y_pct : 50) / 100 * vh;
      if (p.selector) {{
        try {{
          var target = document.querySelector(p.selector);
          if (target && !isBridgeNode(target)) {{
            var tr = target.getBoundingClientRect();
            if (tr.width > 0 && tr.height > 0) {{
              x = tr.left + tr.width * 0.5;
              y = tr.top + tr.height * 0.5;
            }}
          }}
        }} catch (_) {{}}
      }}
      x = Math.max(14, Math.min(vw - 14, x));
      y = Math.max(14, Math.min(vh - 14, y));

      var btn = document.createElement('button');
      btn.type = 'button';
      btn.setAttribute('data-roger-bridge-ui', 'true');
      btn.setAttribute('data-pin-id', p.id);
      btn.textContent = String(p.number || (idx + 1));
      var selected = selectedPinId && selectedPinId === p.id;
      btn.style.cssText = 'position:fixed;pointer-events:auto;left:' + Math.round(x) + 'px;top:' + Math.round(y) + 'px;transform:translate(-50%,-50%);width:24px;height:24px;border-radius:50% 50% 50% 4px;border:2px solid #141210;padding:0;cursor:pointer;font:700 11px/1 ui-sans-serif,system-ui,sans-serif;display:flex;align-items:center;justify-content:center;transition:transform 100ms ease;z-index:2147483644;' +
        (selected
          ? 'background:#ffffff;color:#141210;box-shadow:0 0 0 3px #d99b52,0 6px 16px rgba(0,0,0,0.5);'
          : 'background:#d99b52;color:#141210;box-shadow:0 4px 12px rgba(0,0,0,0.45);');
      btn.title = p.element_label ? (p.element_label + ': ' + (p.body || '')) : (p.body || 'Annotation');
      btn.addEventListener('click', function(ev) {{
        ev.preventDefault();
        ev.stopPropagation();
        selectedPinId = p.id;
        renderPins();
        post('roger:pin-select', {{ pinId: p.id }});
      }});
      pinLayer.appendChild(btn);
    }});
  }}

  function setMode(nextMode) {{
    mode = nextMode === 'annotate' ? 'annotate' : 'interact';
    if (document.documentElement) {{
      document.documentElement.style.cursor = mode === 'annotate' ? 'crosshair' : '';
    }}
    if (mode !== 'annotate') {{
      hoverEl = null;
      hoverBox.style.display = 'none';
      hoverLabel.style.display = 'none';
    }} else {{
      clearTextSelectionNotice();
    }}
  }}

  function applyLiveHtml(html, nextVariantId) {{
    try {{
      var parser = new DOMParser();
      var doc = parser.parseFromString(String(html || ''), 'text/html');
      if (doc.head) {{
        Array.prototype.slice.call(document.head.querySelectorAll('style[data-roger-live]')).forEach(function(n) {{ n.remove(); }});
        var incomingStyles = doc.head.querySelectorAll('style');
        if (incomingStyles.length > 0) {{
          Array.prototype.slice.call(document.head.querySelectorAll('style:not([data-roger-live])')).forEach(function(n) {{ n.remove(); }});
          Array.prototype.slice.call(incomingStyles).forEach(function(s) {{
            var copy = document.createElement('style');
            copy.setAttribute('data-roger-live', 'true');
            copy.textContent = s.textContent || '';
            document.head.appendChild(copy);
          }});
        }}
      }}
      if (doc.body) {{
        if (uiRoot.parentNode) uiRoot.parentNode.removeChild(uiRoot);
        document.body.innerHTML = doc.body.innerHTML;
        ensureUiMounted();
        var hasTpls = document.querySelectorAll('template[data-variant]').length > 0;
        if (hasTpls) {{
          mountVariant(nextVariantId || activeVariantId);
        }} else {{
          variants = [];
          activeVariantId = 'default';
          renderPins();
        }}
      }}
      post('roger:ready', {{
        variants: variants.map(function(v) {{ return {{ id: v.id, label: v.label }}; }}),
        activeVariantId: activeVariantId
      }});
    }} catch (_) {{}}
  }}

  document.addEventListener('mousemove', function(e) {{
    if (mode !== 'annotate') return;
    if (isBridgeNode(e.target)) return;
    hoverEl = e.target;
    renderHover(hoverEl);
  }}, true);

  document.addEventListener('click', function(e) {{
    if (mode !== 'annotate') return;
    if (isBridgeNode(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    var target = e.target && e.target.nodeType === 1 ? e.target : document.body;
    var r = target.getBoundingClientRect();
    var vw = Math.max(1, window.innerWidth);
    var vh = Math.max(1, window.innerHeight);
    var xPct = Math.round(Math.max(0, Math.min(100, (e.clientX / vw) * 100)) * 10) / 10;
    var yPct = Math.round(Math.max(0, Math.min(100, (e.clientY / vh) * 100)) * 10) / 10;
    post('roger:pin-click', {{
      variantId: activeVariantId,
      selector: computeSelector(target),
      elementLabel: computeLabel(target),
      xPct: xPct,
      yPct: yPct,
      textSnippet: extractTextSnippet(target),
      htmlSnippet: extractHtmlSnippet(target),
      rect: {{
        x: Math.round(r.left),
        y: Math.round(r.top),
        width: Math.round(r.width),
        height: Math.round(r.height)
      }}
    }});
  }}, true);

  document.addEventListener('mouseup', function() {{
    setTimeout(reportTextSelection, 0);
  }}, true);
  document.addEventListener('keyup', function() {{
    reportTextSelection();
  }}, true);
  document.addEventListener('selectionchange', function() {{
    reportTextSelection();
  }});

  window.addEventListener('scroll', function() {{
    renderPins();
    if (hoverEl && mode === 'annotate') renderHover(hoverEl);
    clearTextSelectionNotice();
  }}, true);
  window.addEventListener('resize', function() {{
    renderPins();
    if (hoverEl && mode === 'annotate') renderHover(hoverEl);
    clearTextSelectionNotice();
  }});

  window.addEventListener('message', function(e) {{
    var data = e.data;
    if (!data || typeof data !== 'object') return;
    if (NONCE && data.nonce !== NONCE) return;
    switch (data.type) {{
      case 'roger:set-mode':
        setMode(data.mode);
        break;
      case 'roger:set-variant':
        clearTextSelectionNotice();
        mountVariant(data.variantId);
        post('roger:variant-changed', {{ activeVariantId: activeVariantId }});
        break;
      case 'roger:sync-pins':
        pins = Array.isArray(data.pins) ? data.pins : [];
        selectedPinId = data.selectedPinId || null;
        renderPins();
        break;
      case 'roger:focus-pin':
        selectedPinId = data.pinId || null;
        for (var i = 0; i < pins.length; i++) {{
          if (pins[i].id === selectedPinId && pins[i].selector) {{
            try {{
              var el = document.querySelector(pins[i].selector);
              if (el && el.scrollIntoView) el.scrollIntoView({{ behavior: 'smooth', block: 'center' }});
            }} catch (_) {{}}
            break;
          }}
        }}
        renderPins();
        break;
      case 'roger:focus-selector':
        if (data.selector) {{
          try {{
            var focusEl = document.querySelector(data.selector);
            if (focusEl && !isBridgeNode(focusEl)) {{
              if (focusEl.scrollIntoView) focusEl.scrollIntoView({{ behavior: 'smooth', block: 'center' }});
              renderHover(focusEl, true);
              if (focusTimer) clearTimeout(focusTimer);
              focusTimer = setTimeout(function() {{
                focusTimer = null;
                if (mode !== 'annotate') {{
                  hoverBox.style.display = 'none';
                  hoverLabel.style.display = 'none';
                }} else if (hoverEl) {{
                  renderHover(hoverEl);
                }}
              }}, 1600);
            }}
          }} catch (_) {{}}
        }}
        break;
      case 'roger:apply-live-html':
        applyLiveHtml(data.html, data.variantId);
        break;
    }}
  }});

  function boot() {{
    ensureUiMounted();
    mountVariant(cfg.variant || null);
    setMode(mode);
    post('roger:ready', {{
      variants: variants.map(function(v) {{ return {{ id: v.id, label: v.label }}; }}),
      activeVariantId: activeVariantId
    }});
  }}

  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', boot);
  }} else {{
    boot();
  }}
}})();
</script>"#
    )
}

pub fn prepare_design_preview_html(
    raw: &str,
    variant: Option<&str>,
    nonce: Option<&str>,
    mode: Option<&str>,
) -> String {
    let base_html = build_design_bundle_html(raw).unwrap_or_else(|| raw.to_string());
    let clean_nonce = sanitize_bridge_nonce(nonce);
    let bridge = build_design_bridge_script(&clean_nonce, variant, mode);
    if let Some(idx) = base_html.to_ascii_lowercase().rfind("</body>") {
        let mut out = String::with_capacity(base_html.len() + bridge.len() + 2);
        out.push_str(&base_html[..idx]);
        out.push_str(&bridge);
        out.push_str(&base_html[idx..]);
        out
    } else {
        format!("{base_html}\n{bridge}")
    }
}

async fn api_get_artifact(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match store::get_artifact(&state.db, &id) {
        Ok(Some(art)) => Json(art).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_update_artifact(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateArtifactBody>,
) -> Response {
    let existing = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let updated = match store::update_artifact(
        &state.db,
        &id,
        UpdateOrchArtifactParams {
            title: body.title,
            content: body.content.clone(),
            metadata: body.metadata,
            author: "user".to_string(),
            summary: body.summary.or_else(|| Some("Edited by user".to_string())),
        },
    ) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };

    let mut file_synced = false;
    let mut file_sync_error: Option<String> = None;
    let should_sync = body.sync_to_file.unwrap_or(true);
    if should_sync {
        if let (Some(ref path), Some(ref text)) = (existing.path, updated.content.as_ref()) {
            if let Ok(Some(task)) = store::get_task(&state.db, &updated.task_id) {
                let settings = state.db.get_settings().unwrap_or_default();
                let workspace = resolve_task_workspace(&state, &task, &settings);
                match write_safe_workspace_text(&workspace, path, text) {
                    Ok(_) => file_synced = true,
                    Err(SafeFileError::BadRequest(m))
                    | Err(SafeFileError::Forbidden(m))
                    | Err(SafeFileError::NotFound(m))
                    | Err(SafeFileError::Internal(m)) => file_sync_error = Some(m),
                }
            }
        }
    }

    let task_title = store::get_task(&state.db, &updated.task_id)
        .ok()
        .flatten()
        .map(|t| t.title)
        .unwrap_or_default();
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ArtifactUpdated {
            artifact: updated.clone(),
            task_title,
            by_roger: false,
        },
    );

    Json(json!({
        "artifact": updated,
        "file_synced": file_synced,
        "file_sync_error": file_sync_error,
    }))
    .into_response()
}

async fn api_list_artifact_revisions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::get_artifact(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::list_artifact_revisions(&state.db, &id) {
        Ok(revisions) => Json(json!({ "revisions": revisions })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_artifact_change_summary(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangeSummaryRequest>,
) -> Response {
    match plan_change_summary::load_or_generate(&state, &id, body).await {
        Ok(summary) => Json(summary).into_response(),
        Err(error) => {
            let (status, code) = match &error {
                ChangeSummaryError::ArtifactNotFound => (StatusCode::NOT_FOUND, None),
                ChangeSummaryError::NoChanges => (StatusCode::BAD_REQUEST, None),
                ChangeSummaryError::NoModel => (StatusCode::CONFLICT, Some("no_model")),
                ChangeSummaryError::Failed(_) => (StatusCode::BAD_GATEWAY, Some("failed")),
                ChangeSummaryError::Storage(_) => (StatusCode::INTERNAL_SERVER_ERROR, None),
            };
            match code {
                Some(code) => {
                    (status, Json(json!({ "error": error.to_string(), "code": code }))).into_response()
                }
                None => err_resp(status, error.to_string()),
            }
        }
    }
}

async fn api_restore_artifact_revision(
    State(state): State<AppState>,
    Path((id, version)): Path<(String, i64)>,
) -> Response {
    let updated = match store::restore_artifact_revision(&state.db, &id, version) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact or revision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task_title = store::get_task(&state.db, &updated.task_id)
        .ok()
        .flatten()
        .map(|t| t.title)
        .unwrap_or_default();
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ArtifactUpdated {
            artifact: updated.clone(),
            task_title,
            by_roger: false,
        },
    );
    Json(updated).into_response()
}

async fn api_list_artifact_annotations(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::get_artifact(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::list_artifact_annotations(&state.db, &id) {
        Ok(annotations) => Json(json!({ "annotations": annotations })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_create_artifact_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateAnnotationBody>,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    match store::create_artifact_annotation(
        &state.db,
        CreateOrchAnnotationParams {
            artifact_id: artifact.id,
            task_id: artifact.task_id,
            kind: body.kind,
            body: body.body,
            quote: body.quote,
            heading: body.heading,
            line_start: body.line_start,
            line_end: body.line_end,
            variant_id: body.variant_id,
            x_pct: body.x_pct,
            y_pct: body.y_pct,
            selector: body.selector,
            element_label: body.element_label,
            viewport: body.viewport,
            attachments: body.attachments,
        },
    ) {
        Ok(ann) => (StatusCode::CREATED, Json(ann)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_update_artifact_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAnnotationBody>,
) -> Response {
    match store::update_artifact_annotation(
        &state.db,
        &id,
        UpdateOrchAnnotationParams {
            body: body.body,
            attachments: body.attachments,
            status: body.status,
        },
    ) {
        Ok(Some(ann)) => Json(ann).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Annotation not found"),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_delete_artifact_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::delete_artifact_annotation(&state.db, &id) {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Annotation not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_mark_artifact_annotations_sent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let parsed: MarkAnnotationsSentBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            MarkAnnotationsSentBody::default()
        } else {
            serde_json::from_slice(&body).unwrap_or_default()
        };
    match store::get_artifact(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::mark_artifact_annotations_sent(&state.db, &id, parsed.ids.as_deref()) {
        Ok(annotations) => Json(json!({ "annotations": annotations })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) fn artifact_html(state: &AppState, artifact: &OrchArtifact) -> Result<String, SafeFileError> {
    if let Some(content) = artifact.content.as_ref() {
        return Ok(content.clone());
    }
    let path = artifact.path.as_deref().ok_or_else(|| {
        SafeFileError::NotFound("Design artifact has no inline content or file path".to_string())
    })?;
    let task = store::get_task(&state.db, &artifact.task_id)
        .map_err(SafeFileError::Internal)?
        .ok_or_else(|| SafeFileError::NotFound("Task not found".to_string()))?;
    let (resolved, _) = resolve_artifact_file(state, &task, artifact, path)?;
    if is_media_artifact_path(&resolved.to_string_lossy()) {
        return Err(SafeFileError::BadRequest(format!("{path} is not a text file.")));
    }
    let failed = |e: std::io::Error| SafeFileError::Internal(format!("Failed to read file: {e}"));
    if std::fs::metadata(&resolved).map_err(failed)?.len() > MAX_PREVIEW_BYTES {
        return Err(SafeFileError::BadRequest(
            "This mockup is too large to preview".to_string(),
        ));
    }
    let bytes = std::fs::read(&resolved).map_err(failed)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn api_artifact_still(
    State(state): State<AppState>,
    Extension(signer): Extension<crate::PreviewSigner>,
    Path(id): Path<String>,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if artifact.kind != "mockup" && artifact.kind != "design" {
        return err_resp(StatusCode::NOT_FOUND, "Only mockups and designs have a picture");
    }
    match super::stills::still(&state, &signer, &artifact).await {
        Ok(png) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            png,
        )
            .into_response(),
        Err(e) => map_safe_file_err(e),
    }
}

async fn api_artifact_preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PreviewQuery>,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if artifact.kind != "mockup" && artifact.kind != "design" {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Only mockup and design artifacts support HTML preview",
        );
    }

    let raw_html = match artifact_html(&state, &artifact) {
        Ok(html) => html,
        Err(e) => return preview_error_page(e),
    };

    let html = prepare_design_preview_html(
        &raw_html,
        q.variant.as_deref(),
        q.nonce.as_deref(),
        q.mode.as_deref(),
    );
    let (html, csp) = match q.sandbox.as_deref() {
        None => (html, MOCKUP_PREVIEW_CSP.to_string()),
        Some(sandbox_id) => match state.sandboxes.connection(sandbox_id, &id).await {
            Some(connection) => (
                sandbox::inject_client(&html, &connection),
                sandbox::content_security_policy(connection.port),
            ),
            None => {
                return err_resp(
                    StatusCode::CONFLICT,
                    "This sandbox is not running. Start it again.",
                )
            }
        },
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_DISPOSITION, "inline"),
            (header::CONTENT_SECURITY_POLICY, csp.as_str()),
        ],
        html,
    )
        .into_response()
}

pub(super) fn local_artifact_file_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            let stripped = rest.strip_prefix("localhost").unwrap_or(rest);
            if !stripped.starts_with('/') {
                return None;
            }
            let decoded = markdown_files::percent_decode(stripped);
            if decoded.contains('\0') {
                return None;
            }
            return Some(decoded);
        }
        if !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return None;
        }
    }
    Some(trimmed.to_string())
}

/// Resolves an artifact's own registered `path`: first inside the task workspace, or (for agent
/// scratch scripts such as `~/.gemini/.../scratch/*.sh`) as an explicit regular file path that
/// contains no traversal segments and passes sensitive-file checks.
pub fn resolve_safe_artifact_file_path(
    workspace: &FsPath,
    registered_path: &str,
) -> Result<(PathBuf, String), SafeFileError> {
    let normalized = local_artifact_file_path(registered_path)
        .ok_or_else(|| SafeFileError::BadRequest("invalid artifact path".to_string()))?;

    match resolve_safe_workspace_path(workspace, &normalized) {
        Ok(found) => return Ok(found),
        Err(SafeFileError::Forbidden(_)) => {}
        Err(other) => return Err(other),
    }

    let req_path = FsPath::new(&normalized);
    if !req_path.is_absolute() {
        return Err(SafeFileError::Forbidden(
            "Relative artifact path escapes task workspace".to_string(),
        ));
    }
    for comp in req_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SafeFileError::Forbidden(
                "Path traversal is not allowed".to_string(),
            ));
        }
    }
    let canon = std::fs::canonicalize(req_path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SafeFileError::NotFound(format!("File not found: {normalized}"))
        } else {
            SafeFileError::Internal(format!("Failed to access file: {e}"))
        }
    })?;
    if markdown_files::is_sensitive_file_path(&canon) {
        return Err(SafeFileError::Forbidden(
            "Access to sensitive system or credential files is blocked".to_string(),
        ));
    }
    let meta = std::fs::metadata(&canon)
        .map_err(|e| SafeFileError::Internal(format!("Failed to read file metadata: {e}")))?;
    if !meta.is_file() {
        return Err(SafeFileError::BadRequest(format!(
            "Not a regular file: {normalized}"
        )));
    }
    let display = canon.to_string_lossy().replace('\\', "/");
    Ok((canon, display))
}

/// The published file while it exists, otherwise the copy taken when it was published.
pub(super) fn resolve_artifact_file(
    state: &AppState,
    task: &OrchTask,
    artifact: &OrchArtifact,
    path: &str,
) -> Result<(PathBuf, String), SafeFileError> {
    let copy = || media_snapshot::existing(&state.db, artifact).map(|copy| (copy, path.to_string()));
    if media_snapshot::outlives_worktree(task, path) {
        if let Some(found) = copy() {
            return Ok(found);
        }
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, task, &settings);
    resolve_safe_artifact_file_path(&workspace, path)
        .or_else(|err| match err {
            SafeFileError::Forbidden(_) | SafeFileError::BadRequest(_) => Err(err),
            _ => copy().ok_or(err),
        })
        .map_err(|err| plain_artifact_error(err, path))
}

fn plain_artifact_error(err: SafeFileError, path: &str) -> SafeFileError {
    match err {
        SafeFileError::NotFound(_) => SafeFileError::NotFound(format!(
            "This file is no longer available. It was saved at {path}, but it has been moved or deleted and Roger has no copy."
        )),
        SafeFileError::Forbidden(_) => SafeFileError::Forbidden(format!(
            "Roger can't open {path}. It is outside this thread's folder or may hold passwords or keys."
        )),
        other => other,
    }
}

pub(super) fn read_artifact_text(
    state: &AppState,
    task: &OrchTask,
    artifact: &OrchArtifact,
    path: &str,
) -> Result<SafeReadFileResponse, SafeFileError> {
    let (resolved, display_path) = resolve_artifact_file(state, task, artifact, path)?;
    if is_media_artifact_path(&resolved.to_string_lossy()) {
        return Err(SafeFileError::BadRequest(format!("{path} is not a text file.")));
    }
    read_text_file(&resolved, display_path)
}

/// The preview loads in an iframe, which would show a JSON error as raw text.
fn preview_error_page(err: SafeFileError) -> Response {
    let (status, message) = err.into_parts();
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><style>:root{{color-scheme:light dark}}body{{font:14px/1.5 system-ui,sans-serif;max-width:60ch;margin:48px auto;padding:0 24px;overflow-wrap:anywhere}}</style><p role=\"alert\">{}</p>",
        escape_html_text(&message)
    );
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, MOCKUP_PREVIEW_CSP),
        ],
        html,
    )
        .into_response()
}

#[derive(Debug, Serialize)]
struct ArtifactContentResponse {
    path: String,
    display_path: String,
    content: Option<String>,
    truncated: bool,
    disk_path: Option<String>,
}

async fn api_artifact_content(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let resolved_disk = artifact
        .path
        .as_deref()
        .and_then(|p| resolve_artifact_file(&state, &task, &artifact, p).ok());

    if let Some(content) = artifact.content.clone() {
        let display = resolved_disk
            .as_ref()
            .map(|(_, d)| d.clone())
            .or(artifact.path.clone())
            .unwrap_or_else(|| artifact.title.clone());
        return Json(ArtifactContentResponse {
            path: display.clone(),
            display_path: display,
            content: Some(content),
            truncated: false,
            disk_path: resolved_disk.map(|(p, _)| p.to_string_lossy().to_string()),
        })
        .into_response();
    }

    let Some(path) = artifact.path.as_deref() else {
        return err_resp(
            StatusCode::NOT_FOUND,
            "Artifact has no inline content or file path",
        );
    };
    let (resolved, display_path) = match resolve_artifact_file(&state, &task, &artifact, path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    // Video bytes are played from `/media`; decoding them as text only produces garbage.
    if video_content_type(&resolved).is_some() {
        return Json(ArtifactContentResponse {
            path: display_path.clone(),
            display_path,
            content: None,
            truncated: false,
            disk_path: Some(resolved.to_string_lossy().to_string()),
        })
        .into_response();
    }
    let file = match read_text_file(&resolved, display_path) {
        Ok(f) => f,
        Err(e) => return map_safe_file_err(e),
    };
    Json(ArtifactContentResponse {
        path: file.path,
        display_path: file.display_path,
        content: Some(file.content),
        truncated: file.truncated,
        disk_path: Some(resolved.to_string_lossy().to_string()),
    })
    .into_response()
}

pub(super) fn media_content_type(path: &FsPath) -> Option<&'static str> {
    image_content_type(path).or_else(|| video_content_type(path))
}

fn video_content_type(path: &FsPath) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        "ogv" => Some("video/ogg"),
        "mkv" => Some("video/x-matroska"),
        _ => None,
    }
}

async fn api_artifact_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(path) = artifact.path.as_deref() else {
        return err_resp(StatusCode::NOT_FOUND, "Artifact has no media file");
    };
    let (resolved, _) = match resolve_artifact_file(&state, &task, &artifact, path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    let Some(mime) = media_content_type(&resolved) else {
        return err_resp(StatusCode::BAD_REQUEST, "Unsupported media extension");
    };
    let file = match tokio::fs::File::open(&resolved).await {
        Ok(f) => f,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to open media: {e}")),
    };
    let total_len = match file.metadata().await {
        Ok(meta) => meta.len(),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to stat media: {e}")),
    };
    let mut resp = match stream_file_range(file, total_len, &headers).await {
        Ok(resp) => resp,
        Err(early) => return early,
    };
    let hdrs = resp.headers_mut();
    hdrs.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime));
    hdrs.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    hdrs.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    // An SVG opened as a document could otherwise run agent-authored script on the backend origin.
    if mime == "image/svg+xml" {
        hdrs.insert(
            header::CONTENT_SECURITY_POLICY,
            header::HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
        );
    }
    resp
}

/// A media file is the artifact itself; any inline content beside it is only a caption.
fn is_media_artifact_path(path: &str) -> bool {
    let Some(ext) = FsPath::new(path.trim()).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "mp4" | "m4v" | "mov" | "webm" | "mkv" | "ogv"
            | "mp3" | "wav" | "m4a" | "pdf" | "zip"
    )
}

fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let (meta, data) = url.strip_prefix("data:")?.split_once(',')?;
    if meta.ends_with(";base64") {
        let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(compact).ok()
    } else {
        Some(markdown_files::percent_decode(data).into_bytes())
    }
}

/// The exact bytes "Save" writes to disk, chosen with the same precedence the viewer renders with
/// (mirrored by `artifactSaveSource` in `src/lib/artifactSave.ts`, which names the file).
async fn api_artifact_download(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let bytes_response = |bytes: Vec<u8>| {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response()
    };

    let path = artifact.path.as_deref();
    let content = artifact.content.as_deref();
    let local_media = path
        .and_then(local_artifact_file_path)
        .as_deref()
        .is_some_and(is_media_artifact_path);
    match artifact.kind.as_str() {
        "url" => {
            if !local_media {
                let text = [path, content].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
                if text.is_empty() {
                    return err_resp(StatusCode::NOT_FOUND, "Artifact has nothing to save");
                }
                return bytes_response(text.into_bytes());
            }
        }
        "image" | "video" => {
            let source = content.map(str::trim).unwrap_or_default();
            if source.starts_with("data:") {
                return match decode_data_url(source) {
                    Some(bytes) => bytes_response(bytes),
                    None => err_resp(StatusCode::BAD_REQUEST, "Invalid media data URL"),
                };
            }
            if source.starts_with("http://") || source.starts_with("https://") {
                return err_resp(StatusCode::BAD_REQUEST, "Remote media cannot be saved");
            }
        }
        _ => {
            if let Some(content) = content {
                if !local_media {
                    return bytes_response(content.as_bytes().to_vec());
                }
            }
        }
    }

    let Some(path) = path else {
        return err_resp(StatusCode::NOT_FOUND, "Artifact has nothing to save");
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let (resolved, _) = match resolve_artifact_file(&state, &task, &artifact, path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    match std::fs::metadata(&resolved) {
        Ok(meta) if meta.len() > MAX_ARTIFACT_DOWNLOAD_BYTES => {
            return err_resp(StatusCode::PAYLOAD_TOO_LARGE, "File exceeds size limit");
        }
        Ok(_) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to stat file: {e}")),
    }
    match tokio::fs::read(&resolved).await {
        Ok(bytes) => bytes_response(bytes),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to read file: {e}")),
    }
}

#[derive(Debug, Deserialize, Default)]
struct RunArtifactTerminalBody {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
    #[serde(default)]
    skip_helium: Option<bool>,
}

/// Parses a Helium JSON reply like `{"cwd": "/abs/path"}` and returns the trimmed path if valid.
pub(crate) fn parse_helium_cwd_response(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(str::trim)
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    let start = stripped.find('{')?;
    let end = stripped.rfind('}')?;
    if end <= start {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(&stripped[start..=end]).ok()?;
    let cwd = val.get("cwd")?.as_str()?.trim();
    if cwd.is_empty() || cwd.contains('\0') {
        return None;
    }
    Some(cwd.to_string())
}

fn collect_script_cwd_candidates(
    workspace: &FsPath,
    primary_repo: Option<&FsPath>,
    script_disk_path: Option<&FsPath>,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_dir = |p: &FsPath| {
        if p.is_dir() {
            let s = p.to_string_lossy().to_string();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    };
    push_dir(workspace);
    if let Some(repo) = primary_repo {
        push_dir(repo);
    }
    if let Some(sp) = script_disk_path.and_then(|p| p.parent()) {
        push_dir(sp);
    }
    if let Some(home) = dirs::home_dir() {
        push_dir(&home);
    }
    out
}

async fn infer_script_cwd_with_helium(
    workspace: &FsPath,
    task: &OrchTask,
    artifact_title: &str,
    script_content: &str,
    candidates: &[String],
    settings: &crate::models::AppSettings,
) -> Option<String> {
    if cfg!(test)
        || std::env::var("ROGER_DISABLE_HELIUM_CWD")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
    {
        return None;
    }
    let system_prompt = "You select the best existing working directory (`cwd`) to execute a shell script for a developer task. Return ONLY compact JSON: {\"cwd\": \"/absolute/existing/path\"}. Prefer the task workspace / repo root unless the script clearly expects to run inside a specific subdirectory or the script's own folder. Never invent non-existent paths.";
    let snippet: String = script_content.chars().take(2400).collect();
    let user_prompt = format!(
        "Task: {}\nGoal: {}\nScript: {}\nCandidate directories (all exist):\n{}\n\nScript contents:\n```sh\n{}\n```\n\nReturn JSON {{\"cwd\": \"...\"}} choosing the best existing directory.",
        task.title,
        compact_single_line(&task.goal, 220),
        artifact_title,
        candidates
            .iter()
            .map(|c| format!("- {c}"))
            .collect::<Vec<_>>()
            .join("\n"),
        snippet
    );

    let raw = activity_summary::run_helium_quick_prompt(
        workspace,
        system_prompt,
        &user_prompt,
        settings,
        4,
    )
    .await
    .ok()?;
    let picked = parse_helium_cwd_response(&raw)?;
    let path = FsPath::new(&picked);
    if path.is_absolute() && path.is_dir() {
        Some(picked)
    } else {
        None
    }
}

async fn api_artifact_run_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let req_body: RunArtifactTerminalBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            RunArtifactTerminalBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
            }
        };

    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let task = match store::get_task(&state.db, &artifact.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(&state, &task, &settings);

    // Resolve disk path if the artifact references an existing safe file.
    let disk_resolved = artifact
        .path
        .as_deref()
        .map(|p| resolve_artifact_file(&state, &task, &artifact, p));

    let (script_content, disk_path): (String, Option<PathBuf>) =
        if let Some(Ok((canon, _))) = disk_resolved {
            let text = if let Some(ref c) = artifact.content {
                c.clone()
            } else {
                match std::fs::read(&canon) {
                    Ok(b) => String::from_utf8_lossy(&b[..b.len().min(MAX_FILE_READ_BYTES)]).to_string(),
                    Err(e) => {
                        return err_resp(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!("Failed to read script file: {e}"),
                        );
                    }
                }
            };
            (text, Some(canon))
        } else if let Some(ref content) = artifact.content {
            (content.clone(), None)
        } else if let Some(Err(e)) = disk_resolved {
            return map_safe_file_err(e);
        } else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Artifact has no script content or file path to execute",
            );
        };

    if !is_shell_script_artifact(
        &artifact.kind,
        &artifact.title,
        artifact.path.as_deref(),
        Some(&script_content),
    ) {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Only shell script artifacts (.sh / #!/...sh) can be executed in the embedded terminal",
        );
    }

    let interpreter = resolve_script_interpreter(artifact.path.as_deref(), Some(&script_content));

    // Resolve cwd: explicit override -> Helium inference (with fast timeout) -> task workspace / repo root -> home.
    let primary_repo = resolve_task_primary_repo_dir(&state, &task);
    let (resolved_cwd, cwd_source): (String, &'static str) = if let Some(explicit) = req_body
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && FsPath::new(s).is_dir())
    {
        (explicit.to_string(), "explicit")
    } else {
        let candidates =
            collect_script_cwd_candidates(&workspace, primary_repo.as_deref(), disk_path.as_deref());
        let helium_pick = if req_body.skip_helium.unwrap_or(false) {
            None
        } else {
            infer_script_cwd_with_helium(
                &workspace,
                &task,
                &artifact.title,
                &script_content,
                &candidates,
                &settings,
            )
            .await
        };
        if let Some(picked) = helium_pick {
            (picked, "helium")
        } else if workspace.is_dir() {
            (workspace.to_string_lossy().to_string(), "workspace")
        } else if let Some(repo) = primary_repo.filter(|p| p.is_dir()) {
            (repo.to_string_lossy().to_string(), "workspace")
        } else {
            let home = dirs::home_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "/".to_string());
            (home, "home")
        }
    };

    let (exec_path, temp_path): (PathBuf, Option<PathBuf>) = if let Some(dp) = disk_path {
        (dp, None)
    } else {
        match write_temp_shell_script(&script_content) {
            Ok(tmp) => (tmp.clone(), Some(tmp)),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    };

    let script_name = FsPath::new(artifact.path.as_deref().unwrap_or(&artifact.title))
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&artifact.title)
        .to_string();
    let display_command = format!("{interpreter} {script_name}");

    match state
        .terminals
        .create_script_session(
            Some(task.id.clone()),
            Some(&resolved_cwd),
            &exec_path,
            &interpreter,
            display_command,
            req_body.cols,
            req_body.rows,
            temp_path,
        )
        .await
    {
        Ok(session) => (
            StatusCode::CREATED,
            Json(json!({
                "session": session,
                "cwd_source": cwd_source,
                "interpreter": interpreter,
                "script_name": script_name,
            })),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn format_open_annotations_for_prompt(
    artifacts: &[OrchArtifact],
    annotations: &[OrchArtifactAnnotation],
) -> String {
    if annotations.is_empty() {
        return String::new();
    }
    let mut out = vec!["## Open Artifact Annotations".to_string()];
    for (idx, ann) in annotations.iter().enumerate() {
        let art_title = artifacts
            .iter()
            .find(|a| a.id == ann.artifact_id)
            .map(|a| a.title.as_str())
            .unwrap_or("Artifact");
        let loc = if ann.kind == "pin" {
            let mut bits = Vec::new();
            if let Some(ref v) = ann.variant_id {
                bits.push(format!("variant: {v}"));
            }
            if let Some(ref lbl) = ann.element_label {
                bits.push(lbl.clone());
            }
            if let Some(ref sel) = ann.selector {
                bits.push(format!("`{sel}`"));
            }
            bits.join(" · ")
        } else {
            let mut bits = Vec::new();
            if let Some(ref h) = ann.heading {
                bits.push(format!("§ {h}"));
            }
            if let Some(ref q) = ann.quote {
                bits.push(format!("\"{}\"", compact_single_line(q, 100)));
            }
            bits.join(" · ")
        };
        let body = if ann.body.is_empty() {
            "See attached files"
        } else {
            ann.body.as_str()
        };
        if loc.is_empty() {
            out.push(format!("{}. **{}**: {}", idx + 1, art_title, body));
        } else {
            out.push(format!(
                "{}. **{}** ({}): {}",
                idx + 1,
                art_title,
                loc,
                body
            ));
        }
        if !ann.attachments.is_empty() {
            let files: Vec<String> = ann
                .attachments
                .iter()
                .map(|a| format!("{} ({})", a.original_name, a.filename))
                .collect();
            out.push(format!("   Files: {}", files.join(", ")));
        }
    }
    out.join("\n")
}

pub fn build_plan_approval_artifact_context(
    state: &AppState,
    task_id: &str,
    decision_id: &str,
) -> (String, Vec<(String, Vec<String>)>, Vec<Attachment>) {
    let all_artifacts = store::list_artifacts(&state.db, Some(task_id)).unwrap_or_default();
    let linked: Vec<OrchArtifact> = all_artifacts
        .into_iter()
        .filter(|a| a.decision_id.as_deref() == Some(decision_id))
        .collect();
    let mut sections = Vec::new();
    let primary_spec = linked
        .iter()
        .find(|a| a.kind == "spec" && (a.edited_by_user || a.version > 1))
        .or_else(|| linked.iter().find(|a| a.kind == "doc" && (a.edited_by_user || a.version > 1)));
    if let Some(spec) = primary_spec {
        if let Some(ref content) = spec.content {
            if !content.trim().is_empty() {
                sections.push(format!(
                    "## User-Edited Plan Spec (v{} — authoritative)\n\n{}",
                    spec.version,
                    cap_text(content, 20_000)
                ));
            }
        }
    }
    let linked_ids: Vec<String> = linked.iter().map(|a| a.id.clone()).collect();
    let open_anns =
        store::list_open_annotations_for_artifacts(&state.db, &linked_ids).unwrap_or_default();
    let mut sent_groups: Vec<(String, Vec<String>)> = Vec::new();
    if !open_anns.is_empty() {
        sections.push(format_open_annotations_for_prompt(&linked, &open_anns));
        let mut by_art: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for ann in &open_anns {
            by_art
                .entry(ann.artifact_id.clone())
                .or_default()
                .push(ann.id.clone());
        }
        sent_groups = by_art.into_iter().collect();
    }
    let files = open_anns.into_iter().flat_map(|a| a.attachments).collect();
    (sections.join("\n\n"), sent_groups, files)
}

fn append_new_attachments(
    target: &mut Vec<Attachment>,
    extra: impl IntoIterator<Item = Attachment>,
) {
    for attachment in extra {
        if !target.iter().any(|a| a.id == attachment.id) {
            target.push(attachment);
        }
    }
}

#[derive(Debug, Deserialize)]
struct SetTaskAutonomyBody {
    autonomy_mode: String,
}

async fn api_set_task_autonomy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetTaskAutonomyBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mode = AutonomyMode::parse_strict(&body.autonomy_mode)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let task = store::get_task(&state.db, &id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{id}' not found")))?;
    if task.status == OrchTaskStatus::Cancelled {
        return Err((
            StatusCode::CONFLICT,
            format!("Task '{id}' is cancelled and cannot change autonomy mode"),
        ));
    }
    let updated = store::update_task(
        &state.db,
        &id,
        UpdateOrchTaskParams {
            autonomy_mode: Some(mode),
            ..Default::default()
        },
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{id}' not found")))?;
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    let (final_task, resolved_ids) = if mode == AutonomyMode::Full {
        auto_resolve_pending_decisions_for_task(&state, &updated).await?
    } else {
        (updated, Vec::new())
    };
    Ok(Json(json!({
        "task": final_task,
        "auto_resolved_decision_ids": resolved_ids
    })))
}

#[derive(Debug, Deserialize)]
struct SetTaskLoopBody {
    config: Option<OrchLoopConfig>,
}

async fn api_set_task_loop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetTaskLoopBody>,
) -> Response {
    match super::loop_runner::configure_loop(&state, &id, body.config).await {
        Ok(task) => Json(json!({ "task": task })).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

#[derive(Debug, Deserialize)]
struct StopTaskLoopBody {
    #[serde(default)]
    graceful: bool,
}

async fn api_stop_task_loop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<StopTaskLoopBody>,
) -> Response {
    match super::loop_runner::stop_loop(&state, &id, body.graceful).await {
        Ok(task) => Json(json!({ "task": task })).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

pub(crate) async fn auto_resolve_pending_decisions_for_task(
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
        )
        .await?;
        resolved_ids.push(dec.id);
    }

    let latest = store::get_task(&state.db, &task.id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok((latest.unwrap_or_else(|| task.clone()), resolved_ids))
}

#[allow(clippy::too_many_arguments)]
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
) -> Result<OrchDecision, (StatusCode, String)> {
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
    )
    .await
}

/// The caller must hold the decision's `plan_reply_lock_for`.
#[allow(clippy::too_many_arguments)]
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
) -> Result<OrchDecision, (StatusCode, String)> {
    let decision = store::get_decision(&state.db, decision_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Decision '{decision_id}' not found")))?;
    if decision.status != "pending" {
        return Err((
            StatusCode::CONFLICT,
            format!("Decision '{decision_id}' is already {}", decision.status),
        ));
    }
    let blocked = store::get_task(&state.db, &decision.task_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .and_then(|t| blockers::refusal(&t));
    if let Some(refusal) = blocked {
        return Err((StatusCode::CONFLICT, refusal));
    }

    if decision.kind == "results" {
        return Err((
            StatusCode::CONFLICT,
            "The user picks results on the results card".to_string(),
        ));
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
                ));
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
        return Err((StatusCode::BAD_REQUEST, "answer is required".to_string()));
    };

    if resume {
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
        ));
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

    // When a Plan Card is approved (not revised), apply any opted-in Stage-2 build model
    // override (e.g. `gemini-pro-orchestrator-neon`) and persist it on the task so all
    // remaining build turns and follow-ups continue on the switched model.
    if is_plan && !is_plan_revise {
        subthreads::close_open_subthreads_for_transition(state, &resolved.task_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        if let Some(requested_model) = model.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(ref t) = task {
                if t.status != OrchTaskStatus::Cancelled {
                    let next_agent =
                        resolve_agent_for_model_switch(&t.agent_id, agent_id, requested_model);
                    let (next_agent, requested_model) =
                        fallback::approved_build_choice(&state.db, next_agent, requested_model);
                    let requested_model = requested_model.as_str();
                    let agent_changed = next_agent != t.agent_id;
                    let model_changed = requested_model != t.model;
                    let next_tier = infer_model_tier_for_task(&state.db, requested_model, None)
                        .unwrap_or_else(|| "orchestrator_neon".to_string());
                    let tier_changed = t.model_tier.as_deref() != Some(next_tier.as_str());
                    if agent_changed || model_changed || tier_changed {
                        let updated = store::update_task(
                            &state.db,
                            &t.id,
                            UpdateOrchTaskParams {
                                agent_id: Some(next_agent),
                                model: Some(requested_model.to_string()),
                                model_tier: Some(Some(next_tier)),
                                ..Default::default()
                            },
                        )
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
                        if let Some(updated) = updated {
                            if agent_changed {
                                let _ = state.acp_manager.evict_chat_sessions(&updated.id).await;
                            }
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

    if resume {
        if let Some(t) = task {
            if t.status != OrchTaskStatus::Cancelled {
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
                    for (aid, ids) in sent_groups {
                        let _ = store::mark_artifact_annotations_sent(&state.db, &aid, Some(&ids));
                    }
                    let extra_block = if artifact_ctx.is_empty() {
                        String::new()
                    } else {
                        format!("\n\n{artifact_ctx}")
                    };
                    format!(
                        "Plan approved for \"{}\" (decision_id: `{}`).{wt_note}\n\nSettled decisions & guidance:\n{}{extra_block}\n\nImplement the approved plan, verify end-to-end, and call `task_complete` with a domain-first summary (Capabilities Added, Domains & Subdomains, Data Contracts when changed, a compact 1–2 line `> [!TIP]` Why / Mental model note, and verification results — omit empty sections and skip file-by-file edit lists).",
                        resolved.title, resolved.id, final_answer
                    )
                } else {
                    format!(
                        "Decision resolved for \"{}\" (decision_id: `{}`):\n\n{}\n\nContinue with the task using this decision.",
                        resolved.title, resolved.id, final_answer
                    )
                };
                let prompt = match &agreed {
                    Some(agreed) => {
                        append_new_attachments(&mut attachments, agreed.attachments.iter().cloned());
                        format!("{prompt}\n\n{}", agreed.prompt)
                    }
                    None => prompt,
                };
                let sent =
                    continue_task_turn(state.clone(), t.id, prompt, attachments).await;
                if let (Err(e), Some(_)) = (sent, &agreed) {
                    plan_replies::reopen_plan(state, decision_id)
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
                    return Err((
                        StatusCode::CONFLICT,
                        format!("Could not send the agreed plan changes to the thread: {e}"),
                    ));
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

async fn api_resolve_decision(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ResolveDecisionBody>,
) -> Response {
    let resume = body.resume.unwrap_or(true);
    match resolve_decision_with_attachments(
        &state,
        &id,
        &body.answer,
        body.option_id.as_deref(),
        body.action.as_deref(),
        resume,
        body.attachments,
        body.model.as_deref(),
        body.agent_id.as_deref(),
    )
    .await
    {
        Ok(decision) => Json(decision).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

/// What dismissing a thread's last card does to it.
async fn end_dismissed_task(state: &AppState, task_id: &str, kind: &str) -> Result<(), String> {
    match kind {
        "plan" => close_task(state, task_id).await,
        "results" => subthreads::close_parent(state, task_id).await,
        _ => cancel_task_impl(state, task_id).await.map(|_| ()),
    }
}

async fn api_show_results(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match subthreads::show_results(&state, &id).await {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

/// why: Detached so a client disconnect can't stop between the merge and the parent's next turn.
async fn api_continue_results(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ContinueResultsBody>,
) -> Response {
    let handle = tokio::spawn(async move {
        subthreads::continue_with(
            &state,
            &id,
            &body.picked_ids,
            &body.note,
            body.attachments,
            body.mode.as_deref(),
        )
        .await
    });
    match handle.await {
        Ok(Ok(decision)) => Json(decision).into_response(),
        Ok(Err((status, msg))) => err_resp(status, msg),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_dismiss_decision(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let lock = state.orchestrator.plan_reply_lock_for(&id).await;
    let _guard = lock.lock().await;
    let decision = match store::get_decision(&state.db, &id) {
        Ok(Some(d)) => d,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if decision.status != "pending" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Decision '{id}' is already {}", decision.status),
        );
    }
    let dismissed = match store::resolve_decision(&state.db, &id, "dismissed", None) {
        Ok(Some(d)) => d,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    super::decision_chat::evict_decision_chat_sessions(&state, &id).await;
    if let Err(e) = plan_replies::close_open_replies(&state, &id).await {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    if let Err(e) = plan_side_chat::close_open_side_chats(&state, &id).await {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let task = store::get_task(&state.db, &dismissed.task_id)
        .ok()
        .flatten();
    let task_title = task.as_ref().map(|t| t.title.clone()).unwrap_or_default();
    state.orchestrator.publish_event(
        &state,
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
            if let Err(e) = end_dismissed_task(&state, &t.id, &dismissed.kind).await {
                return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
        }
    }
    Json(dismissed).into_response()
}

#[derive(Debug, Deserialize)]
pub struct CreateRoutingFeedbackBody {
    #[serde(default)]
    pub expected_tier: Option<String>,
    #[serde(default)]
    pub expected_model: Option<String>,
    #[serde(default)]
    pub expected_agent_id: Option<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub switch_active_thread: bool,
}

async fn api_create_task_routing_feedback(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateRoutingFeedbackBody>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let normalized_expected_tier = match normalize_routing_tier(body.expected_tier.as_deref()) {
        Ok(t) => t,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };
    let explicit_model = body
        .expected_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let explicit_agent = body
        .expected_agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if normalized_expected_tier.is_none() && explicit_model.is_none() {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Either expected_tier or expected_model is required",
        );
    }

    let (resolved_expected_agent, resolved_expected_model) = if let Some(ref model_id) = explicit_model
    {
        let agent =
            resolve_agent_for_model_switch(&task.agent_id, explicit_agent.as_deref(), model_id);
        (agent, model_id.clone())
    } else {
        match resolve_model_for_tier(&state.db, normalized_expected_tier.as_deref()) {
            Ok((agent, model_id)) => (explicit_agent.unwrap_or(agent), model_id),
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
        }
    };

    let project_name = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.name);

    let prompt_snippet = {
        let from_goal = task.goal.trim();
        if !from_goal.is_empty() {
            cap_text(from_goal, 600)
        } else {
            store::list_task_messages(&state.db, &task.id)
                .ok()
                .and_then(|msgs| {
                    msgs.into_iter()
                        .find(|m| m.role == "user" && !m.content.trim().is_empty())
                        .map(|m| cap_text(&m.content, 600))
                })
                .unwrap_or_else(|| cap_text(&task.title, 600))
        }
    };

    let actual_tier =
        infer_model_tier_for_task(&state.db, &task.model, task.model_tier.as_deref());

    let feedback = match store::create_routing_feedback(
        &state.db,
        CreateOrchRoutingFeedbackParams {
            task_id: Some(task.id.clone()),
            task_title: task.title.clone(),
            prompt_snippet,
            project_id: task.project_id.clone(),
            project_name,
            actual_agent_id: task.agent_id.clone(),
            actual_model: task.model.clone(),
            actual_tier,
            actual_task_class: task.task_class.clone(),
            expected_agent_id: Some(resolved_expected_agent.clone()),
            expected_model: Some(resolved_expected_model.clone()),
            expected_tier: normalized_expected_tier.clone(),
            reason: body.reason,
        },
    ) {
        Ok(fb) => fb,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let mut updated_task = task.clone();
    let mut switched = false;
    let can_switch = !matches!(
        task.status,
        OrchTaskStatus::Testing
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Shipping
            | OrchTaskStatus::Completed
            | OrchTaskStatus::Failed
            | OrchTaskStatus::Cancelled
    );

    if body.switch_active_thread && can_switch {
        let was_running =
            state.orchestrator.is_task_active(&id).await || task.status == OrchTaskStatus::Running;
        let model_or_agent_changed =
            resolved_expected_agent != task.agent_id || resolved_expected_model != task.model;

        if was_running {
            state.orchestrator.stop_active_task(&id).await;
        }

        if model_or_agent_changed || normalized_expected_tier != task.model_tier {
            if let Ok(Some(next)) = store::update_task(
                &state.db,
                &id,
                UpdateOrchTaskParams {
                    agent_id: Some(resolved_expected_agent),
                    model: Some(resolved_expected_model),
                    model_tier: Some(normalized_expected_tier),
                    status: if was_running {
                        Some(OrchTaskStatus::Queued)
                    } else {
                        None
                    },
                    current_activity: if was_running { Some(None) } else { None },
                    ..Default::default()
                },
            ) {
                let _ = state.acp_manager.evict_chat_sessions(&next.id).await;
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: next.clone() });
                updated_task = next;
                switched = true;
            }
        }

        if was_running && switched {
            let restart_prompt = store::list_task_messages(&state.db, &id)
                .ok()
                .and_then(|msgs| {
                    msgs.into_iter()
                        .rev()
                        .find(|m| m.role == "user" && !m.content.trim().is_empty())
                        .map(|m| m.content)
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| updated_task.goal.clone());
            if !restart_prompt.trim().is_empty() {
                if let Ok(restarted) = continue_task_turn(
                    state.clone(),
                    id.clone(),
                    restart_prompt,
                    Vec::new(),
                )
                .await
                {
                    updated_task = restarted;
                }
            }
        }
    }

    Json(json!({
        "feedback": feedback,
        "task": updated_task,
        "switched": switched,
    }))
    .into_response()
}

async fn api_list_routing_feedback(State(state): State<AppState>) -> Response {
    match store::list_routing_feedback(&state.db, Some(200)) {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_delete_routing_feedback(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::delete_routing_feedback(&state.db, &id) {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Routing feedback not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_clear_routing_feedback(State(state): State<AppState>) -> Response {
    match store::clear_routing_feedback(&state.db) {
        Ok(deleted) => Json(json!({ "cleared": true, "deleted": deleted })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_list_orphan_worktrees(State(state): State<AppState>) -> Response {
    match super::worktree_gc::find_orphan_worktrees(&state.db) {
        Ok(report) => Json(report).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_prune_orphan_worktrees(State(state): State<AppState>) -> Response {
    match super::worktree_gc::prune_orphan_worktrees(&state.db).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_retry_plan_explainer(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let decision = match store::get_decision(&state.db, &id) {
        Ok(Some(d)) => d,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if decision.kind != "plan" {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Only plan decisions support explainer videos",
        );
    }
    if let Err(e) = plan_explainer::retry_for_decision(&state, &decision) {
        return err_resp(StatusCode::BAD_REQUEST, e);
    }
    Json(json!({ "ok": true, "status": "queued" })).into_response()
}
