use super::text::starts_with_ignore_case;
use roger_protocol::ToolCallRecord;

const SCHEDULER_TOOLS: [&str; 12] = [
    "schedule",
    "manage_task",
    "schedulewakeup",
    "schedule_wakeup",
    "croncreate",
    "cron_create",
    "cronlist",
    "cron_list",
    "crondelete",
    "cron_delete",
    "taskoutput",
    "task_output",
];

fn is_scheduler_title(title: &str) -> bool {
    let title = title.trim();
    let name = if starts_with_ignore_case(title, "run")
        && title["run".len()..].starts_with(char::is_whitespace)
    {
        title["run".len()..].trim_start()
    } else {
        title
    };
    SCHEDULER_TOOLS.iter().any(|tool| {
        starts_with_ignore_case(name, tool) && {
            let arguments = name[tool.len()..].trim_start();
            arguments.is_empty()
                || (arguments.starts_with([':', '(']) && !arguments.contains(['\n', '\r']))
        }
    })
}

/// why: these calls would only clutter a work status.
pub fn is_internal_scheduler_tool_call(call: &ToolCallRecord) -> bool {
    let kind = call.kind.trim();
    (kind.is_empty() || kind.eq_ignore_ascii_case("other")) && is_scheduler_title(&call.title)
}
