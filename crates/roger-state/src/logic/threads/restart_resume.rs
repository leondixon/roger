use super::text::non_empty;
use super::time::parse_ms;
use roger_protocol::{OrchTask, OrchTaskStatus};

pub const RESUME_TOAST_SETTLE_MS: i64 = 1500;
pub const RESUME_ANNOUNCED_STORAGE_KEY: &str = "roger.orchestrator.lastAnnouncedResume";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartResume<'a> {
    pub at: &'a str,
    pub count: usize,
}

fn resumed_at(task: &OrchTask) -> Option<&str> {
    let is_active = matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
    );
    non_empty(task.auto_resumed_at.as_deref()).filter(|_| is_active)
}

pub fn is_resumed_after_restart(task: &OrchTask) -> bool {
    resumed_at(task).is_some()
}

/// why: every thread resumed by the same restart shares one timestamp.
pub fn latest_restart_resume(tasks: &[OrchTask]) -> Option<RestartResume<'_>> {
    let times = || tasks.iter().filter_map(resumed_at);
    let at = times().reduce(|latest, at| {
        if parse_ms(at) > parse_ms(latest) {
            at
        } else {
            latest
        }
    })?;
    let count = times().filter(|time| *time == at).count();
    Some(RestartResume { at, count })
}

pub fn format_restart_resume_toast(count: usize) -> String {
    let noun = if count == 1 { "thread" } else { "threads" };
    format!("Resumed {count} {noun} after a restart")
}

#[cfg(test)]
mod tests {
    use super::super::testing::task;
    use super::*;
    use serde_json::json;

    const OLD: &str = "2026-12-23T10:00:00.000Z";
    const NEW: &str = "2026-12-23T11:00:00.000Z";

    fn resumed(status: &str, at: Option<&str>) -> OrchTask {
        task("t", status, json!({ "auto_resumed_at": at }))
    }

    #[test]
    fn labels_a_thread_only_while_its_resumed_turn_is_live() {
        assert!(is_resumed_after_restart(&resumed("running", Some(NEW))));
        assert!(is_resumed_after_restart(&resumed(
            "needs_approval",
            Some(NEW)
        )));
        assert!(!is_resumed_after_restart(&resumed("paused", Some(NEW))));
        assert!(!is_resumed_after_restart(&resumed("running", None)));
    }

    #[test]
    fn counts_only_the_threads_from_the_latest_restart() {
        let tasks = [
            resumed("running", Some(OLD)),
            resumed("running", Some(NEW)),
            resumed("needs_approval", Some(NEW)),
            resumed("paused", Some(NEW)),
            resumed("running", None),
        ];
        assert_eq!(
            latest_restart_resume(&tasks),
            Some(RestartResume { at: NEW, count: 2 })
        );
        assert_eq!(latest_restart_resume(&tasks[4..]), None);
    }

    #[test]
    fn words_the_toast_for_one_or_many_threads() {
        assert_eq!(
            format_restart_resume_toast(1),
            "Resumed 1 thread after a restart"
        );
        assert_eq!(
            format_restart_resume_toast(3),
            "Resumed 3 threads after a restart"
        );
    }
}
