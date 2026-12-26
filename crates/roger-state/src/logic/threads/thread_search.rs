use super::assignments::{internal_ticket_id, TicketPrefixes};
use super::time::parse_ms;
use roger_protocol::OrchTask;
use std::cmp::Reverse;

pub const RECENT_THREAD_LIMIT: usize = 12;
pub const THREAD_RESULT_LIMIT: usize = 50;

fn match_rank(
    thread: &OrchTask,
    phrase: &str,
    terms: &[&str],
    prefixes: &TicketPrefixes,
) -> Option<u8> {
    let lower = |text: Option<&str>| text.unwrap_or_default().to_lowercase();
    let title = thread.title.to_lowercase();
    let key = lower(thread.work_key.as_deref());
    let ticket = lower(internal_ticket_id(thread, prefixes).as_deref());
    let branch = lower(thread.branch.as_deref());
    let goal = thread.goal.to_lowercase();
    if key == phrase || ticket == phrase {
        Some(0)
    } else if title.starts_with(phrase) {
        Some(1)
    } else if title.contains(phrase) {
        Some(2)
    } else if key.contains(phrase) || ticket.contains(phrase) {
        Some(3)
    } else if branch.contains(phrase) {
        Some(4)
    } else if goal.contains(phrase) {
        Some(5)
    } else {
        let fields = [title, key, ticket, branch, goal];
        terms
            .iter()
            .all(|term| fields.iter().any(|field| field.contains(term)))
            .then_some(6)
    }
}

fn updated_ms(thread: &OrchTask) -> i64 {
    let at = if thread.updated_at.is_empty() {
        &thread.created_at
    } else {
        &thread.updated_at
    };
    parse_ms(at).unwrap_or(0)
}

/// Newest threads for an empty query; otherwise best match first, newest first within a match level.
pub fn search_threads<'a>(
    threads: &'a [OrchTask],
    query: &str,
    limit: usize,
    prefixes: &TicketPrefixes,
) -> Vec<&'a OrchTask> {
    let phrase = query.trim().to_lowercase();
    let mut found: Vec<&OrchTask> = threads.iter().collect();
    found.sort_by_cached_key(|thread| Reverse(updated_ms(thread)));
    if !phrase.is_empty() {
        let terms: Vec<&str> = phrase.split_whitespace().collect();
        let mut ranked: Vec<_> = found
            .into_iter()
            .filter_map(|thread| Some((match_rank(thread, &phrase, &terms, prefixes)?, thread)))
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        found = ranked.into_iter().map(|(_, thread)| thread).collect();
    }
    found.truncate(limit);
    found
}

#[cfg(test)]
mod tests {
    use super::super::testing::{ids, merge, task};
    use super::*;
    use serde_json::{json, Value};

    fn thread(id: &str, patch: Value) -> OrchTask {
        let at = "2026-01-01T00:00:00Z";
        let mut value = json!({ "created_at": at, "updated_at": at });
        merge(&mut value, patch);
        task(id, "running", value)
    }

    fn search<'a>(list: &'a [OrchTask], query: &str) -> Vec<&'a str> {
        ids(&search_threads(
            list,
            query,
            THREAD_RESULT_LIMIT,
            &TicketPrefixes::new(),
        ))
        .into_iter()
        .map(|id| list.iter().find(|t| t.id == id).unwrap().id.as_str())
        .collect()
    }

    #[test]
    fn an_empty_query_lists_the_newest_threads_up_to_the_limit() {
        let list = [
            thread("old", json!({})),
            thread("new", json!({ "updated_at": "2026-03-01T00:00:00Z" })),
            thread("mid", json!({ "updated_at": "2026-02-01T00:00:00Z" })),
        ];
        let found = search_threads(&list, "  ", 2, &TicketPrefixes::new());
        assert_eq!(ids(&found), ["new", "mid"]);
    }

    #[test]
    fn matches_title_issue_key_branch_and_goal_best_match_first() {
        let list = [
            thread(
                "goal",
                json!({ "title": "A", "goal": "Speed up abc-12 import", "updated_at": "2026-05-01T00:00:00Z" }),
            ),
            thread(
                "branch",
                json!({ "title": "B", "branch": "feature/abc-12-import" }),
            ),
            thread("title", json!({ "title": "Fix ABC-12" })),
            thread("key", json!({ "title": "C", "work_key": "ABC-12" })),
            thread("none", json!({ "title": "Unrelated" })),
        ];
        assert_eq!(search(&list, "abc-12"), ["key", "title", "branch", "goal"]);
    }

    #[test]
    fn words_may_match_in_different_fields_and_newer_threads_win_a_tie() {
        let list = [
            thread(
                "older",
                json!({ "title": "Sidebar tidy", "goal": "remove icons" }),
            ),
            thread(
                "newer",
                json!({ "title": "Sidebar work", "goal": "icons", "updated_at": "2026-04-01T00:00:00Z" }),
            ),
            thread("half", json!({ "title": "Sidebar only" })),
        ];
        assert_eq!(search(&list, "sidebar icons"), ["newer", "older"]);
    }

    #[test]
    fn finds_a_thread_by_its_issue_key_or_its_r_number() {
        let list = [
            thread(
                "linear",
                json!({ "work_key": "CA-964", "ticket_number": 163 }),
            ),
            thread("internal", json!({ "ticket_number": 16 })),
            thread(
                "titled",
                json!({ "title": "Follow up r-16", "updated_at": "2025-01-01T00:00:00Z" }),
            ),
        ];
        assert_eq!(search(&list, "R-163"), ["linear"]);
        assert_eq!(search(&list, "ca-964"), ["linear"]);
        assert_eq!(search(&list, "r-16"), ["internal", "titled", "linear"]);
        assert_eq!(search(&list, "r-1"), ["titled", "linear", "internal"]);
    }

    #[test]
    fn finds_a_thread_by_its_project_prefixed_ticket_id_with_r_fallback() {
        let prefixes = TicketPrefixes::from([("p-aoe".to_owned(), "AOES".to_owned())]);
        let list = [
            thread("aoe", json!({ "ticket_number": 42, "project_id": "p-aoe" })),
            thread(
                "fallback",
                json!({ "ticket_number": 42, "project_id": "p-unknown" }),
            ),
            thread(
                "linear",
                json!({ "work_key": "CA-964", "ticket_number": 7, "project_id": "p-aoe" }),
            ),
        ];
        let search = |query| ids(&search_threads(&list, query, 50, &prefixes)).join(",");
        assert_eq!(search("AOES-42"), "aoe");
        assert_eq!(search("aoes-7"), "linear");
        assert_eq!(search("r-42"), "fallback");
    }
}
