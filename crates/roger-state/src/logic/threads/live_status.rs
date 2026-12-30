use super::subthreads::is_waiting_on_subthreads;
use super::text::non_empty;
use super::thread_blocking::is_thread_blocked;
use super::thread_status::describe_thread_status;
use super::threads_hud::testing_before_merge;
use roger_protocol::{OrchTask, OrchTaskStatus, StatusRefTone};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStatus {
    pub text: String,
    pub tone: StatusRefTone,
    pub working: bool,
}

pub fn describe_live_status(task: &OrchTask, activity: Option<&str>) -> Option<LiveStatus> {
    if is_thread_blocked(task) {
        return None;
    }
    let activity = non_empty(activity.map(str::trim));
    let base = non_empty(task.base_branch.as_deref()).unwrap_or("main");
    let (text, working) = if task.merge_in_progress {
        (format!("Merging into {base}…"), true)
    } else if task.status == OrchTaskStatus::Shipping {
        shipping(task, activity, base)
    } else if is_waiting_on_subthreads(task) {
        ("Waiting for its sub-threads".to_string(), false)
    } else if task.status.is_live() {
        let text = activity.unwrap_or("Working…");
        (text.to_string(), !is_wait(text))
    } else if let Some(testing) = testing_before_merge(task) {
        let working = !is_wait(&testing);
        (testing, working)
    } else if task.status == OrchTaskStatus::Queued {
        let reason = non_empty(task.queue_reason.as_deref().map(str::trim));
        (reason.unwrap_or("Waiting to start").to_string(), false)
    } else {
        return None;
    };
    Some(LiveStatus {
        text,
        tone: describe_thread_status(task).tone,
        working,
    })
}

fn is_wait(text: &str) -> bool {
    text.starts_with("Waiting ")
}

fn shipping(task: &OrchTask, activity: Option<&str>, base: &str) -> (String, bool) {
    if let Some(waiting) = activity.filter(|text| is_wait(text)) {
        return (waiting.to_string(), false);
    }
    match testing_before_merge(task) {
        Some(testing) => {
            let working = !is_wait(&testing);
            (testing, working)
        }
        None => (format!("Waiting to merge into {base}…"), false),
    }
}
