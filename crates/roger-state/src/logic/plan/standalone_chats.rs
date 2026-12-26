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

/// The last open chat left once `discarded_id` is gone.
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

/// Prompt that carries a chat into a thread, dropping the oldest messages that do not fit.
/// Empty when the chat has nothing to carry.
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

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{OrchStandaloneChatMessage, OrchStandaloneChatStatus};

    fn chat(id: &str, position: i64, status: OrchStandaloneChatStatus) -> OrchStandaloneChat {
        OrchStandaloneChat {
            id: id.to_string(),
            position,
            status,
            title: "New chat".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            ..OrchStandaloneChat::default()
        }
    }

    fn open(id: &str, position: i64) -> OrchStandaloneChat {
        chat(id, position, OrchStandaloneChatStatus::Open)
    }

    fn message(role: &str, content: &str) -> OrchStandaloneChatMessage {
        OrchStandaloneChatMessage {
            role: role.to_string(),
            content: content.to_string(),
            ..OrchStandaloneChatMessage::default()
        }
    }

    fn with_messages(title: &str, messages: Vec<OrchStandaloneChatMessage>) -> OrchStandaloneChat {
        OrchStandaloneChat {
            title: title.to_string(),
            messages,
            ..open("sc_1", 0)
        }
    }

    fn ids<'a>(chats: impl IntoIterator<Item = &'a OrchStandaloneChat>) -> Vec<&'a str> {
        chats.into_iter().map(|chat| chat.id.as_str()).collect()
    }

    #[test]
    fn provides_starter_prompts() {
        assert!(STANDALONE_CHAT_STARTERS.len() >= 3);
        assert!(STANDALONE_CHAT_STARTERS
            .iter()
            .all(|s| !s.trim().is_empty()));
    }

    #[test]
    fn open_chats_sort_by_position_then_created_at() {
        let at = |id: &str, position, second: u32| OrchStandaloneChat {
            created_at: format!("2026-01-01T00:00:{second:02}Z"),
            ..open(id, position)
        };
        let chats = [
            at("a", 2, 1),
            at("b", 1, 5),
            at("c", 1, 2),
            chat("d", 0, OrchStandaloneChatStatus::Discarded),
            chat("e", 0, OrchStandaloneChatStatus::Archived),
        ];
        assert_eq!(ids(open_standalone_chats(&chats)), ["c", "b", "a"]);
    }

    #[test]
    fn archived_chats_sort_by_updated_at_descending() {
        let on = |id: &str, status, day: u32| OrchStandaloneChat {
            updated_at: format!("2026-01-{day:02}T00:00:00Z"),
            ..chat(id, 0, status)
        };
        let chats = [
            on("open", OrchStandaloneChatStatus::Open, 3),
            on("old", OrchStandaloneChatStatus::Archived, 1),
            on("new", OrchStandaloneChatStatus::Archived, 2),
            on("disc", OrchStandaloneChatStatus::Discarded, 4),
        ];
        assert_eq!(ids(archived_standalone_chats(&chats)), ["new", "old"]);
    }

    #[test]
    fn upsert_appends_in_order_and_replaces_by_id() {
        let mut chats = vec![open("c2", 2), open("c1", 0)];
        upsert_standalone_chat(&mut chats, open("c3", 1));
        assert_eq!(ids(&chats), ["c1", "c3", "c2"]);

        let mut updated = open("c1", 0);
        updated.title = "Updated".to_string();
        upsert_standalone_chat(&mut chats, updated);
        assert_eq!(chats.len(), 3);
        assert_eq!(chats[0].title, "Updated");

        upsert_standalone_chat(
            &mut chats,
            chat("c3", 1, OrchStandaloneChatStatus::Discarded),
        );
        assert_eq!(chats[1].status, OrchStandaloneChatStatus::Discarded);
        assert_eq!(ids(open_standalone_chats(&chats)), ["c1", "c2"]);
    }

    #[test]
    fn next_after_discard_is_the_last_open_chat_left() {
        let discarded = chat("c3", 2, OrchStandaloneChatStatus::Discarded);
        let archived = chat("c4", 3, OrchStandaloneChatStatus::Archived);
        let chats = [
            open("c1", 0),
            open("c2", 1),
            discarded.clone(),
            archived.clone(),
        ];
        assert_eq!(next_standalone_chat_after_discard(&chats, "c2"), Some("c1"));
        assert_eq!(next_standalone_chat_after_discard(&chats, "c1"), Some("c2"));
        assert_eq!(
            next_standalone_chat_after_discard(&[open("c1", 0), discarded, archived], "c1"),
            None
        );
        assert_eq!(
            next_standalone_chat_after_discard(&[open("a", 0), open("b", 1), open("c", 2)], "b"),
            Some("c")
        );
    }

    #[test]
    fn titles_fall_back_collapse_and_truncate() {
        let title = |seed: &str| derive_standalone_chat_title(seed, STANDALONE_CHAT_TITLE_MAX);
        assert_eq!(title(""), "New chat");
        assert_eq!(title("   \n\t  "), "New chat");
        assert_eq!(title("  Check\n  the   auth flow  "), "Check the auth flow");
        assert_eq!(
            title("Check [Auth flow](status:otask_1) now"),
            "Check Auth flow now"
        );
        let long = title(&"a".repeat(50));
        assert!(utf16_len(&long) <= 40);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn handoff_is_empty_without_messages() {
        let prompt = |messages| build_standalone_chat_handoff_prompt(&with_messages("x", messages));
        assert_eq!(prompt(vec![]), "");
        assert_eq!(prompt(vec![message("user", "   ")]), "");
    }

    #[test]
    fn handoff_lists_turns_under_the_title() {
        let chat = with_messages(
            "Auth refactor",
            vec![
                message("user", "How should we split sessions?"),
                message(
                    "assistant",
                    "Keep token refresh separate from cookie storage.",
                ),
            ],
        );
        assert_eq!(
            build_standalone_chat_handoff_prompt(&chat),
            "Continue from chat \"Auth refactor\":\n- User: How should we split sessions?\n- Roger: Keep token refresh separate from cookie storage."
        );
    }

    #[test]
    fn handoff_is_capped_and_keeps_recent_turns() {
        let messages = (0..12)
            .map(|i| {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                message(role, &format!("Turn {i} {}", "x".repeat(420)))
            })
            .collect();
        let prompt = build_standalone_chat_handoff_prompt(&with_messages("Long chat", messages));
        assert!(utf16_len(&prompt) <= 2400);
        assert!(prompt.contains("Turn 11"));
        assert!(prompt.contains("(7 earlier messages omitted)"));
    }
}
