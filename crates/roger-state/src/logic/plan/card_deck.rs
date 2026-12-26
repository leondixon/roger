use super::text::{collapse_and_trim, trim, trim_end};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckSelection<'a> {
    pub active_card_id: Option<&'a str>,
    /// `0` when the deck is empty.
    pub active_index: usize,
}

/// Keeps the viewed card active wherever it moved to. Once it is gone, selects the card now at its
/// last index, and with no viewed card, the first one.
pub fn resolve_deck_selection<'a, K: AsRef<str>>(
    card_keys: &'a [K],
    current: Option<&str>,
    last_known_index: usize,
) -> DeckSelection<'a> {
    let Some(last) = card_keys.len().checked_sub(1) else {
        return DeckSelection {
            active_card_id: None,
            active_index: 0,
        };
    };
    let active_index = current.map_or(0, |current| {
        card_keys
            .iter()
            .position(|key| key.as_ref() == current)
            .unwrap_or(last_known_index.min(last))
    });
    DeckSelection {
        active_card_id: Some(card_keys[active_index].as_ref()),
        active_index,
    }
}

pub fn normalize_card_title(value: &str) -> String {
    let collapsed = collapse_and_trim(value);
    trim_end(collapsed.trim_end_matches(['.', '?', '!', ':', '…'])).to_lowercase()
}

/// Whether the thread title adds anything to the heading already in the card's body.
pub fn should_show_card_header_title(
    thread_title: Option<&str>,
    body_heading: Option<&str>,
) -> bool {
    let thread = trim(thread_title.unwrap_or_default());
    if thread.is_empty() {
        return false;
    }
    let body = trim(body_heading.unwrap_or_default());
    let normalized_thread = normalize_card_title(thread);
    let normalized_body = normalize_card_title(body);
    if normalized_thread.is_empty() || normalized_body.is_empty() {
        return thread.to_lowercase() != body.to_lowercase();
    }
    normalized_thread != normalized_body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(keys: &[&str], current: &str, last: usize) -> (Option<String>, usize) {
        let selection = resolve_deck_selection(keys, Some(current), last);
        (
            selection.active_card_id.map(str::to_string),
            selection.active_index,
        )
    }

    fn active(key: &str, index: usize) -> (Option<String>, usize) {
        (Some(key.to_string()), index)
    }

    #[test]
    fn keeps_the_viewed_card_when_cards_are_added() {
        assert_eq!(
            select(&["decision:new", "review:1", "review:2"], "review:1", 0),
            active("review:1", 1)
        );
        assert_eq!(
            select(
                &["decision:new", "permission:p1", "approval:a1", "review:1"],
                "review:1",
                0
            ),
            active("review:1", 3)
        );
        assert_eq!(
            select(&["decision:1", "review:1", "review:new"], "decision:1", 0),
            active("decision:1", 0)
        );
        assert_eq!(
            select(&["decision:1", "review:1", "review:new"], "review:1", 1),
            active("review:1", 1)
        );
    }

    #[test]
    fn moves_to_the_next_card_when_the_viewed_one_is_resolved() {
        assert_eq!(
            select(&["decision:1", "review:2"], "review:1", 1),
            active("review:2", 1)
        );
        assert_eq!(
            select(&["review:1", "review:2"], "decision:1", 0),
            active("review:1", 0)
        );
        assert_eq!(
            select(&["decision:1", "review:1"], "review:2", 2),
            active("review:1", 1)
        );
    }

    #[test]
    fn keeps_the_viewed_card_when_another_is_removed_or_the_order_changes() {
        assert_eq!(
            select(&["review:1", "review:2"], "review:1", 1),
            active("review:1", 0)
        );
        assert_eq!(
            select(&["review:2", "decision:1", "review:1"], "review:1", 0),
            active("review:1", 2)
        );
    }

    #[test]
    fn selects_the_card_that_arrives_in_an_empty_deck() {
        let empty = resolve_deck_selection::<&str>(&[], Some("decision:1"), 0);
        assert_eq!((empty.active_card_id, empty.active_index), (None, 0));

        let arrived = ["decision:fresh"];
        let next = resolve_deck_selection(&arrived, empty.active_card_id, empty.active_index);
        assert_eq!(
            (next.active_card_id, next.active_index),
            (Some("decision:fresh"), 0)
        );
    }

    #[test]
    fn clamps_an_out_of_range_index() {
        assert_eq!(select(&["a", "b"], "gone", 0), active("a", 0));
        assert_eq!(select(&["a", "b"], "gone", 99), active("b", 1));
    }

    fn shows(thread: &str, body: &str) -> bool {
        should_show_card_header_title(Some(thread), Some(body))
    }

    #[test]
    fn hides_the_header_title_when_it_repeats_the_body_heading() {
        let title = "Add dev backend reload / building indicator to Orchestrator view";
        assert!(!shows(title, title));
        assert!(!shows("  Fix   login bug ", "fix login bug"));
        assert!(!shows("Choose auth provider", "Choose auth provider?"));
        assert!(!shows("Deploy staging build...", "Deploy staging build"));
        assert_eq!(normalize_card_title("  Plan:   API v2... "), "plan: api v2");
    }

    #[test]
    fn shows_the_header_title_when_the_body_heading_differs() {
        assert!(shows(
            "Add dev backend reload indicator",
            "Where should the reload pill appear on narrow viewports?"
        ));
        assert!(shows("Fix flaky tests", "Run git push --force origin main"));
    }

    #[test]
    fn handles_missing_headings_and_blank_thread_titles() {
        assert!(shows("Refactor billing service", ""));
        assert!(should_show_card_header_title(
            Some("Refactor billing service"),
            None
        ));
        assert!(!shows("", "Confirm deployment"));
        assert!(!shows("   ", "Confirm deployment"));
        assert!(!should_show_card_header_title(
            None,
            Some("Confirm deployment")
        ));
    }
}
