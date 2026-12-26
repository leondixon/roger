use super::text::non_empty;
use roger_protocol::{SlackAccount, SlackChannel, SlackConversationKind, SlackTokenKind};
use serde_json::Value;

/// "#" belongs to channels only; a DM's name is a person.
pub fn conversation_name(name: &str, kind: SlackConversationKind) -> String {
    match kind {
        SlackConversationKind::Dm | SlackConversationKind::GroupDm => name.to_string(),
        _ => format!("#{name}"),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelGroup<'a> {
    pub label: &'static str,
    pub channels: Vec<&'a SlackChannel>,
}

pub fn group_channels(channels: &[SlackChannel]) -> Vec<ChannelGroup<'_>> {
    let label = |channel: &SlackChannel| match channel.kind {
        SlackConversationKind::GroupDm => "Group DMs",
        SlackConversationKind::Dm => "Direct messages",
        _ => "Channels",
    };
    ["Channels", "Group DMs", "Direct messages"]
        .into_iter()
        .map(|group| ChannelGroup {
            label: group,
            channels: channels.iter().filter(|c| label(c) == group).collect(),
        })
        .filter(|group| !group.channels.is_empty())
        .collect()
}

pub fn connection_label(account: &SlackAccount, token_kind: Option<SlackTokenKind>) -> String {
    if token_kind == Some(SlackTokenKind::Bot) {
        format!("Connected as {} (bot)", account.user)
    } else if account.team.is_empty() {
        format!("Connected as {}", account.user)
    } else {
        format!("Connected as {} · {}", account.user, account.team)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostDescription {
    pub from: Option<String>,
    pub to: String,
    pub is_reply: bool,
    /// Raw ID of a recipient that could not be confirmed.
    pub unconfirmed_id: Option<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Records saved before `recipient` and `posting_as` existed only carry the raw channel.
pub fn describe_post(payload: &Value) -> PostDescription {
    let author = &payload["posting_as"];
    let name = non_empty(text(author, "name"));
    let from = match text(author, "kind") {
        "user" => Some(name.map_or("You".to_string(), |name| format!("@{name}"))),
        "bot" => Some(name.map_or("Bot".to_string(), |name| format!("@{name} (bot)"))),
        _ => None,
    };
    let recipient = payload.get("recipient").filter(|r| r.is_object());
    let to = match recipient {
        None => text(payload, "channel").to_string(),
        Some(recipient) => {
            let label = text(recipient, "label");
            match text(recipient, "kind") {
                "channel" | "private_channel" => format!("#{label}"),
                "dm" => format!("{label} (direct message)"),
                "group_dm" => format!("{label} (group DM)"),
                _ => text(recipient, "id").to_string(),
            }
        }
    };
    PostDescription {
        from,
        to,
        is_reply: !text(payload, "thread_ts").is_empty(),
        unconfirmed_id: recipient
            .filter(|r| text(r, "kind") == "unknown")
            .map(|r| text(r, "id").to_string()),
    }
}

pub fn describe_dm_access(payload: &Value) -> String {
    let conversation = &payload["conversation"];
    let Some(label) = non_empty(text(conversation, "label")) else {
        return "This agent wants to read one of your direct messages.".to_string();
    };
    let what = if text(conversation, "kind") == "group_dm" {
        "group DM"
    } else {
        "DM"
    };
    format!("This agent wants to read your {what} with {label}.")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlackPerson {
    pub id: String,
    pub name: String,
}

/// Reads the `mentions` of an approval payload, skipping entries without an ID or a name.
pub fn read_people(mentions: &Value) -> Vec<SlackPerson> {
    mentions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|mention| {
            Some(SlackPerson {
                id: mention.get("id")?.as_str()?.to_string(),
                name: non_empty(mention.get("name")?.as_str()?)?.to_string(),
            })
        })
        .collect()
}

/// Who a draft still notifies: a mention only survives while its `@Name` is in the text.
pub fn pinged_names<'a>(draft: &str, people: &'a [SlackPerson]) -> Vec<&'a str> {
    people
        .iter()
        .map(|person| person.name.as_str())
        .filter(|name| draft.contains(&format!("@{name}")))
        .collect()
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SlackRevision<'a> {
    pub prompt: &'a str,
    pub destination: Option<&'a SlackChannel>,
    pub edited_text: Option<&'a str>,
    pub people: &'a [SlackPerson],
}

/// What the agent is told when the user sends a Slack draft back instead of approving it.
pub fn revision_request(revision: &SlackRevision) -> String {
    let mut parts = vec![
        "Not sent: the user wants this Slack message changed first. Revise it and call slack_post again."
            .to_string(),
    ];
    if let Some(prompt) = non_empty(revision.prompt.trim()) {
        parts.push(format!("Requested changes: {prompt}"));
    }
    if let Some(channel) = revision.destination {
        parts.push(format!(
            "The user changed the destination to {} (channel {}).",
            conversation_name(&channel.name, channel.kind),
            channel.id
        ));
    }
    if let Some(edited) = revision.edited_text {
        parts.push(format!(
            "Start from the user's edited draft:\n\"\"\"\n{edited}\n\"\"\""
        ));
    }
    if !revision.people.is_empty() {
        let ids: Vec<String> = revision
            .people
            .iter()
            .map(|person| format!("@{} = <@{}>", person.name, person.id))
            .collect();
        parts.push(format!(
            "Keep notifying people by writing their ID: {}.",
            ids.join(", ")
        ));
    }
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn post_with(kind: &str, label: &str, extra: Value) -> PostDescription {
        let mut payload = json!({
            "channel": "C123",
            "text": "hi",
            "thread_ts": null,
            "recipient": {"id": "C123", "label": label, "kind": kind},
            "posting_as": {"name": "leon", "kind": "user"},
        });
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        describe_post(&payload)
    }

    fn post(kind: &str, label: &str) -> PostDescription {
        post_with(kind, label, json!({}))
    }

    fn channel(id: &str, name: &str, kind: SlackConversationKind) -> SlackChannel {
        SlackChannel {
            id: id.to_string(),
            name: name.to_string(),
            kind,
            ..SlackChannel::default()
        }
    }

    #[test]
    fn recipients_are_named_with_a_hash_for_channels_only() {
        assert_eq!(post("channel", "engineering").to, "#engineering");
        assert_eq!(post("private_channel", "leads").to, "#leads");
        assert_eq!(post("dm", "Sam Smith").to, "Sam Smith (direct message)");
        assert_eq!(post("group_dm", "Sam, Priya").to, "Sam, Priya (group DM)");
    }

    #[test]
    fn says_who_is_posting() {
        let from = |author: Value| post_with("channel", "eng", json!({"posting_as": author})).from;
        assert_eq!(post("channel", "eng").from.as_deref(), Some("@leon"));
        assert_eq!(
            from(json!({"name": "roger", "kind": "bot"})).as_deref(),
            Some("@roger (bot)")
        );
        assert_eq!(
            from(json!({"name": null, "kind": "user"})).as_deref(),
            Some("You")
        );
    }

    #[test]
    fn an_unconfirmed_recipient_shows_its_raw_id() {
        let described = post("unknown", "C123");
        assert_eq!(described.to, "C123");
        assert_eq!(described.unconfirmed_id.as_deref(), Some("C123"));
        assert_eq!(post("channel", "eng").unconfirmed_id, None);
    }

    #[test]
    fn marks_thread_replies() {
        let reply = post_with("channel", "eng", json!({"thread_ts": "1700000000.000100"}));
        assert!(reply.is_reply);
        assert!(!post("channel", "eng").is_reply);
    }

    #[test]
    fn older_records_show_the_plain_channel_id() {
        assert_eq!(
            describe_post(&json!({"channel": "C123", "text": "hi"})),
            PostDescription {
                from: None,
                to: "C123".to_string(),
                is_reply: false,
                unconfirmed_id: None,
            }
        );
    }

    #[test]
    fn dm_access_names_the_conversation() {
        let describe = |label: &str, kind: &str| {
            describe_dm_access(&json!({"conversation": {"id": "D1", "label": label, "kind": kind}}))
        };
        assert_eq!(
            describe("Sam Smith", "dm"),
            "This agent wants to read your DM with Sam Smith."
        );
        assert_eq!(
            describe("Sam, Priya", "group_dm"),
            "This agent wants to read your group DM with Sam, Priya."
        );
        assert_eq!(
            describe_dm_access(&json!({})),
            "This agent wants to read one of your direct messages."
        );
    }

    #[test]
    fn conversation_names_prefix_channels_only() {
        use SlackConversationKind::{Dm, GroupDm, PrivateChannel};
        assert_eq!(conversation_name("eng", PrivateChannel), "#eng");
        assert_eq!(conversation_name("Sam Smith", Dm), "Sam Smith");
        assert_eq!(conversation_name("Sam, Priya", GroupDm), "Sam, Priya");
    }

    #[test]
    fn groups_skip_empty_kinds() {
        let channels = [
            channel("D1", "D1", SlackConversationKind::Dm),
            channel("C1", "C1", SlackConversationKind::Channel),
            channel("C2", "C2", SlackConversationKind::PrivateChannel),
        ];
        let groups: Vec<(&str, Vec<&str>)> = group_channels(&channels)
            .into_iter()
            .map(|g| (g.label, g.channels.iter().map(|c| c.id.as_str()).collect()))
            .collect();
        assert_eq!(
            groups,
            [
                ("Channels", vec!["C1", "C2"]),
                ("Direct messages", vec!["D1"])
            ]
        );
    }

    #[test]
    fn a_bot_token_reads_differently_from_your_own() {
        let account = |user: &str| SlackAccount {
            user: user.to_string(),
            team: "Acme".to_string(),
        };
        assert_eq!(
            connection_label(&account("leon"), Some(SlackTokenKind::User)),
            "Connected as leon · Acme"
        );
        assert_eq!(
            connection_label(&account("roger"), Some(SlackTokenKind::Bot)),
            "Connected as roger (bot)"
        );
    }

    #[test]
    fn only_mentions_still_in_the_draft_are_pinged() {
        let people = read_people(&json!([
            {"id": "U1", "name": "Kate Cleavely"},
            {"id": "U2", "name": "Sam"}
        ]));
        assert_eq!(
            pinged_names("Hi @Kate Cleavely", &people),
            ["Kate Cleavely"]
        );
        assert!(pinged_names("Hi Kate", &people).is_empty());
        assert!(pinged_names("Hi @Sam", &read_people(&Value::Null)).is_empty());
    }

    #[test]
    fn a_revision_asks_for_a_new_post() {
        let request = revision_request(&SlackRevision {
            prompt: " put it in product ",
            ..SlackRevision::default()
        });
        assert!(request.contains("call slack_post again"));
        assert!(request.contains("Requested changes: put it in product"));
        assert!(!request.contains("destination"));
        assert!(!request.contains("edited draft"));
    }

    #[test]
    fn a_revision_carries_the_users_own_edits() {
        let people = [SlackPerson {
            id: "U1".to_string(),
            name: "Kate".to_string(),
        }];
        let request = revision_request(&SlackRevision {
            prompt: "shorter",
            destination: Some(&channel("C1", "product", SlackConversationKind::Channel)),
            edited_text: Some("Hi @Kate"),
            people: &people,
        });
        assert!(request.contains("#product (channel C1)"));
        assert!(request.contains("Hi @Kate"));
        assert!(request.contains("@Kate = <@U1>"));
    }
}
