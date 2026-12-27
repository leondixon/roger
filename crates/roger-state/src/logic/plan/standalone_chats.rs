use super::markdown_text::strip_status_refs;
use super::text::{collapse_and_trim, ellipsize, utf16_len};
pub use crate::side_chat::{archived_standalone_chats, open_standalone_chats};
use roger_protocol::OrchStandaloneChat;

pub const STANDALONE_CHAT_STARTERS: [&str; 4] = [
    "What's currently running or needs my review?",
    "Explain how this codebase is organized",
    "Help me think through a design before starting a thread",
    "Summarize recent decisions and open blockers",
];

pub const STANDALONE_CHAT_TITLE_MAX: usize = 40;
const MAX_HANDOFF_LENGTH: usize = 2400;
const MAX_HANDOFF_TURN_LENGTH: usize = 500;

pub fn upsert_standalone_chat(chats: &mut Vec<OrchStandaloneChat>, incoming: OrchStandaloneChat) {
    match chats.iter_mut().find(|chat| chat.id == incoming.id) {
        Some(chat) => *chat = incoming,
        None => chats.push(incoming),
    }
    chats.sort_by(|a, b| (a.position, &a.created_at).cmp(&(b.position, &b.created_at)));
}

pub fn next_standalone_chat_after_discard<'a>(
    chats: &'a [OrchStandaloneChat],
    discarded_id: &str,
) -> Option<&'a str> {
    open_standalone_chats(chats)
        .into_iter()
        .rev()
        .map(|chat| chat.id.as_str())
        .find(|id| *id != discarded_id)
}

pub fn derive_standalone_chat_title(seed: &str, max_len: usize) -> String {
    let normalized = collapse_and_trim(&strip_status_refs(seed));
    if normalized.is_empty() {
        return "New chat".to_string();
    }
    ellipsize(&normalized, max_len)
}

pub fn build_standalone_chat_handoff_prompt(chat: &OrchStandaloneChat) -> String {
    let lines: Vec<String> = chat
        .messages
        .iter()
        .filter_map(|message| {
            let content = collapse_and_trim(&strip_status_refs(&message.content));
            let role = if message.role == "user" {
                "User"
            } else {
                "Roger"
            };
            (!content.is_empty())
                .then(|| format!("- {role}: {}", ellipsize(&content, MAX_HANDOFF_TURN_LENGTH)))
        })
        .collect();
    if lines.is_empty() {
        return String::new();
    }

    let title = derive_standalone_chat_title(&chat.title, STANDALONE_CHAT_TITLE_MAX);
    let mut parts = vec![format!("Continue from chat \"{title}\":")];
    let mut length = utf16_len(&parts[0]);
    let mut omitted = lines.len();
    for line in lines.iter().rev() {
        let added = utf16_len(line) + 1;
        if omitted < lines.len() && length + added > MAX_HANDOFF_LENGTH {
            break;
        }
        length += added;
        omitted -= 1;
    }
    if omitted > 0 {
        let noun = if omitted == 1 { "message" } else { "messages" };
        parts.push(format!("- ({omitted} earlier {noun} omitted)"));
    }
    parts.extend(lines.into_iter().skip(omitted));
    ellipsize(&parts.join("\n"), MAX_HANDOFF_LENGTH)
}
