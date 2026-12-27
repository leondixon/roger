use super::assignments::{lookup_ticket_id, TicketPrefixes};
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
    let ticket = lower(lookup_ticket_id(thread, prefixes).as_deref());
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
