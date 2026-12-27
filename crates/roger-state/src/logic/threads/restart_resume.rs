use super::text::non_empty;
use super::time::parse_ms;
use roger_protocol::{OrchTask, OrchTaskStatus};

pub const RESUME_TOAST_SETTLE_MS: i64 = 1500;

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
