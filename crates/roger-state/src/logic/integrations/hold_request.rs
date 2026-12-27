use crate::logic::threads::thread_blocking::{block_candidates, is_thread_blocked, suggest_block};
use roger_protocol::OrchTask;
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HoldRequest {
    added: Vec<String>,
    removed: Vec<String>,
    is_dismissed: bool,
    pub is_busy: bool,
    pub is_picker_open: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HoldOffer<'a> {
    pub candidates: Vec<&'a OrchTask>,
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

    /// why: clearing the note forgets every choice made for it, so call this on each change.
    pub fn note_changed(&mut self, note: &str) {
        if note.trim().is_empty() {
            *self = Self {
                is_busy: self.is_busy,
                ..Self::default()
            };
        }
    }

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
