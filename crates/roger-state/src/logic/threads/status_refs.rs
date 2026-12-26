use super::status_ref_text::is_thread_ref;
use roger_protocol::{StatusRefFound, StatusRefItem};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const STATUS_REFRESH_MS: i64 = 15_000;
pub const STATUS_RETRY_MS: i64 = 60_000;
pub const STATUS_RETURN_MS: i64 = 5_000;
pub const STATUS_EXPIRY_MS: i64 = 300_000;
const BATCH_SIZE: usize = 50;

/// Status answers from the backend. Linear issues are polled while something shows them; threads
/// are live in the app state, so only ones it lacks are looked up here, once.
///
/// The owner calls `poll` from its timer, sends what `take_batches` returns once per frame, and
/// passes each result to `apply_answer` or `apply_failure`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusRefCache {
    items: BTreeMap<String, StatusRefItem>,
    watchers: BTreeMap<String, usize>,
    fetched_at: BTreeMap<String, i64>,
    answered_at: BTreeMap<String, i64>,
    linear_paused_until: i64,
    asked_threads: BTreeSet<String>,
    failed_threads: BTreeMap<String, i64>,
    in_flight: BTreeSet<String>,
    queue: Vec<String>,
    refresh_due_at: Option<i64>,
    hidden: bool,
}

impl StatusRefCache {
    pub fn item(&self, reference: &str) -> Option<&StatusRefItem> {
        self.items.get(reference)
    }

    /// When `poll` next has work, or None while nothing visible needs a refresh.
    pub fn refresh_due_at(&self) -> Option<i64> {
        self.refresh_due_at
    }

    pub fn lookup_thread(&mut self, id: &str, now_ms: i64) {
        let failed_recently = self
            .failed_threads
            .get(id)
            .is_some_and(|failed_at| now_ms - failed_at < STATUS_RETRY_MS);
        if !failed_recently && self.asked_threads.insert(id.to_owned()) {
            self.enqueue(id.to_owned());
        }
    }

    /// Call when a thread leaves the app state, and only if it was still there: by a second
    /// removal, a chip may already be asking how the thread ended.
    pub fn forget_thread(&mut self, id: &str) {
        self.failed_threads.remove(id);
        if self.asked_threads.remove(id) {
            self.items.remove(id);
        }
    }

    /// Keeps a Linear issue fresh until a matching `unwatch`.
    pub fn watch(&mut self, key: &str, now_ms: i64) {
        *self.watchers.entry(key.to_owned()).or_default() += 1;
        if self.refresh_due_at.is_none() && !self.hidden {
            self.refresh_due_at = Some(now_ms + STATUS_REFRESH_MS);
        }
        if self.is_stale(key, STATUS_REFRESH_MS, now_ms) {
            self.enqueue(key.to_owned());
        }
    }

    pub fn unwatch(&mut self, key: &str) {
        if let Some(count) = self.watchers.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.watchers.remove(key);
            }
        }
        if self.watchers.is_empty() {
            self.refresh_due_at = None;
        }
    }

    pub fn poll(&mut self, now_ms: i64) {
        if self.refresh_due_at.is_some_and(|due| now_ms >= due) {
            self.refresh_due_at = Some(now_ms + STATUS_REFRESH_MS);
            self.enqueue_watched(|_, _| true);
        }
    }

    pub fn set_hidden(&mut self, hidden: bool, now_ms: i64) {
        self.hidden = hidden;
        if hidden {
            self.refresh_due_at = None;
            return;
        }
        self.refresh_on_return(now_ms);
        if self.refresh_due_at.is_none() && !self.watchers.is_empty() {
            self.refresh_due_at = Some(now_ms + STATUS_REFRESH_MS);
        }
    }

    /// Call when the window gets focus.
    pub fn refresh_on_return(&mut self, now_ms: i64) {
        self.enqueue_watched(|cache, key| cache.is_stale(key, STATUS_RETURN_MS, now_ms));
    }

    fn enqueue_watched(&mut self, wanted: impl Fn(&Self, &str) -> bool) {
        let keys: Vec<String> = self
            .watchers
            .keys()
            .filter(|key| wanted(self, key))
            .cloned()
            .collect();
        for key in keys {
            self.enqueue(key);
        }
    }

    fn enqueue(&mut self, reference: String) {
        if !self.queue.contains(&reference) {
            self.queue.push(reference);
        }
    }

    fn is_stale(&self, key: &str, max_age: i64, now_ms: i64) -> bool {
        self.fetched_at
            .get(key)
            .is_none_or(|fetched_at| now_ms - fetched_at >= max_age)
    }

    fn may_request(&self, reference: &str, now_ms: i64) -> bool {
        is_thread_ref(reference)
            || (self.watchers.contains_key(reference)
                && !self.in_flight.contains(reference)
                && !self.hidden
                && now_ms >= self.linear_paused_until)
    }

    /// Everything asked for since the last call, as the requests to send now.
    pub fn take_batches(&mut self, now_ms: i64) -> Vec<Vec<String>> {
        let mut refs = std::mem::take(&mut self.queue);
        refs.retain(|reference| self.may_request(reference, now_ms));
        for reference in &refs {
            self.in_flight.insert(reference.clone());
            if !is_thread_ref(reference) {
                self.fetched_at.insert(reference.clone(), now_ms);
            }
        }
        refs.chunks(BATCH_SIZE).map(<[String]>::to_vec).collect()
    }

    pub fn apply_answer(&mut self, refs: &[String], items: Vec<StatusRefItem>, now_ms: i64) {
        for item in items {
            let reference = item.reference.clone();
            if is_thread_ref(&reference) {
                // why: a thread forgotten while we waited is live again or deleted, so this is old.
                if !self.asked_threads.contains(&reference) {
                    continue;
                }
            } else if item.found == StatusRefFound::Unavailable {
                self.pause_linear(now_ms);
                if self.has_recent_answer(&reference, now_ms) {
                    continue;
                }
            } else {
                self.answered_at.insert(reference.clone(), now_ms);
            }
            self.items.insert(reference, item);
        }
        self.finish(refs);
    }

    /// why: a status is decoration, so failures stay quiet.
    pub fn apply_failure(&mut self, refs: &[String], now_ms: i64) {
        for reference in refs {
            if is_thread_ref(reference) {
                self.asked_threads.remove(reference);
                self.failed_threads.insert(reference.clone(), now_ms);
            } else {
                self.pause_linear(now_ms);
                if !self.has_recent_answer(reference, now_ms) {
                    self.items.remove(reference);
                }
            }
        }
        self.finish(refs);
    }

    fn finish(&mut self, refs: &[String]) {
        for reference in refs {
            self.in_flight.remove(reference);
        }
    }

    fn pause_linear(&mut self, now_ms: i64) {
        self.linear_paused_until = now_ms + STATUS_RETRY_MS;
    }

    fn has_recent_answer(&self, reference: &str, now_ms: i64) -> bool {
        self.answered_at
            .get(reference)
            .is_some_and(|answered_at| now_ms - answered_at < STATUS_EXPIRY_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::super::ticket_status::{
        linear_ticket_status, original_status_name, ticket_status_label,
    };
    use super::*;

    const START: i64 = 1_798_027_200_000;

    #[derive(Clone, Copy, PartialEq)]
    enum Backend {
        Live(&'static str),
        Discarded,
        Unavailable,
        Offline,
    }

    fn answer(reference: &str, backend: Backend) -> StatusRefItem {
        let (found, label) = match backend {
            Backend::Live(label) => (StatusRefFound::Live, label),
            Backend::Discarded => (StatusRefFound::Discarded, "Deleted"),
            _ => (StatusRefFound::Unavailable, "Status unavailable"),
        };
        StatusRefItem {
            reference: reference.into(),
            found,
            label: label.into(),
            ..Default::default()
        }
    }

    /// Sends what the cache asks for and answers it at once.
    fn send(cache: &mut StatusRefCache, now: i64, backend: Backend) -> Vec<Vec<String>> {
        let batches = cache.take_batches(now);
        for refs in &batches {
            if backend == Backend::Offline {
                cache.apply_failure(refs, now);
            } else {
                let items = refs
                    .iter()
                    .map(|reference| answer(reference, backend))
                    .collect();
                cache.apply_answer(refs, items, now);
            }
        }
        batches
    }

    const IN_PROGRESS: Backend = Backend::Live("In Progress");

    fn shown(cache: &StatusRefCache, reference: &str) -> Option<String> {
        cache
            .item(reference)
            .filter(|item| item.found != StatusRefFound::Unavailable)
            .map(|item| item.label.clone())
    }

    #[test]
    fn a_deleted_thread_is_looked_up_once_and_reads_as_deleted() {
        let mut cache = StatusRefCache::default();
        cache.forget_thread("otask_a");
        cache.lookup_thread("otask_a", START);
        cache.lookup_thread("otask_a", START);
        assert_eq!(send(&mut cache, START, Backend::Discarded), [["otask_a"]]);
        assert_eq!(shown(&cache, "otask_a").as_deref(), Some("Deleted"));
        cache.lookup_thread("otask_a", START + STATUS_EXPIRY_MS);
        assert!(cache.take_batches(START + STATUS_EXPIRY_MS).is_empty());
        assert_eq!(cache.refresh_due_at(), None);
    }

    #[test]
    fn an_answer_for_a_thread_forgotten_meanwhile_is_ignored() {
        let mut cache = StatusRefCache::default();
        cache.lookup_thread("otask_a", START);
        let batches = cache.take_batches(START);
        cache.forget_thread("otask_a");
        cache.apply_answer(
            &batches[0],
            vec![answer("otask_a", Backend::Discarded)],
            START,
        );
        assert_eq!(cache.item("otask_a"), None);
    }

    #[test]
    fn a_lookup_started_after_the_removal_keeps_its_answer() {
        let mut cache = StatusRefCache::default();
        cache.forget_thread("otask_twice");
        cache.lookup_thread("otask_twice", START);
        send(&mut cache, START, Backend::Discarded);
        assert_eq!(shown(&cache, "otask_twice").as_deref(), Some("Deleted"));
    }

    #[test]
    fn one_request_covers_everything_shown_and_refreshes_only_while_it_is() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-1", START);
        cache.watch("ENG-2", START);
        cache.watch("ENG-2", START);
        assert_eq!(send(&mut cache, START, IN_PROGRESS), [["ENG-1", "ENG-2"]]);

        cache.poll(START + STATUS_REFRESH_MS - 1);
        assert!(cache.take_batches(START + STATUS_REFRESH_MS - 1).is_empty());
        let later = START + STATUS_REFRESH_MS;
        cache.poll(later);
        assert_eq!(send(&mut cache, later, IN_PROGRESS), [["ENG-1", "ENG-2"]]);

        cache.unwatch("ENG-1");
        cache.unwatch("ENG-2");
        assert!(cache.refresh_due_at().is_some());
        cache.unwatch("ENG-2");
        assert_eq!(cache.refresh_due_at(), None);
    }

    #[test]
    fn a_request_in_flight_is_not_sent_twice() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-1", START);
        assert_eq!(cache.take_batches(START), [["ENG-1"]]);
        cache.poll(START + STATUS_REFRESH_MS);
        assert!(cache.take_batches(START + STATUS_REFRESH_MS).is_empty());
    }

    #[test]
    fn requests_are_split_into_batches_of_fifty() {
        let mut cache = StatusRefCache::default();
        for index in 0..120 {
            cache.watch(&format!("ENG-{index}"), START);
        }
        let sizes: Vec<_> = cache.take_batches(START).iter().map(Vec::len).collect();
        assert_eq!(sizes, [50, 50, 20]);
    }

    #[test]
    fn pauses_while_hidden_and_refreshes_a_stale_answer_on_return() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-3", START);
        send(&mut cache, START, IN_PROGRESS);

        cache.set_hidden(true, START);
        assert_eq!(cache.refresh_due_at(), None);
        cache.set_hidden(false, START);
        assert!(send(&mut cache, START, IN_PROGRESS).is_empty());
        assert!(cache.refresh_due_at().is_some());

        cache.set_hidden(true, START);
        let later = START + STATUS_REFRESH_MS;
        cache.set_hidden(false, later);
        assert_eq!(send(&mut cache, later, IN_PROGRESS), [["ENG-3"]]);
    }

    #[test]
    fn returning_to_the_window_refreshes_once_after_a_short_gap() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-15", START);
        send(&mut cache, START, IN_PROGRESS);

        let mut back_at = |elapsed: i64| {
            cache.set_hidden(false, START + elapsed);
            cache.refresh_on_return(START + elapsed);
            send(&mut cache, START + elapsed, IN_PROGRESS)
        };
        assert!(back_at(STATUS_RETURN_MS - 1).is_empty());
        assert_eq!(back_at(STATUS_RETURN_MS), [["ENG-15"]]);

        let later = START + 3 * STATUS_RETURN_MS;
        cache.set_hidden(true, later);
        cache.refresh_on_return(later);
        assert!(cache.take_batches(later).is_empty());
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_status() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-4", START);
        send(&mut cache, START, IN_PROGRESS);
        let later = START + STATUS_REFRESH_MS;
        cache.poll(later);
        assert_eq!(send(&mut cache, later, Backend::Offline), [["ENG-4"]]);
        assert_eq!(shown(&cache, "ENG-4").as_deref(), Some("In Progress"));
    }

    #[test]
    fn an_issue_without_a_status_shows_none() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-5", START);
        assert_eq!(shown(&cache, "ENG-5"), None);
        send(&mut cache, START, Backend::Unavailable);
        assert_eq!(
            cache.item("ENG-5").unwrap().found,
            StatusRefFound::Unavailable
        );
        assert_eq!(shown(&cache, "ENG-5"), None);
    }

    #[test]
    fn a_failure_pauses_every_linear_request_but_not_threads() {
        for failure in [Backend::Offline, Backend::Unavailable] {
            let mut cache = StatusRefCache::default();
            cache.watch("ENG-16", START);
            send(&mut cache, START, failure);

            let later = START + 2 * STATUS_REFRESH_MS;
            cache.poll(START + STATUS_REFRESH_MS);
            cache.refresh_on_return(later);
            cache.watch("ENG-160", later);
            assert!(send(&mut cache, later, IN_PROGRESS).is_empty());

            cache.lookup_thread("otask_x", later);
            assert_eq!(send(&mut cache, later, IN_PROGRESS), [["otask_x"]]);

            cache.poll(START + STATUS_RETRY_MS);
            assert_eq!(
                send(&mut cache, START + STATUS_RETRY_MS, IN_PROGRESS),
                [["ENG-16", "ENG-160"]]
            );
        }
    }

    #[test]
    fn a_failed_thread_lookup_leaves_linear_running_and_is_retried_after_a_minute() {
        let mut cache = StatusRefCache::default();
        cache.lookup_thread("otask_offline", START);
        send(&mut cache, START, Backend::Offline);
        cache.watch("ENG-18", START);
        cache.lookup_thread("otask_offline", START + STATUS_RETRY_MS - 1);
        assert_eq!(send(&mut cache, START, IN_PROGRESS), [["ENG-18"]]);
        cache.lookup_thread("otask_offline", START + STATUS_RETRY_MS);
        assert_eq!(
            cache.take_batches(START + STATUS_RETRY_MS),
            [["otask_offline"]]
        );
    }

    #[test]
    fn through_failures_the_last_status_holds_for_five_minutes() {
        for failure in [Backend::Offline, Backend::Unavailable] {
            let mut cache = StatusRefCache::default();
            cache.watch("ENG-19", START);
            send(&mut cache, START, IN_PROGRESS);

            let mut status_after = |elapsed: i64, backend: Backend| {
                cache.poll(START + elapsed);
                send(&mut cache, START + elapsed, backend);
                shown(&cache, "ENG-19")
            };
            let held = status_after(STATUS_EXPIRY_MS - 1, failure);
            assert_eq!(held.as_deref(), Some("In Progress"));
            assert_eq!(
                status_after(STATUS_EXPIRY_MS + STATUS_RETRY_MS, failure),
                None
            );
            let back = status_after(
                STATUS_EXPIRY_MS + 2 * STATUS_RETRY_MS,
                Backend::Live("Done"),
            );
            assert_eq!(back.as_deref(), Some("Done"));
        }
    }

    #[test]
    fn an_issue_shows_rogers_status_whatever_linear_calls_it() {
        for (name, kind, label, original) in [
            ("In Progress", Some("started"), "In progress", None),
            (
                "Ready for QA",
                Some("started"),
                "In review",
                Some("Ready for QA"),
            ),
            (
                "Duplicate",
                Some("duplicate"),
                "Cancelled",
                Some("Duplicate"),
            ),
            ("Canceled", None, "Cancelled", None),
            ("Parked", Some("constructor"), "Parked", None),
        ] {
            let status = linear_ticket_status(kind, name);
            assert_eq!(ticket_status_label(status, name), label);
            assert_eq!(original_status_name(status, name), original);
        }
    }

    #[test]
    fn survives_a_round_trip_through_json() {
        let mut cache = StatusRefCache::default();
        cache.watch("ENG-1", START);
        cache.lookup_thread("otask_a", START);
        send(&mut cache, START, IN_PROGRESS);
        let json = serde_json::to_string(&cache).unwrap();
        assert_eq!(
            serde_json::from_str::<StatusRefCache>(&json).unwrap(),
            cache
        );
    }
}
