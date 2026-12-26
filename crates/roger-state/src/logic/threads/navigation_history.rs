use serde::{Deserialize, Serialize};

pub const MAX_HISTORY_ENTRIES: usize = 100;
pub const NAV_DEDUP_MS: i64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

/// A workspace file opened read-only in the Orchestrator inspector.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTarget {
    /// Thread whose folder the path is read from; None reads from Roger's own chat.
    pub task_id: Option<String>,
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
    Activity { task_id: String },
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
    /// The Card Deck, or the ambient view when it has no card.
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

    /// The card behind an overlay does not tell two entries apart.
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
    /// Whether a stored entry can still be opened.
    pub is_entry_valid: &'a dyn Fn(&NavEntry) -> bool,
}

/// Back and Forward through what the Orchestrator has shown. The owner calls `record` whenever
/// the visible state changes, and shows the entry that `step` returns.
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

    /// Closing an overlay never leaves it behind Back, but keeps it ahead for Forward.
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

    /// Puts `entry` at `index` as the current one and drops everything after it.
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

    /// The entry to show for a Back or Forward trigger, or None when there is nowhere to go.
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

#[cfg(test)]
mod tests {
    use super::NavDirection::{Back, Forward};
    use super::*;

    fn keys(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    fn deck(card: &str) -> NavEntry {
        NavEntry::Deck {
            card_key: Some(card.into()),
        }
    }

    fn empty_deck() -> NavEntry {
        NavEntry::Deck { card_key: None }
    }

    fn drawer(card: &str) -> NavEntry {
        NavEntry::Drawer {
            card_key: Some(card.into()),
        }
    }

    fn modal(modal_target: ModalTarget, card: &str) -> NavEntry {
        NavEntry::Modal {
            card_key: Some(card.into()),
            modal_target,
            artifacts_list_open: false,
        }
    }

    fn artifact(id: &str, card: &str) -> NavEntry {
        let artifact_id = id.into();
        modal(ModalTarget::Artifact { artifact_id }, card)
    }

    fn diff(id: &str, card: &str) -> NavEntry {
        modal(ModalTarget::Diff { task_id: id.into() }, card)
    }

    fn recorded(entries: &[NavEntry], cards: &[String]) -> NavHistory {
        let mut history = NavHistory::default();
        for entry in entries {
            history.record(entry.clone(), cards);
        }
        history
    }

    fn step(
        history: &mut NavHistory,
        direction: NavDirection,
        current: &NavEntry,
        cards: &[String],
    ) -> Option<NavEntry> {
        let is_entry_valid = |entry: &NavEntry| match entry {
            NavEntry::Deck { card_key: None } => cards.is_empty(),
            NavEntry::Deck {
                card_key: Some(key),
            } => cards.contains(key),
            _ => true,
        };
        history.step(
            direction,
            &NavContext {
                current,
                deck_card_keys: cards,
                is_entry_valid: &is_entry_valid,
            },
        )
    }

    /// Presses each button in turn, showing what every step returns.
    fn walk(
        history: &mut NavHistory,
        mut current: NavEntry,
        cards: &[String],
        steps: &[(NavDirection, Option<NavEntry>)],
    ) {
        for (index, (direction, expected)) in steps.iter().enumerate() {
            let target = step(history, *direction, &current, cards);
            assert_eq!(&target, expected, "step {index}");
            if let Some(target) = target {
                history.record(target.clone(), cards);
                current = target;
            }
        }
    }

    #[test]
    fn maps_the_two_navigation_mouse_buttons() {
        assert_eq!(mouse_nav_direction(3), Some(Back));
        assert_eq!(mouse_nav_direction(4), Some(Forward));
        for button in 0..3 {
            assert_eq!(mouse_nav_direction(button), None);
        }
    }

    #[test]
    fn back_closes_a_modal_and_forward_opens_it_again() {
        let cards = keys(&["a", "b"]);
        let mut history = recorded(&[deck("a"), artifact("1", "a")], &cards);
        walk(
            &mut history,
            artifact("1", "a"),
            &cards,
            &[(Back, Some(deck("a"))), (Forward, Some(artifact("1", "a")))],
        );
    }

    #[test]
    fn steps_back_through_several_modals_then_to_the_deck() {
        let cards = keys(&["a"]);
        let mut history = recorded(&[deck("a"), artifact("1", "a"), diff("t", "a")], &cards);
        walk(
            &mut history,
            diff("t", "a"),
            &cards,
            &[
                (Back, Some(artifact("1", "a"))),
                (Back, Some(deck("a"))),
                (Forward, Some(artifact("1", "a"))),
            ],
        );
    }

    #[test]
    fn a_modal_closed_by_hand_is_ahead_and_not_behind() {
        let cards = keys(&["a"]);
        let mut history = recorded(
            &[deck("a"), artifact("1", "a"), diff("t", "a"), deck("a")],
            &cards,
        );
        walk(
            &mut history,
            deck("a"),
            &cards,
            &[(Back, None), (Forward, Some(diff("t", "a")))],
        );
    }

    #[test]
    fn a_modal_closed_onto_another_card_stays_ahead_of_it() {
        let cards = keys(&["a", "b"]);
        let mut history = recorded(&[deck("a"), artifact("1", "a"), deck("b")], &cards);
        assert_eq!(
            history.entries(),
            [deck("a"), deck("b"), artifact("1", "a")]
        );
        assert_eq!(history.index(), 1);
        walk(&mut history, deck("b"), &cards, &[(Back, Some(deck("a")))]);
    }

    #[test]
    fn back_closes_the_drawer_and_opening_a_thread_replaces_it() {
        let cards = keys(&["a", "b", "c"]);
        let mut history = recorded(&[deck("a"), drawer("a")], &cards);
        walk(
            &mut history,
            drawer("a"),
            &cards,
            &[(Back, Some(deck("a"))), (Forward, Some(drawer("a")))],
        );
        history.record(artifact("9", "a"), &cards);
        walk(
            &mut history,
            artifact("9", "a"),
            &cards,
            &[(Back, Some(deck("a")))],
        );

        let mut history = recorded(&[deck("a"), drawer("a"), deck("c")], &cards);
        walk(&mut history, deck("c"), &cards, &[(Back, Some(deck("a")))]);
    }

    #[test]
    fn walks_the_deck_in_both_directions_and_stops_at_its_ends() {
        let cards = keys(&["a", "b", "c"]);
        let mut history = recorded(&[deck("a")], &cards);
        walk(
            &mut history,
            deck("a"),
            &cards,
            &[
                (Forward, Some(deck("b"))),
                (Forward, Some(deck("c"))),
                (Forward, None),
                (Back, Some(deck("b"))),
                (Back, Some(deck("a"))),
                (Back, None),
            ],
        );
    }

    #[test]
    fn follows_a_jump_between_cards() {
        let cards = keys(&["a", "b", "c", "d"]);
        let mut history = recorded(&[deck("a"), deck("d")], &cards);
        walk(
            &mut history,
            deck("d"),
            &cards,
            &[(Back, Some(deck("a"))), (Forward, Some(deck("d")))],
        );
    }

    #[test]
    fn steps_to_a_card_that_arrived_in_front_without_looping() {
        let mut history = recorded(&[deck("b")], &keys(&["b"]));
        walk(
            &mut history,
            deck("b"),
            &keys(&["a", "b"]),
            &[
                (Back, Some(deck("a"))),
                (Back, None),
                (Forward, Some(deck("b"))),
            ],
        );
    }

    #[test]
    fn skips_cards_that_are_gone() {
        let all = keys(&["a", "b", "c"]);
        let mut history = recorded(&[deck("a"), deck("b"), deck("c")], &all);
        walk(
            &mut history,
            deck("c"),
            &keys(&["a", "c"]),
            &[(Back, Some(deck("a")))],
        );
    }

    #[test]
    fn the_first_loaded_card_replaces_the_empty_placeholder() {
        let mut history = recorded(&[empty_deck()], &[]);
        history.record(deck("a"), &keys(&["a", "b"]));
        assert_eq!(history.entries(), [deck("a")]);
        assert_eq!(history.index(), 0);
    }

    #[test]
    fn back_from_the_first_ambient_view_does_nothing() {
        let mut history = recorded(&[empty_deck()], &[]);
        assert_eq!(step(&mut history, Back, &empty_deck(), &[]), None);
        assert_eq!(
            step(&mut NavHistory::default(), Back, &empty_deck(), &[]),
            None
        );
    }

    #[test]
    fn back_closes_an_overlay_that_has_nothing_behind_it() {
        let cards = keys(&["a", "b"]);
        let mut history = recorded(&[artifact("1", "gone")], &cards);
        walk(
            &mut history,
            artifact("1", "gone"),
            &cards,
            &[
                (Back, Some(deck("a"))),
                (Forward, Some(artifact("1", "gone"))),
            ],
        );
    }

    #[test]
    fn keeps_only_the_newest_entries() {
        let cards: Vec<String> = (0..150).map(|n| n.to_string()).collect();
        let entries: Vec<NavEntry> = cards.iter().map(|card| deck(card)).collect();
        let mut history = recorded(&entries, &cards);
        assert_eq!(history.entries(), &entries[50..]);
        assert_eq!(history.index(), 99);
        history.record(artifact("1", "149"), &cards);
        history.record(deck("149"), &cards);
        assert_eq!(history.entries().len(), MAX_HISTORY_ENTRIES);
        assert_eq!(history.entries()[history.index()], deck("149"));
    }

    #[test]
    fn one_press_reported_twice_navigates_once() {
        let mut dedup = NavDedup::default();
        assert!(dedup.accept(Back, 1000));
        assert!(!dedup.accept(Back, 1020));
        assert!(dedup.accept(Forward, 1020));
        assert!(dedup.accept(Back, 1220));
    }

    #[test]
    fn survives_a_round_trip_through_json() {
        let cards = keys(&["a"]);
        let file = ModalTarget::File(FileTarget {
            path: "src/a.rs".into(),
            line_start: Some(3),
            ..Default::default()
        });
        let history = recorded(&[deck("a"), diff("t", "a"), modal(file, "a")], &cards);
        let json = serde_json::to_string(&history).unwrap();
        assert!(json.contains(r#""modalTarget":{"kind":"diff","taskId":"t"}"#));
        assert_eq!(serde_json::from_str::<NavHistory>(&json).unwrap(), history);
    }
}
