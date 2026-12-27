use super::status_ref_text::is_thread_ref;
use roger_protocol::{StatusRefFound, StatusRefItem};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const STATUS_REFRESH_MS: i64 = 15_000;
pub const STATUS_RETRY_MS: i64 = 60_000;
pub const STATUS_RETURN_MS: i64 = 5_000;
pub const STATUS_EXPIRY_MS: i64 = 300_000;
const BATCH_SIZE: usize = 50;

/// why: only threads the app state lacks are looked up, once; Linear issues are polled.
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

    /// why: call only if the thread was still there; a chip may already be asking how it ended.
    pub fn forget_thread(&mut self, id: &str) {
        self.failed_threads.remove(id);
        if self.asked_threads.remove(id) {
            self.items.remove(id);
        }
    }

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
