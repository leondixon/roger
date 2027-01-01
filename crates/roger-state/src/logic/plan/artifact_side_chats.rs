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

pub fn open_artifact_side_chats<'a>(
    chats: &'a [OrchArtifactSideChat],
    artifact_id: &str,
) -> Vec<&'a OrchArtifactSideChat> {
    side_chats_for_artifact(chats, artifact_id)
        .into_iter()
        .filter(|chat| chat.status == "open")
        .collect()
}

pub fn resolved_artifact_side_chats<'a>(
    chats: &'a [OrchArtifactSideChat],
    artifact_id: &str,
) -> Vec<&'a OrchArtifactSideChat> {
    side_chats_for_artifact(chats, artifact_id)
        .into_iter()
        .filter(|chat| matches!(chat.status.as_str(), "resolved" | "applied"))
        .collect()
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
    chat.edits
        .iter()
        .filter(|edit| !edit.undone && edit.applied_at.is_none())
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

fn anchor_artifact_edit_message_id<'a>(
    chat: &'a OrchArtifactSideChat,
    assistant_messages: &HashSet<&'a str>,
    edit: &'a OrchArtifactSideChatEdit,
) -> Option<&'a str> {
    if let Some(id) = edit
        .message_id
        .as_deref()
        .filter(|id| assistant_messages.contains(id))
    {
        return Some(id);
    }
    if edit.created_at.is_empty() {
        return None;
    }
    chat.messages
        .iter()
        .find(|m| {
            m.role != "user"
                && !m.created_at.is_empty()
                && m.created_at.as_str() >= edit.created_at.as_str()
        })
        .map(|m| m.id.as_str())
}

pub fn group_artifact_edits_by_message(chat: &OrchArtifactSideChat) -> ArtifactEditGroups<'_> {
    let assistant_messages: HashSet<&str> = chat
        .messages
        .iter()
        .filter(|m| m.role != "user")
        .map(|m| m.id.as_str())
        .collect();
    let mut groups = ArtifactEditGroups::default();
    for edit in &chat.edits {
        match anchor_artifact_edit_message_id(chat, &assistant_messages, edit) {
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
