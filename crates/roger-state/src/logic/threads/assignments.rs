use roger_protocol::{OrchSuggestedAction, OrchTask, OrchTaskStatus};
use std::collections::HashMap;

pub type TicketPrefixes = HashMap<String, String>;

fn is_set(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|text| !text.is_empty())
}

/// why: auto-fix threads are marked only by their work key.
pub fn is_auto_fix_task(task: &OrchTask) -> bool {
    task.work_key
        .as_deref()
        .is_some_and(|key| key.starts_with("autofix/"))
}

/// why: mirrors the backend: an item is held until its thread is merged, accepted or cancelled.
pub fn holds_assignment(task: &OrchTask) -> bool {
    is_set(&task.work_key)
        && task.status != OrchTaskStatus::Cancelled
        && !is_set(&task.merged_at)
        && !is_set(&task.acknowledged_at)
}

pub fn assignment_key(source_task_id: &str, action: &OrchSuggestedAction) -> String {
    match &action.work_key {
        Some(key) => key.clone(),
        None => format!("{source_task_id}/{}", action.id),
    }
}

pub fn find_assignment_holder<'a>(tasks: &'a [OrchTask], key: &str) -> Option<&'a OrchTask> {
    tasks
        .iter()
        .find(|task| task.work_key.as_deref() == Some(key) && holds_assignment(task))
}

pub fn assigned_issue_key(task: &OrchTask) -> Option<&str> {
    task.work_key
        .as_deref()
        .filter(|key| !key.is_empty() && !key.contains('/'))
}

pub fn lookup_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    if task.ticket_number == 0 {
        return None;
    }
    let prefix = task
        .project_id
        .as_ref()
        .and_then(|id| prefixes.get(id))
        .filter(|prefix| !prefix.is_empty())
        .map_or("R", String::as_str);
    Some(format!("{prefix}-{}", task.ticket_number))
}

pub fn internal_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    let repo = task.project_id.as_deref().filter(|id| !id.is_empty());
    // why: a removed repo takes its prefix with it, so "R-n" would read as a different ticket.
    if repo.is_some_and(|id| !prefixes.contains_key(id)) {
        return None;
    }
    lookup_ticket_id(task, prefixes)
}

pub fn thread_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    assigned_issue_key(task)
        .map(str::to_owned)
        .or_else(|| internal_ticket_id(task, prefixes))
}

pub fn secondary_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    assigned_issue_key(task).and_then(|_| internal_ticket_id(task, prefixes))
}

fn strip_leading_id<'a>(title: &'a str, id: &str) -> Option<&'a str> {
    let unplanned = title
        .strip_prefix("Plan")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start);
    let rest = unplanned
        .and_then(|rest| rest.strip_prefix(id))
        .or_else(|| title.strip_prefix(id))?;
    let words = rest.trim_start();
    words
        .strip_prefix([':', '-', '–', '—'])
        .or((words.len() < rest.len()).then_some(words))
        .map(str::trim)
        .filter(|words| !words.is_empty())
}

fn title_without_id<'a>(task: &'a OrchTask, id: Option<&str>) -> &'a str {
    id.and_then(|id| strip_leading_id(&task.title, id))
        .unwrap_or(&task.title)
}

pub fn thread_display_title<'a>(task: &'a OrchTask, prefixes: &TicketPrefixes) -> &'a str {
    title_without_id(task, thread_ticket_id(task, prefixes).as_deref())
}

pub fn thread_label(task: &OrchTask, prefixes: &TicketPrefixes) -> String {
    match thread_ticket_id(task, prefixes) {
        Some(id) => format!("{id}: {}", title_without_id(task, Some(&id))),
        None => task.title.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{merge, task};
    use super::*;
    use serde_json::{json, Value};

    fn thread(patch: Value) -> OrchTask {
        let mut value = json!({ "work_key": "ABC-983" });
        merge(&mut value, patch);
        task("t", "running", value)
    }

    fn titled(title: &str, patch: Value) -> OrchTask {
        let mut value = json!({ "title": title, "work_key": "CA-964", "ticket_number": 158 });
        merge(&mut value, patch);
        task("t", "running", value)
    }

    fn none() -> TicketPrefixes {
        TicketPrefixes::new()
    }

    fn prefixes(pairs: &[(&str, &str)]) -> TicketPrefixes {
        pairs
            .iter()
            .map(|(id, prefix)| (id.to_string(), prefix.to_string()))
            .collect()
    }

    #[test]
    fn auto_fix_threads_are_marked_by_their_key_and_hold_no_issue() {
        let fix = thread(json!({ "work_key": "autofix/3f9a" }));
        assert!(is_auto_fix_task(&fix));
        assert_eq!(assigned_issue_key(&fix), None);
        assert!(!is_auto_fix_task(&thread(json!({}))));
        assert!(!is_auto_fix_task(&thread(
            json!({ "work_key": "otask_1/autofix" })
        )));
        assert!(!is_auto_fix_task(&thread(json!({ "work_key": null }))));
    }

    #[test]
    fn an_item_is_held_until_its_thread_closes() {
        for (patch, held) in [
            (json!({}), true),
            (json!({ "status": "completed" }), true),
            (json!({ "status": "failed" }), true),
            (json!({ "status": "cancelled" }), false),
            (json!({ "merged_at": "2026-01-01" }), false),
            (json!({ "acknowledged_at": "2026-01-01" }), false),
            (json!({ "work_key": null }), false),
        ] {
            assert_eq!(holds_assignment(&thread(patch.clone())), held, "{patch}");
        }
    }

    #[test]
    fn finds_the_open_thread_holding_an_issue_skipping_closed_ones() {
        let tasks = [
            thread(json!({ "id": "closed", "status": "cancelled" })),
            thread(json!({ "id": "open" })),
        ];
        let holder = |tasks, key| find_assignment_holder(tasks, key).map(|task| task.id.as_str());
        assert_eq!(holder(&tasks, "ABC-983"), Some("open"));
        assert_eq!(holder(&tasks[..1], "ABC-983"), None);
        assert_eq!(holder(&tasks[1..], "ABC-1"), None);
    }

    #[test]
    fn items_without_an_issue_are_keyed_to_their_source_thread_and_never_shown_as_an_issue() {
        let mut action = OrchSuggestedAction {
            id: "a".into(),
            ..Default::default()
        };
        assert_eq!(assignment_key("otask_1", &action), "otask_1/a");
        action.work_key = Some("ABC-983".into());
        assert_eq!(assignment_key("otask_1", &action), "ABC-983");
        assert_eq!(
            assigned_issue_key(&thread(json!({ "work_key": "otask_1/a" }))),
            None
        );
        assert_eq!(assigned_issue_key(&thread(json!({}))), Some("ABC-983"));
    }

    #[test]
    fn the_issue_key_wins_over_the_internal_number_which_covers_everything_else() {
        let ticket = |patch: Value| thread_ticket_id(&titled("A", patch), &none());
        assert_eq!(ticket(json!({})).as_deref(), Some("CA-964"));
        for key in [json!(null), json!("otask_1/a"), json!("autofix/3f9a")] {
            assert_eq!(ticket(json!({ "work_key": key })).as_deref(), Some("R-158"));
        }
        assert_eq!(
            ticket(json!({ "work_key": null, "ticket_number": 0 })),
            None
        );
        let linear = titled("A", json!({}));
        assert_eq!(
            internal_ticket_id(&linear, &none()).as_deref(),
            Some("R-158")
        );
        assert_eq!(
            secondary_ticket_id(&linear, &none()).as_deref(),
            Some("R-158")
        );
        assert_eq!(
            secondary_ticket_id(&titled("A", json!({ "work_key": null })), &none()),
            None
        );
    }

    #[test]
    fn a_thread_whose_repo_was_removed_has_no_internal_ticket() {
        let orphan = titled("A", json!({ "work_key": null, "project_id": "gone" }));
        let kept = prefixes(&[("kept", "KEPT")]);
        assert_eq!(thread_ticket_id(&orphan, &kept), None);
        assert_eq!(lookup_ticket_id(&orphan, &kept).as_deref(), Some("R-158"));
        assert_eq!(
            thread_ticket_id(&orphan, &prefixes(&[("gone", "")])).as_deref(),
            Some("R-158")
        );
    }

    #[test]
    fn a_leading_copy_of_the_shown_id_is_dropped_from_the_title() {
        for title in [
            "Plan CA-964: Tighten TLS",
            "CA-964: Tighten TLS",
            "CA-964 - Tighten TLS",
            "CA-964 – Tighten TLS",
            "CA-964—Tighten TLS",
            "CA-964 Tighten TLS",
        ] {
            assert_eq!(
                thread_display_title(&titled(title, json!({})), &none()),
                "Tighten TLS"
            );
        }
        let internal = titled("R-158: Tidy", json!({ "work_key": null }));
        assert_eq!(thread_display_title(&internal, &none()), "Tidy");
    }

    #[test]
    fn other_keys_and_words_stay_and_the_title_is_never_emptied() {
        for title in [
            "CA-9641: Tighten TLS",
            "CA-12: Tighten TLS",
            "Plan UAT rename",
            "Fix CA-964: again",
            "CA-964",
            "CA-964:",
            "Plan CA-964",
            "R-158: Tidy",
        ] {
            assert_eq!(
                thread_display_title(&titled(title, json!({})), &none()),
                title
            );
        }
    }

    #[test]
    fn the_combined_label_is_the_id_and_title_or_the_title_alone() {
        let planned = titled("Plan CA-964: Tighten TLS", json!({}));
        assert_eq!(thread_label(&planned, &none()), "CA-964: Tighten TLS");
        let bare = titled("Tidy", json!({ "work_key": null, "ticket_number": 0 }));
        assert_eq!(thread_label(&bare, &none()), "Tidy");
    }

    #[test]
    fn uses_project_ticket_prefixes_with_r_fallback() {
        let known = prefixes(&[("proj-aoe", "AOES"), ("proj-roger", "ROGER")]);
        let internal = titled(
            "AOES-42: Fix leaderboard",
            json!({ "work_key": null, "ticket_number": 42, "project_id": "proj-aoe" }),
        );
        assert_eq!(
            internal_ticket_id(&internal, &known).as_deref(),
            Some("AOES-42")
        );
        assert_eq!(
            thread_ticket_id(&internal, &known).as_deref(),
            Some("AOES-42")
        );
        assert_eq!(secondary_ticket_id(&internal, &known), None);
        assert_eq!(thread_display_title(&internal, &known), "Fix leaderboard");
        assert_eq!(thread_label(&internal, &known), "AOES-42: Fix leaderboard");

        let linear = titled(
            "Plan CA-964: Tighten TLS",
            json!({ "ticket_number": 7, "project_id": "proj-roger" }),
        );
        assert_eq!(thread_ticket_id(&linear, &known).as_deref(), Some("CA-964"));
        assert_eq!(
            secondary_ticket_id(&linear, &known).as_deref(),
            Some("ROGER-7")
        );

        let renamed = prefixes(&[("proj-aoe", "STATS")]);
        assert_eq!(
            internal_ticket_id(&internal, &renamed).as_deref(),
            Some("STATS-42")
        );

        let loose = titled("A", json!({ "ticket_number": 9, "project_id": null }));
        assert_eq!(internal_ticket_id(&loose, &known).as_deref(), Some("R-9"));
    }
}
