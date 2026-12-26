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

/// The one answer to "what is this thread doing". The backend applies the same rule in
/// `status_refs.rs`, and its test cases match the ones below.
pub fn describe_thread_status(task: &OrchTask) -> ThreadStatus {
    let status = |label, tone| ThreadStatus { label, tone };
    if is_thread_blocked(task) {
        return status("Blocked", StatusRefTone::Muted);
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

#[cfg(test)]
mod tests {
    use super::super::testing::task;
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn describes_every_shared_case() {
        use StatusRefTone::*;
        let at = "2026-12-23T11:00:00Z";
        let blocker = |id: &str, outcome: Option<&str>| json!({ "task_id": id, "title": "Orbit mock", "outcome": outcome });
        let resolution =
            json!({ "mode": "merge", "base_branch": "main", "files": ["a.ts"], "attempts": 1 });
        let cases: Vec<(&str, Value, &str, StatusRefTone)> = vec![
            (
                "running",
                json!({ "work_stage": "research" }),
                "Research",
                Live,
            ),
            (
                "running",
                json!({ "work_stage": "planning" }),
                "Planning",
                Live,
            ),
            (
                "running",
                json!({ "work_stage": "building" }),
                "Building",
                Live,
            ),
            (
                "running",
                json!({ "work_stage": "building", "conflict_resolution": resolution }),
                "Resolving conflicts",
                Live,
            ),
            ("testing", json!({ "merge_queued": true }), "Testing", Live),
            (
                "running",
                json!({ "merge_queued": true }),
                "Merge queued",
                Live,
            ),
            (
                "shipping",
                json!({ "merge_in_progress": true }),
                "Shipping",
                Live,
            ),
            ("ready_to_ship", json!({}), "Ready to ship", Warn),
            ("needs_decision", json!({}), "Needs decision", Warn),
            ("needs_approval", json!({}), "Needs approval", Warn),
            ("paused", json!({}), "Paused", Warn),
            (
                "paused",
                json!({ "unfinished_subthreads": 2 }),
                "Waiting for sub-threads",
                Live,
            ),
            (
                "paused",
                json!({ "unfinished_subthreads": 2, "waits_held": true }),
                "Paused",
                Warn,
            ),
            ("queued", json!({}), "Queued", Muted),
            (
                "needs_decision",
                json!({ "blocked_by": [blocker("otask_a", Some("merged")), blocker("otask_b", None)] }),
                "Blocked",
                Muted,
            ),
            (
                "needs_decision",
                json!({ "blocked_by": [blocker("otask_a", Some("merged"))] }),
                "Needs decision",
                Warn,
            ),
            ("completed", json!({}), "Completed", Done),
            ("completed", json!({ "merged_at": at }), "Merged", Done),
            (
                "completed",
                json!({ "merged_at": at, "acknowledged_at": at }),
                "Merged",
                Done,
            ),
            (
                "completed",
                json!({ "merged_at": at, "merge_push_error": "rejected" }),
                "Merged, not pushed",
                Warn,
            ),
            (
                "completed",
                json!({ "acknowledged_at": at }),
                "Closed",
                Muted,
            ),
            (
                "running",
                json!({ "work_stage": "building", "merged_at": at }),
                "Building",
                Live,
            ),
            ("failed", json!({ "error": "boom" }), "Failed", Fail),
            ("cancelled", json!({}), "Cancelled", Muted),
        ];
        for (status, patch, label, tone) in cases {
            let described = describe_thread_status(&task("t", status, patch.clone()));
            assert_eq!(described, ThreadStatus { label, tone }, "{status} {patch}");
        }
    }
}
