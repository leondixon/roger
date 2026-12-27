use super::text::{collapse_and_trim, trim, trim_end};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckSelection<'a> {
    pub active_card_id: Option<&'a str>,
    pub active_index: usize,
}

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
