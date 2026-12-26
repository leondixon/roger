use crate::logic::threads::thread_blocking::{block_candidates, is_thread_blocked, suggest_block};
use roger_protocol::OrchTask;
use serde::{Deserialize, Serialize};

/// Turns a card note such as "wait for the orbit mocks" into an offer to hold that card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldRequest {
    added: Vec<String>,
    removed: Vec<String>,
    is_dismissed: bool,
    pub is_busy: bool,
    pub is_picker_open: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HoldOffer<'a> {
    /// Threads the card could wait for.
    pub candidates: Vec<&'a OrchTask>,
    /// Threads it will wait for.
    pub picks: Vec<&'a OrchTask>,
    pub is_active: bool,
}

impl HoldRequest {
    pub fn offer<'a>(
        &self,
        task: Option<&OrchTask>,
        note: &str,
        tasks: &'a [OrchTask],
        acknowledged_ids: &[&str],
        now_ms: i64,
    ) -> HoldOffer<'a> {
        let Some(task) = task.filter(|task| !note.trim().is_empty() && !is_thread_blocked(task))
        else {
            return HoldOffer::default();
        };
        let candidates = block_candidates(tasks, &task.id, acknowledged_ids, now_ms);
        let suggestion = suggest_block(note, &candidates);
        let is_match = |id: &str| {
            suggestion
                .as_ref()
                .is_some_and(|s| s.matches.iter().any(|matched| matched.id == id))
        };
        let picks = candidates
            .iter()
            .copied()
            .filter(|c| {
                self.added.contains(&c.id) || (is_match(&c.id) && !self.removed.contains(&c.id))
            })
            .collect();
        HoldOffer {
            picks,
            is_active: !self.is_dismissed && !candidates.is_empty() && suggestion.is_some(),
            candidates,
        }
    }

    pub fn toggle(&mut self, id: &str, offer: &HoldOffer) {
        let (from, to) = if offer.picks.iter().any(|task| task.id == id) {
            (&mut self.added, &mut self.removed)
        } else {
            (&mut self.removed, &mut self.added)
        };
        from.retain(|other| other != id);
        to.push(id.to_string());
    }

    pub fn dismiss(&mut self) {
        self.is_dismissed = true;
        self.is_picker_open = false;
    }

    /// Call when the note changes: clearing it forgets every choice made for it.
    pub fn note_changed(&mut self, note: &str) {
        if note.trim().is_empty() {
            *self = Self {
                is_busy: self.is_busy,
                ..Self::default()
            };
        }
    }

    /// The threads to wait for. With none picked, opens the picker instead.
    pub fn begin_hold(&mut self, offer: &HoldOffer) -> Option<Vec<String>> {
        if self.is_busy {
            return None;
        }
        if offer.picks.is_empty() {
            self.is_picker_open = true;
            return None;
        }
        self.is_busy = true;
        Some(offer.picks.iter().map(|task| task.id.clone()).collect())
    }

    pub fn finish_hold(&mut self) {
        self.is_busy = false;
    }
}

pub fn hold_toast(picks: &[&OrchTask]) -> String {
    match picks {
        [only] => format!("On hold until “{}” is done", only.title),
        _ => format!("On hold until {} threads are done", picks.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::dates::parse_iso_ms;
    use super::*;
    use roger_protocol::OrchTaskStatus;

    fn thread(id: &str, title: &str) -> OrchTask {
        OrchTask {
            id: id.to_string(),
            title: title.to_string(),
            status: OrchTaskStatus::Running,
            created_at: "2026-12-23T10:00:00Z".to_string(),
            updated_at: "2026-12-23T11:00:00Z".to_string(),
            ..OrchTask::default()
        }
    }

    fn tasks() -> [OrchTask; 3] {
        [
            thread("self", "Build the page"),
            thread("orbit", "Orbit mocks"),
            thread("billing", "Billing export"),
        ]
    }

    fn offer<'a>(request: &HoldRequest, tasks: &'a [OrchTask], note: &str) -> HoldOffer<'a> {
        let now = parse_iso_ms("2026-12-23T11:05:00Z").unwrap();
        request.offer(Some(&tasks[0]), note, tasks, &[], now)
    }

    fn picked(offer: &HoldOffer) -> Vec<String> {
        offer.picks.iter().map(|task| task.id.clone()).collect()
    }

    const NOTE: &str = "wait for the orbit mocks";

    #[test]
    fn a_note_that_asks_to_wait_offers_the_thread_it_names() {
        let tasks = tasks();
        let request = HoldRequest::default();
        let found = offer(&request, &tasks, NOTE);
        assert!(found.is_active);
        assert_eq!(found.candidates.len(), 2);
        assert_eq!(picked(&found), ["orbit"]);
        assert!(!offer(&request, &tasks, "make it blue").is_active);
        assert_eq!(offer(&request, &tasks, " "), HoldOffer::default());
    }

    #[test]
    fn picks_can_be_changed_and_are_forgotten_with_the_note() {
        let tasks = tasks();
        let mut request = HoldRequest::default();
        request.toggle("orbit", &offer(&request, &tasks, NOTE));
        request.toggle("billing", &offer(&request, &tasks, NOTE));
        assert_eq!(picked(&offer(&request, &tasks, NOTE)), ["billing"]);
        request.toggle("orbit", &offer(&request, &tasks, NOTE));
        assert_eq!(picked(&offer(&request, &tasks, NOTE)).len(), 2);
        request.note_changed("wait");
        assert_ne!(request, HoldRequest::default());
        request.note_changed("");
        assert_eq!(request, HoldRequest::default());
    }

    #[test]
    fn dismissing_hides_the_offer() {
        let tasks = tasks();
        let mut request = HoldRequest::default();
        request.dismiss();
        assert!(!offer(&request, &tasks, NOTE).is_active);
    }

    #[test]
    fn holding_needs_a_pick_and_happens_once() {
        let tasks = tasks();
        let mut request = HoldRequest::default();
        let found = offer(&request, &tasks, NOTE);
        assert_eq!(request.begin_hold(&found), Some(vec!["orbit".to_string()]));
        assert_eq!(request.begin_hold(&found), None);
        request.finish_hold();
        request.toggle("orbit", &found);
        assert_eq!(request.begin_hold(&offer(&request, &tasks, NOTE)), None);
        assert!(request.is_picker_open);
    }

    #[test]
    fn the_toast_names_a_single_thread() {
        let tasks = tasks();
        assert_eq!(
            hold_toast(&[&tasks[1]]),
            "On hold until “Orbit mocks” is done"
        );
        assert_eq!(
            hold_toast(&[&tasks[1], &tasks[2]]),
            "On hold until 2 threads are done"
        );
    }
}
