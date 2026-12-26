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

/// Agent scheduling and background polling, which would only clutter a work status.
pub fn is_internal_scheduler_tool_call(call: &ToolCallRecord) -> bool {
    let kind = call.kind.trim();
    (kind.is_empty() || kind.eq_ignore_ascii_case("other")) && is_scheduler_title(&call.title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_internal(kind: &str, title: &str) -> bool {
        is_internal_scheduler_tool_call(&ToolCallRecord {
            kind: kind.to_string(),
            title: title.to_string(),
            ..ToolCallRecord::default()
        })
    }

    #[test]
    fn scheduler_tools_are_internal() {
        for title in [
            "schedule",
            "Run manage_task",
            "ScheduleWakeup: in 5 minutes",
            "schedule_wakeup",
            "CronCreate(every hour)",
            "cron_list",
            "cron_delete (3)",
            " TaskOutput ",
        ] {
            assert!(is_internal("", title), "{title}");
            assert!(is_internal("Other", title), "{title}");
        }
    }

    #[test]
    fn real_work_is_not_internal() {
        for title in [
            "",
            "schedule a meeting",
            "Run tests",
            "runschedule",
            "manage_tasks",
            "Edit schedule",
            "予定 schedule",
        ] {
            assert!(!is_internal("", title), "{title}");
        }
        assert!(!is_internal("execute", "schedule"));
    }
}
