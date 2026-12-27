use super::text::{collapse_and_trim, ellipsize, non_empty, trim};
use roger_protocol::{OrchArtifactSideChat, OrchArtifactSideChatEdit, OrchSideChatQuote};
use std::collections::{HashMap, HashSet};

pub const ARTIFACT_SIDE_CHAT_TITLE_MAX: usize = 28;
pub const QUOTE_CHIP_LABEL_MAX: usize = 36;

fn sort_key(chat: &OrchArtifactSideChat) -> (i64, &str) {
    (chat.position, &chat.created_at)
}

pub fn side_chats_for_artifact<'a>(
    chats: &'a [OrchArtifactSideChat],
    artifact_id: &str,
) -> Vec<&'a OrchArtifactSideChat> {
    let mut tabs: Vec<_> = chats
        .iter()
        .filter(|chat| chat.artifact_id == artifact_id && chat.status != "discarded")
        .collect();
    tabs.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    tabs
}

pub fn upsert_artifact_side_chat(
    chats: &mut Vec<OrchArtifactSideChat>,
    incoming: OrchArtifactSideChat,
) {
    match chats.iter_mut().find(|chat| chat.id == incoming.id) {
        Some(chat) => *chat = incoming,
        None => chats.push(incoming),
    }
    chats.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
}

pub fn active_artifact_side_chat_edits(
    chat: &OrchArtifactSideChat,
) -> impl Iterator<Item = &OrchArtifactSideChatEdit> {
    chat.edits.iter().filter(|edit| !edit.undone)
}

pub fn active_artifact_edit_count(chat: &OrchArtifactSideChat) -> usize {
    active_artifact_side_chat_edits(chat).count()
}

pub fn has_unapplied_artifact_edits(chat: &OrchArtifactSideChat) -> bool {
    chat.status == "open" && active_artifact_side_chat_edits(chat).next().is_some()
}

#[derive(Debug, Default, PartialEq)]
pub struct ArtifactEditGroups<'a> {
    pub by_message_id: HashMap<&'a str, Vec<&'a OrchArtifactSideChatEdit>>,
    pub unlinked: Vec<&'a OrchArtifactSideChatEdit>,
}

pub fn group_artifact_edits_by_message(chat: &OrchArtifactSideChat) -> ArtifactEditGroups<'_> {
    let messages: HashSet<&str> = chat.messages.iter().map(|m| m.id.as_str()).collect();
    let mut groups = ArtifactEditGroups::default();
    for edit in &chat.edits {
        match edit
            .message_id
            .as_deref()
            .filter(|id| messages.contains(id))
        {
            Some(id) => groups.by_message_id.entry(id).or_default().push(edit),
            None => groups.unlinked.push(edit),
        }
    }
    groups
}

pub fn next_artifact_side_chat_after_discard<'a>(
    chats: &'a [OrchArtifactSideChat],
    artifact_id: &str,
    discarded_id: &str,
) -> Option<&'a str> {
    side_chats_for_artifact(chats, artifact_id)
        .into_iter()
        .rev()
        .map(|chat| chat.id.as_str())
        .find(|id| *id != discarded_id)
}

pub fn derive_artifact_side_chat_title(
    anchor: Option<&OrchSideChatQuote>,
    artifact_title: Option<&str>,
    max_len: usize,
) -> String {
    let from_anchor = anchor.and_then(|quote| {
        let label = || non_empty(Some(&quote.label));
        match quote.kind.as_str() {
            "element" => non_empty(quote.element_label.as_deref())
                .or_else(label)
                .or_else(|| non_empty(quote.selector.as_deref())),
            "text" => non_empty(quote.text.as_deref()).or_else(label),
            _ => None,
        }
    });
    let candidate = collapse_and_trim(from_anchor.or(artifact_title).unwrap_or_default());
    if candidate.is_empty() {
        return "Side chat".to_string();
    }
    ellipsize(&candidate, max_len)
}

pub fn format_quote_chip_label(quote: &OrchSideChatQuote, max_len: usize) -> String {
    const PREFIX: &str = "Inspect · ";
    const PREFIX_CHARS: usize = 10;
    if quote.kind == "element" {
        let raw = [
            quote.element_label.as_deref(),
            Some(quote.label.as_str()),
            quote.selector.as_deref(),
        ]
        .into_iter()
        .find_map(|text| non_empty(text.map(trim)))
        .unwrap_or("Element");
        let label = collapse_and_trim(raw.strip_prefix(PREFIX).unwrap_or(raw));
        let budget = max_len.saturating_sub(PREFIX_CHARS).max(8);
        return format!("{PREFIX}{}", ellipsize(&label, budget));
    }
    let text = collapse_and_trim(quote.text.as_deref().unwrap_or(&quote.label));
    if text.is_empty() {
        return "Quote".to_string();
    }
    format!("“{}”", ellipsize(&text, max_len.saturating_sub(2).max(6)))
}

fn dedupe_key(quote: &OrchSideChatQuote) -> [String; 4] {
    let selector = trim(quote.selector.as_deref().unwrap_or_default()).to_string();
    let text = collapse_and_trim(quote.text.as_deref().unwrap_or_default());
    let label = if selector.is_empty() && text.is_empty() {
        collapse_and_trim(&quote.label)
    } else {
        String::new()
    };
    [quote.kind.clone(), selector, text, label]
}

pub fn add_side_chat_quotes(
    quotes: &mut Vec<OrchSideChatQuote>,
    incoming: impl IntoIterator<Item = OrchSideChatQuote>,
) {
    quotes.extend(incoming);
    let mut seen = HashSet::new();
    quotes.retain(|quote| seen.insert(dedupe_key(quote)));
}

pub fn starter_prompts_for_artifact_kind(kind: &str) -> [&'static str; 2] {
    match kind {
        "design" | "mockup" => [
            "Critique the layout & hierarchy",
            "Refine this element live",
        ],
        "image" => ["Spot visual or alignment issues", "Suggest what to improve"],
        "video" => [
            "Summarize what to verify here",
            "Suggest next steps for the thread",
        ],
        "spec" | "doc" | "mermaid" | "script" => {
            ["Explain the trade-offs here", "Refine this section live"]
        }
        "test_results" => [
            "Explain why these tests failed",
            "Suggest fixes for the failing cases",
        ],
        _ => ["Explain this artifact", "Suggest what to improve"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::OrchArtifactSideChatMessage;

    fn edit(id: &str) -> OrchArtifactSideChatEdit {
        OrchArtifactSideChatEdit {
            id: id.to_string(),
            message_id: Some("msg-a1".to_string()),
            ..OrchArtifactSideChatEdit::default()
        }
    }

    fn text_quote(id: &str, text: &str) -> OrchSideChatQuote {
        OrchSideChatQuote {
            id: id.to_string(),
            kind: "text".to_string(),
            label: "Primary button".to_string(),
            text: Some(text.to_string()),
            ..OrchSideChatQuote::default()
        }
    }

    fn element_quote(id: &str, selector: &str, label: &str) -> OrchSideChatQuote {
        OrchSideChatQuote {
            id: id.to_string(),
            kind: "element".to_string(),
            label: "Primary button".to_string(),
            selector: Some(selector.to_string()),
            element_label: Some(label.to_string()),
            ..OrchSideChatQuote::default()
        }
    }

    fn side_chat(id: &str, position: i64) -> OrchArtifactSideChat {
        OrchArtifactSideChat {
            id: id.to_string(),
            artifact_id: "art-1".to_string(),
            title: "Hero layout".to_string(),
            status: "open".to_string(),
            position,
            created_at: "2026-12-25T12:00:00Z".to_string(),
            ..OrchArtifactSideChat::default()
        }
    }

    fn ids(chats: Vec<&OrchArtifactSideChat>) -> Vec<&str> {
        chats.into_iter().map(|chat| chat.id.as_str()).collect()
    }

    #[test]
    fn filters_and_sorts_by_position_then_created_at() {
        let mut third = side_chat("asc-3", 1);
        third.created_at = "2026-12-25T12:05:00Z".to_string();
        let mut discarded = side_chat("asc-discarded", 0);
        discarded.status = "discarded".to_string();
        let mut other = side_chat("asc-other", 0);
        other.artifact_id = "art-2".to_string();
        let mut second = side_chat("asc-2", 1);
        second.created_at = "2026-12-25T12:01:00Z".to_string();
        let chats = [third, discarded, other, second, side_chat("asc-1", 0)];
        assert_eq!(
            ids(side_chats_for_artifact(&chats, "art-1")),
            ["asc-1", "asc-2", "asc-3"]
        );
    }

    #[test]
    fn upsert_keeps_order() {
        let mut chats = vec![side_chat("asc-2", 2)];
        upsert_artifact_side_chat(&mut chats, side_chat("asc-1", 1));
        assert_eq!(ids(chats.iter().collect()), ["asc-1", "asc-2"]);

        let mut updated = side_chat("asc-2", 2);
        updated.title = "Updated title".to_string();
        upsert_artifact_side_chat(&mut chats, updated);
        assert_eq!(chats.len(), 2);
        assert_eq!(chats[1].title, "Updated title");
    }

    #[test]
    fn tracks_active_edits_and_unapplied_status() {
        let mut open = side_chat("asc-1", 0);
        open.edits = vec![edit("e1"), edit("e2")];
        open.edits[1].undone = true;
        let mut applied = side_chat("asc-2", 0);
        applied.status = "applied".to_string();
        applied.edits = vec![edit("e3")];

        let active: Vec<_> = active_artifact_side_chat_edits(&open).collect();
        assert_eq!(active, [&open.edits[0]]);
        assert_eq!(active_artifact_edit_count(&open), 1);
        assert!(has_unapplied_artifact_edits(&open));
        assert!(!has_unapplied_artifact_edits(&applied));
        assert!(!has_unapplied_artifact_edits(&side_chat("asc-3", 0)));
    }

    #[test]
    fn groups_edits_by_message_and_collects_unlinked_ones() {
        let mut chat = side_chat("asc-1", 0);
        chat.messages = vec![OrchArtifactSideChatMessage {
            id: "msg-a1".to_string(),
            ..OrchArtifactSideChatMessage::default()
        }];
        chat.edits = vec![edit("e1"), edit("e2")];
        chat.edits[1].message_id = None;

        let groups = group_artifact_edits_by_message(&chat);
        assert_eq!(groups.by_message_id["msg-a1"], [&chat.edits[0]]);
        assert_eq!(groups.unlinked, [&chat.edits[1]]);
    }

    #[test]
    fn picks_a_tab_after_discard() {
        let chats = [side_chat("asc-1", 0), side_chat("asc-2", 1)];
        assert_eq!(
            next_artifact_side_chat_after_discard(&chats, "art-1", "asc-2"),
            Some("asc-1")
        );
        assert_eq!(
            next_artifact_side_chat_after_discard(&chats[..1], "art-1", "asc-1"),
            None
        );
    }

    #[test]
    fn derives_titles_from_the_anchor_or_the_artifact() {
        let element = element_quote("q", "#save-btn", "button: Save changes and continue");
        assert_eq!(
            derive_artifact_side_chat_title(Some(&element), Some("Mockup"), 20),
            "button: Save change…"
        );
        let text = text_quote("q", "Retry  with\nbackoff");
        let title = |anchor, artifact| {
            derive_artifact_side_chat_title(anchor, artifact, ARTIFACT_SIDE_CHAT_TITLE_MAX)
        };
        assert_eq!(title(Some(&text), Some("Spec")), "Retry with backoff");
        assert_eq!(title(None, Some("Architecture Spec")), "Architecture Spec");
        assert_eq!(title(None, Some("")), "Side chat");
    }

    #[test]
    fn formats_quote_chip_labels() {
        assert_eq!(
            format_quote_chip_label(
                &element_quote("q", "button.save", "button: Save"),
                QUOTE_CHIP_LABEL_MAX
            ),
            "Inspect · button: Save"
        );
        assert_eq!(
            format_quote_chip_label(
                &text_quote("q", "highlighted text passage"),
                QUOTE_CHIP_LABEL_MAX
            ),
            "“highlighted text passage”"
        );
        assert_eq!(
            format_quote_chip_label(&text_quote("q", "a very long highlighted text passage"), 20),
            "“a very long highl…”"
        );
    }

    #[test]
    fn dedupes_quotes_by_kind_selector_and_text() {
        let mut quotes = vec![
            text_quote("q1", "Retry  logic"),
            element_quote("q3", "#cta", "button: Go"),
        ];
        add_side_chat_quotes(
            &mut quotes,
            [
                text_quote("q2", "Retry logic"),
                element_quote("q4", "#cta", "button: Go"),
                element_quote("q5", "#cancel", "button: Cancel"),
            ],
        );
        let ids: Vec<&str> = quotes.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, ["q1", "q3", "q5"]);
    }

    #[test]
    fn tailors_starter_prompts_to_the_kind() {
        for (kind, prompts) in [
            (
                "design",
                [
                    "Critique the layout & hierarchy",
                    "Refine this element live",
                ],
            ),
            (
                "mockup",
                [
                    "Critique the layout & hierarchy",
                    "Refine this element live",
                ],
            ),
            (
                "image",
                ["Spot visual or alignment issues", "Suggest what to improve"],
            ),
            (
                "video",
                [
                    "Summarize what to verify here",
                    "Suggest next steps for the thread",
                ],
            ),
            (
                "spec",
                ["Explain the trade-offs here", "Refine this section live"],
            ),
            (
                "test_results",
                [
                    "Explain why these tests failed",
                    "Suggest fixes for the failing cases",
                ],
            ),
            ("url", ["Explain this artifact", "Suggest what to improve"]),
        ] {
            assert_eq!(starter_prompts_for_artifact_kind(kind), prompts);
        }
    }
}
