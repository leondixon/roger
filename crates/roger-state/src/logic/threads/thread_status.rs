use super::subthreads::is_waiting_on_subthreads;
use super::text::non_empty;
use super::thread_blocking::is_thread_blocked;
use super::thread_context::{format_thread_status_label, resolve_thread_status_tone};
use roger_protocol::{OrchTask, OrchTaskStatus, StatusRefTone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadStatus {
    pub label: &'static str,
    pub tone: StatusRefTone,
}

fn has_pending_push_error(task: &OrchTask) -> bool {
    non_empty(task.merge_push_error.as_deref()).is_some()
        && non_empty(task.acknowledged_at.as_deref()).is_none()
}

fn is_set(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|text| !text.is_empty())
}

/// why: the backend applies the same rule in `status_refs.rs`, with matching test cases.
pub fn describe_thread_status(task: &OrchTask) -> ThreadStatus {
    let status = |label, tone| ThreadStatus { label, tone };
    if is_thread_blocked(task) {
        return status("Blocked", StatusRefTone::Muted);
    }
    if task.is_safeguard_blocked() && task.status == OrchTaskStatus::NeedsDecision {
        return status("Blocked by safeguards", StatusRefTone::Warn);
    }
    if is_waiting_on_subthreads(task) {
        return status("Waiting for sub-threads", StatusRefTone::Live);
    }
    // why: a merged or closed thread that is working again reports that work instead.
    if task.status == OrchTaskStatus::Completed {
        if is_set(&task.merged_at) {
            return if has_pending_push_error(task) {
                status("Merged, not pushed", StatusRefTone::Warn)
            } else {
                status("Merged", StatusRefTone::Done)
            };
        }
        if is_set(&task.acknowledged_at) {
            return status("Closed", StatusRefTone::Muted);
        }
    }
    status(
        format_thread_status_label(
            task.status,
            task.merge_queued,
            &task.work_stage,
            task.conflict_resolution.is_some(),
        ),
        resolve_thread_status_tone(task.status, 0, task.merge_queued),
    )
}
