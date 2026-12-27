use super::text::non_empty;
use roger_protocol::{SlackAccount, SlackChannel, SlackConversationKind, SlackTokenKind};
use serde_json::Value;

/// why: "#" belongs to channels only; a DM's name is a person.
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
    pub unconfirmed_id: Option<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// why: records saved before `recipient` and `posting_as` existed only carry the raw channel.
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

pub use roger_kit::slack_mrkdwn::SlackPerson;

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

/// why: a mention only notifies while its `@Name` is still in the draft.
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
