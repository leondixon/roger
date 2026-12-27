use roger_protocol::{OrchActivitySummary, OrchTaskStatus};

pub fn format_activity_model_label(summary: &OrchActivitySummary) -> String {
    match summary.source.as_str() {
        "helium" => match summary.model.as_deref().filter(|model| !model.is_empty()) {
            Some(model) => format!("Summarized by {model}"),
            None => "Summarized by Helium".into(),
        },
        "gemini_flash" => "Summarized by Gemini Flash".into(),
        "claude_haiku" => "Summarized by Claude Haiku".into(),
        _ => "Quick breakdown".into(),
    }
}

pub fn format_raw_log_toggle_label(
    expanded: bool,
    tool_call_count: usize,
    message_count: usize,
) -> String {
    let verb = if expanded { "Hide" } else { "Show" };
    if tool_call_count > 0 {
        format!("{verb} raw tool log ({tool_call_count})")
    } else if message_count > 0 {
        format!("{verb} full dialogue ({message_count})")
    } else {
        format!("{verb} raw tool log")
    }
}

pub fn is_waiting_task_status(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval | OrchTaskStatus::Paused
    )
}
