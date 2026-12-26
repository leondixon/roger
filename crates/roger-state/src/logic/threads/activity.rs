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

#[cfg(test)]
mod tests {
    use super::*;

    fn label(source: &str, model: Option<&str>) -> String {
        format_activity_model_label(&OrchActivitySummary {
            source: source.into(),
            model: model.map(str::to_owned),
            ..Default::default()
        })
    }

    #[test]
    fn formats_model_attribution_labels_per_summarizer_source() {
        let model = Some("Gemini 4 Helium");
        assert_eq!(label("helium", model), "Summarized by Gemini 4 Helium");
        assert_eq!(label("helium", None), "Summarized by Helium");
        assert_eq!(label("gemini_flash", model), "Summarized by Gemini Flash");
        assert_eq!(label("claude_haiku", model), "Summarized by Claude Haiku");
        assert_eq!(label("deterministic", None), "Quick breakdown");
    }

    #[test]
    fn formats_raw_tool_log_toggle_label_with_counts_and_expanded_state() {
        assert_eq!(
            format_raw_log_toggle_label(false, 12, 3),
            "Show raw tool log (12)"
        );
        assert_eq!(
            format_raw_log_toggle_label(true, 12, 3),
            "Hide raw tool log (12)"
        );
        assert_eq!(
            format_raw_log_toggle_label(false, 0, 4),
            "Show full dialogue (4)"
        );
        assert_eq!(
            format_raw_log_toggle_label(true, 0, 4),
            "Hide full dialogue (4)"
        );
        assert_eq!(
            format_raw_log_toggle_label(false, 0, 0),
            "Show raw tool log"
        );
    }

    #[test]
    fn classifies_live_and_waiting_task_statuses() {
        use OrchTaskStatus::*;
        for status in [Running, Testing, Shipping] {
            assert!(status.is_live());
        }
        for status in [ReadyToShip, Queued, Paused, Completed] {
            assert!(!status.is_live());
        }
        for status in [NeedsDecision, NeedsApproval, Paused] {
            assert!(is_waiting_task_status(status));
        }
        assert!(!is_waiting_task_status(Running));
    }
}
