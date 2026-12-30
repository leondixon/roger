
pub const MAX_HISTORY_ENTRIES: usize = 100;
pub const NAV_DEDUP_MS: i64 = 120;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavDirection {
    Back,
    Forward,
}

pub fn mouse_nav_direction(button: u16) -> Option<NavDirection> {
    match button {
        3 => Some(NavDirection::Back),
        4 => Some(NavDirection::Forward),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTarget {
    pub task_id: Option<String>,
    #[serde(default)]
    pub chat_id: Option<String>,
    pub path: String,
    #[serde(default)]
    pub line_start: Option<u32>,
    #[serde(default)]
    pub line_end: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ModalTarget {
    Artifact { artifact_id: String },
    Diff { task_id: String },
    Guide { task_id: String },
    Impact { task_id: String },
    #[serde(rename = "activity")]
    Thread { task_id: String },
    Run { task_id: String },
    File(FileTarget),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "overlay",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum NavEntry {
    #[serde(rename = "none")]
    Deck {
        card_key: Option<String>,
    },
    Drawer {
        card_key: Option<String>,
    },
    Modal {
        card_key: Option<String>,
        modal_target: ModalTarget,
        artifacts_list_open: bool,
    },
}

impl NavEntry {
    pub fn card_key(&self) -> Option<&str> {
        let (Self::Deck { card_key } | Self::Drawer { card_key } | Self::Modal { card_key, .. }) =
            self;
        card_key.as_deref()
    }

    fn is_overlay(&self) -> bool {
        !matches!(self, Self::Deck { .. })
    }

    /// why: the card behind an overlay must not tell two entries apart.
    fn is_same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Deck { card_key: a }, Self::Deck { card_key: b }) => a == b,
            (Self::Drawer { .. }, Self::Drawer { .. }) => true,
            (
                Self::Modal {
                    modal_target: target_a,
                    artifacts_list_open: list_a,
                    ..
                },
                Self::Modal {
                    modal_target: target_b,
                    artifacts_list_open: list_b,
                    ..
                },
            ) => target_a == target_b && list_a == list_b,
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct NavContext<'a> {
    pub current: &'a NavEntry,
    pub deck_card_keys: &'a [String],
    pub is_entry_valid: &'a dyn Fn(&NavEntry) -> bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavHistory {
    entries: Vec<NavEntry>,
    index: usize,
}

impl NavHistory {
    pub fn entries(&self) -> &[NavEntry] {
        &self.entries
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// why: closing an overlay never leaves it behind Back, but keeps it ahead for Forward.
    pub fn record(&mut self, entry: NavEntry, deck_card_keys: &[String]) {
        let index = self.index;
        let Some(current) = self.entries.get(index) else {
            self.push_at(index, entry);
            return;
        };
        if current.is_same_place(&entry) {
            return;
        }
        match (current, &entry) {
            (NavEntry::Drawer { .. } | NavEntry::Modal { .. }, NavEntry::Deck { .. }) => {
                self.close_overlay(entry);
            }
            // why: a thread opened from the drawer goes Back to the deck, not to the drawer.
            (NavEntry::Drawer { .. }, NavEntry::Modal { .. }) => self.push_at(index, entry),
            // why: the deck was still loading, or its card is gone, so there is nothing to go back to.
            (NavEntry::Deck { card_key }, NavEntry::Deck { .. })
                if card_key
                    .as_ref()
                    .is_none_or(|key| !deck_card_keys.contains(key)) =>
            {
                self.push_at(index, entry);
            }
            _ => self.push_at(index + 1, entry),
        }
    }

    fn close_overlay(&mut self, entry: NavEntry) {
        let closed = self.entries[self.index].clone();
        let base = self.entries[..self.index]
            .iter()
            .rposition(|entry| !entry.is_overlay());
        if let Some(base) = base.filter(|base| self.entries[*base].is_same_place(&entry)) {
            self.push_at(base + 1, closed);
            self.index = self.index.saturating_sub(1);
        } else if matches!(closed, NavEntry::Drawer { .. }) {
            self.push_at(self.index, entry);
        } else {
            // why: the card changed under the modal, so the new one goes where the old one was seen.
            self.push_at(base.map_or(0, |base| base + 1), entry);
            self.push_at(self.index + 1, closed);
            self.index = self.index.saturating_sub(1);
        }
    }

    fn push_at(&mut self, index: usize, entry: NavEntry) {
        self.entries.truncate(index);
        self.entries.push(entry);
        self.index = self.entries.len() - 1;
        self.trim();
    }

    fn insert_before_current(&mut self, entry: NavEntry) {
        self.entries.insert(self.index, entry);
        self.trim();
    }

    fn trim(&mut self) {
        let extra = self.entries.len().saturating_sub(MAX_HISTORY_ENTRIES);
        self.entries.drain(..extra);
        self.index = self.index.saturating_sub(extra);
    }

    pub fn step(&mut self, direction: NavDirection, context: &NavContext) -> Option<NavEntry> {
        let current = context.current;
        if self.index >= self.entries.len() {
            self.entries = vec![current.clone()];
            self.index = 0;
        }
        let can_open = |index: &usize| {
            let entry = &self.entries[*index];
            !entry.is_same_place(current) && (context.is_entry_valid)(entry)
        };
        let found = match direction {
            NavDirection::Back => (0..self.index).rev().find(can_open),
            NavDirection::Forward => (self.index + 1..self.entries.len()).find(can_open),
        };
        if let Some(index) = found {
            self.index = index;
            return Some(self.entries[index].clone());
        }

        let keys = context.deck_card_keys;
        let card_index = current
            .card_key()
            .map_or(Some(0), |card| keys.iter().position(|key| key == card));
        let deck = |key: Option<&String>| NavEntry::Deck {
            card_key: key.cloned(),
        };
        match direction {
            NavDirection::Back if current.is_overlay() => {
                let closed = deck(
                    card_index
                        .and_then(|index| keys.get(index))
                        .or(keys.first()),
                );
                self.insert_before_current(closed.clone());
                Some(closed)
            }
            NavDirection::Back => {
                // why: a card that arrived in front of this one was never visited, yet is before it.
                let previous = deck(Some(&keys[card_index?.checked_sub(1)?]));
                self.insert_before_current(previous.clone());
                Some(previous)
            }
            NavDirection::Forward if current.is_overlay() => None,
            NavDirection::Forward => {
                let next = deck(Some(keys.get(card_index? + 1)?));
                self.record(next.clone(), keys);
                Some(next)
            }
        }
    }
}

/// why: one press of a mouse button can arrive both as a mouse event and as an app command.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavDedup {
    back_at: Option<i64>,
    forward_at: Option<i64>,
}

impl NavDedup {
    pub fn accept(&mut self, direction: NavDirection, now_ms: i64) -> bool {
        let last = match direction {
            NavDirection::Back => &mut self.back_at,
            NavDirection::Forward => &mut self.forward_at,
        };
        if last.is_some_and(|last| now_ms - last < NAV_DEDUP_MS) {
            return false;
        }
        *last = Some(now_ms);
        true
    }
}
