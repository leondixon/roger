mod annotations;
mod artifacts;
mod decisions;
mod files;
pub(super) mod merges;
mod overview;
mod model_switch;
mod routing_feedback;
pub(super) mod tasks;

pub(super) use super::artifacts::{
    artifact_html, local_artifact_file_path, resolve_safe_artifact_file_path,
};
#[cfg(feature = "desktop")]
pub(super) use super::artifacts::resolve_artifact_file;
#[cfg(all(test, feature = "desktop"))]
pub(super) use super::artifacts::prepare_design_preview_html;
pub use super::artifacts::read_artifact_text;
#[cfg(test)]
#[cfg(all(feature = "desktop", target_os = "macos"))]
pub(crate) use super::artifacts::MOCKUP_PREVIEW_CSP;
pub(super) use super::decisions::resolve_decision_locked;
pub use super::decisions::{
    auto_resolve_pending_decisions_for_task, resolve_decision_with_attachments,
};
pub(super) use super::merging::{cancel_queued_merge_impl, resolve_task_merge_base};
pub use super::merging::resolve_task_primary_repo_dir;
pub use super::merging::capture_task_git_diff;
pub(crate) use super::merging::{capture_task_review_diff, maybe_run_queued_merge};
pub(super) use super::task_lifecycle::DEFAULT_RESUME_PROMPT;
#[cfg(test)]
pub(crate) use super::task_lifecycle::cancel_task_impl;
pub use super::task_lifecycle::{
    discard_unstarted_task, reconcile_stale_runtime_tasks, stop_task_impl,
};
#[cfg(test)]
pub(crate) use super::task_lifecycle::reconcile_interrupted_tasks;
pub(super) use super::workspace_files::MAX_ARTIFACT_DOWNLOAD_BYTES;
#[cfg(feature = "desktop")]
pub(super) use super::workspace_files::{
    image_content_type, write_safe_workspace_text, MAX_IMAGE_READ_BYTES,
};
pub use super::workspace_files::{read_safe_workspace_text, SafeFileError};

use self::annotations::{
    api_create_artifact_annotation, api_delete_artifact_annotation, api_list_artifact_annotations,
    api_mark_artifact_annotations_sent, api_update_artifact_annotation,
};
use self::artifacts::{
    api_artifact_change_summary, api_artifact_content, api_artifact_download, api_artifact_media,
    api_artifact_preview, api_artifact_run_terminal, api_artifact_still, api_get_artifact,
    api_list_artifact_revisions, api_restore_artifact_revision, api_update_artifact,
};
use self::decisions::{
    api_continue_results, api_dismiss_decision, api_resolve_decision, api_show_results,
};
#[cfg(feature = "desktop")]
use self::decisions::{api_generate_task_explainer, api_retry_plan_explainer};
use self::files::{
    api_task_diff, api_task_file, api_task_guide, api_task_guide_generate, api_task_image,
};
use self::merges::{
    api_accept_task, api_cancel_queued_merge, api_check_task_merge, api_merge_task,
};
use self::overview::{
    api_get_orchestrator, api_get_orchestrator_repo_activity, api_get_status,
    api_list_orphan_worktrees, api_prune_orphan_worktrees, api_reset_orchestrator,
};
use self::routing_feedback::{
    api_clear_routing_feedback, api_create_task_routing_feedback, api_delete_routing_feedback,
    api_list_routing_feedback,
};
use self::tasks::{
    api_block_task, api_cancel_task, api_delete_task, api_delete_queued_message,
    api_drain_queued_messages, api_get_task, api_get_ticket_waves, api_list_tasks, api_resume_task,
    api_send_task_message, api_set_task_autonomy, api_set_task_loop, api_set_task_node,
    api_spawn_followup_task,
    api_spawn_ticket_batch, api_start_task_now, api_stop_task, api_stop_task_loop,
    api_task_catch_up, api_task_get_test_run, api_task_run_targets,
    api_task_start_test_run, api_task_stop_test_run, api_task_stop_test_run_by_id,
    api_unblock_task, api_update_queued_message,
};
#[cfg(feature = "desktop")]
use super::artifact_side_chat;
use super::plan_replies;
#[cfg(feature = "desktop")]
use super::plan_side_chat;
#[cfg(feature = "desktop")]
use super::standalone_chat;
use super::thread_proposals;
use crate::state::AppState;
use crate::workspace::git_diff::MergeBlockerInfo;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use serde_json::json;

pub(super) fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}


pub(super) fn blocker_err_resp(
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


pub(super) fn safe_file_err_parts(err: SafeFileError) -> (StatusCode, String) {
    match err {
        SafeFileError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
        SafeFileError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
        SafeFileError::NotFound(m) => (StatusCode::NOT_FOUND, m),
        SafeFileError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
    }
}

pub(super) fn map_safe_file_err(err: SafeFileError) -> Response {
    let (status, message) = safe_file_err_parts(err);
    err_resp(status, message)
}

pub fn orchestrator_router() -> Router<AppState> {
    let router = Router::new()
        .merge(super::slack_threads::router())
        .route("/api/orchestrator", get(api_get_orchestrator))
        .route(
            "/api/orchestrator/repo-activity",
            get(api_get_orchestrator_repo_activity),
        )
        .route("/api/orchestrator/reset", post(api_reset_orchestrator))
        .route("/api/orchestrator/status", get(api_get_status))
        .route(
            "/api/orchestrator/define",
            post(super::define::define_term),
        )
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
            "/api/orchestrator/tasks/{id}/node",
            post(api_set_task_node),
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
            "/api/orchestrator/tasks/{id}/catch-up",
            post(api_task_catch_up),
        )
        .route(
            "/api/orchestrator/tasks/{id}/routing-feedback",
            post(api_create_task_routing_feedback),
        )
        .route(
            "/api/orchestrator/tasks/{id}/model",
            post(model_switch::api_switch_task_model),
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
            "/api/orchestrator/tasks/{id}/show-results",
            post(api_show_results),
        )
        .route(
            "/api/orchestrator/tasks/{id}/machine-run/start",
            post(super::machine_runs::api_start_machine_run),
        )
        .route(
            "/api/orchestrator/tasks/{id}/machine-run/{node_id}/run",
            post(super::machine_runs::api_run_on_machine),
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
        .merge(thread_proposals::router());
    #[cfg(feature = "desktop")]
    let router = router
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
            "/api/orchestrator/decisions/{id}/explainer/retry",
            post(api_retry_plan_explainer),
        )
        .route(
            "/api/orchestrator/tasks/{id}/explainer/generate",
            post(api_generate_task_explainer),
        )
        .route(
            "/api/orchestrator/decisions/{id}/refinements",
            post(plan_side_chat::api_create_refinements),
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
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/messages",
            post(plan_side_chat::api_send_side_chat_message),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/stop",
            post(plan_side_chat::api_stop_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/retry",
            post(plan_side_chat::api_retry_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/settle",
            post(plan_side_chat::api_settle_side_chat),
        )
        .route(
            "/api/orchestrator/decisions/{id}/side-chats/{chat_id}/revert",
            post(plan_side_chat::api_revert_side_chat),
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
        .merge(standalone_chat::router());
    router
}
