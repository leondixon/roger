pub fn format_steps_label(tool_call_count: usize, message_count: usize) -> String {
    let counted = |count: usize, noun: &str| {
        let plural = if count == 1 { "" } else { "s" };
        format!("Steps · {count} {noun}{plural}")
    };
    if tool_call_count > 0 {
        counted(tool_call_count, "tool call")
    } else if message_count > 0 {
        counted(message_count, "message")
    } else {
        "Steps".to_string()
    }
}
