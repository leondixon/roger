//! The Web API methods `integrations::slack` calls.

use super::NOT_AVAILABLE;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const OWNER: &str = "U0ROBIN0001";
const MAYA: &str = "U0MAYA00001";
const JONAS: &str = "U0JONAS0001";
const USERS: [(&str, &str, &str); 3] = [
    (OWNER, "robin", "Robin Reed"),
    (MAYA, "maya", "Maya Frost"),
    (JONAS, "jonas", "Jonas Bell"),
];

const SHOP: &str = "C0SHOP00001";
const DESIGN: &str = "C0DESIGN001";
const DM_MAYA: &str = "D0MAYA00001";
const CHANNELS: [(&str, &str, &str); 2] = [
    (SHOP, "pixel-shop", "Building the pixel fruit shop"),
    (DESIGN, "design", "Sprites, banners and colours"),
];

struct Message {
    channel: &'static str,
    ts: String,
    thread_ts: Option<String>,
    user: &'static str,
    text: String,
}

#[derive(Clone)]
pub struct Workspace {
    messages: Arc<Mutex<Vec<Message>>>,
}

/// Orders Slack timestamps (`seconds.microseconds`) numerically.
fn ts_key(ts: &str) -> (i64, i64) {
    let (secs, micros) = ts.split_once('.').unwrap_or((ts, "0"));
    (secs.parse().unwrap_or(0), micros.parse().unwrap_or(0))
}

fn stamp(secs: i64, sequence: usize) -> String {
    format!("{secs}.{sequence:06}")
}

impl Workspace {
    pub fn seeded() -> Self {
        let now = Utc::now().timestamp();
        let mut messages: Vec<Message> = Vec::new();
        // Minutes ago, then the thread it belongs to, given as an earlier message's index.
        let mut say = |channel, minutes: i64, parent: Option<usize>, user, text: &str| {
            let index = messages.len();
            let thread_ts = parent.map(|i: usize| messages[i].ts.clone());
            messages.push(Message {
                channel,
                ts: stamp(now - minutes * 60, index + 1),
                thread_ts,
                user,
                text: text.to_string(),
            });
            index
        };
        let codes = say(
            SHOP,
            26 * 60,
            None,
            MAYA,
            "Can we have discount codes before winter harvest week? Something like PIXEL10.",
        );
        say(
            SHOP,
            25 * 60,
            Some(codes),
            OWNER,
            "Yes, I have asked for it. A wrong code will say why.",
        );
        say(
            SHOP,
            24 * 60,
            Some(codes),
            JONAS,
            "Please keep the codes case-insensitive, people type them on phones.",
        );
        let cart = say(
            SHOP,
            21 * 60,
            None,
            JONAS,
            "My cart empties itself when I reload the page. Anyone else?",
        );
        say(
            SHOP,
            20 * 60,
            Some(cart),
            OWNER,
            "Seeing it too. Filed as FRUIT-4.",
        );
        say(
            SHOP,
            90,
            None,
            MAYA,
            "The winter banner looks lovely. Ready when you are.",
        );
        let melon = say(DESIGN, 10 * 60, None, MAYA, "First go at the watermelon sprite is in progress. Should the seeds be black or dark brown?");
        say(
            DESIGN,
            9 * 60,
            Some(melon),
            OWNER,
            "Black, so they read at small sizes.",
        );
        say(
            DM_MAYA,
            3 * 60,
            None,
            MAYA,
            "Could you look at the banner before lunch?",
        );
        say(DM_MAYA, 170, None, OWNER, "Will do.");
        Self {
            messages: Arc::new(Mutex::new(messages)),
        }
    }

    pub fn reset(&self) {
        let fresh = Self::seeded();
        let next = fresh
            .messages
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default();
        if let Ok(mut guard) = self.messages.lock() {
            *guard = next;
        }
    }
}

fn channel_json(id: &str, name: &str, topic: &str) -> Value {
    json!({
        "id": id, "name": name, "is_channel": true, "is_private": false,
        "num_members": USERS.len(), "topic": { "value": topic }
    })
}

fn conversations() -> Vec<Value> {
    CHANNELS
        .iter()
        .map(|(id, name, topic)| channel_json(id, name, topic))
        .chain([json!({ "id": DM_MAYA, "user": MAYA, "is_im": true })])
        .collect()
}

fn user_json((id, handle, real): (&str, &str, &str)) -> Value {
    json!({
        "id": id, "name": handle, "real_name": real, "is_bot": false,
        "profile": { "display_name": real }
    })
}

fn message_json(message: &Message, all: &[Message]) -> Value {
    let replies: Vec<&Message> = all
        .iter()
        .filter(|m| m.channel == message.channel && m.thread_ts.as_ref() == Some(&message.ts))
        .collect();
    let mut value = json!({
        "type": "message",
        "ts": message.ts,
        "user": message.user,
        "text": message.text,
        "reply_count": replies.len(),
    });
    if let Some(latest) = replies.last() {
        value["thread_ts"] = json!(message.ts);
        value["latest_reply"] = json!(latest.ts);
    }
    if let Some(parent) = &message.thread_ts {
        value["thread_ts"] = json!(parent);
    }
    value
}

fn failure(error: &str) -> Value {
    json!({ "ok": false, "error": error })
}

fn history(messages: &[Message], channel: &str, params: &HashMap<String, String>) -> Value {
    let thread = params.get("ts");
    let inclusive = params.get("inclusive").is_some_and(|v| v == "true");
    let in_range = |ts: &str| {
        let after = params.get("oldest").map_or(true, |oldest| {
            ts_key(ts) > ts_key(oldest) || (inclusive && ts == oldest)
        });
        let before = params
            .get("latest")
            .map_or(true, |latest| ts_key(ts) <= ts_key(latest));
        after && before
    };
    let mut found: Vec<&Message> = messages
        .iter()
        .filter(|m| m.channel == channel)
        .filter(|m| match thread {
            // Slack repeats a thread's parent even when it is older than `oldest`.
            Some(ts) => &m.ts == ts || (m.thread_ts.as_ref() == Some(ts) && in_range(&m.ts)),
            None => m.thread_ts.is_none() && in_range(&m.ts),
        })
        .collect();
    found.sort_by_key(|m| ts_key(&m.ts));
    // Like Slack: a thread reads oldest first, a channel newest first.
    if thread.is_none() {
        found.reverse();
        let limit = params.get("limit").and_then(|v| v.parse().ok());
        found.truncate(limit.unwrap_or(100));
    }
    json!({
        "ok": true,
        "messages": found.iter().map(|m| message_json(m, messages)).collect::<Vec<_>>(),
    })
}

pub async fn handle(
    State(workspace): State<Workspace>,
    Path(method): Path<String>,
    Query(mut params): Query<HashMap<String, String>>,
    body: Bytes,
) -> Json<Value> {
    if let Ok(Value::Object(posted)) = serde_json::from_slice(&body) {
        for (key, value) in posted {
            if let Value::String(value) = value {
                params.insert(key, value);
            }
        }
    }
    let param = |key: &str| params.get(key).map(String::as_str).unwrap_or_default();
    let channel = conversations().into_iter().find(|c| {
        let wanted = param("channel");
        c["id"] == wanted || c["user"] == wanted || c["name"] == wanted.trim_start_matches('#')
    });
    let channel_id = channel.as_ref().and_then(|c| {
        CHANNELS
            .iter()
            .map(|(id, ..)| *id)
            .chain([DM_MAYA])
            .find(|id| c["id"] == *id)
    });
    let mut messages = workspace.messages.lock().expect("sandbox Slack lock");

    Json(match method.as_str() {
        "auth.test" => {
            json!({ "ok": true, "user": "robin", "user_id": OWNER, "team": "Pixel Fruit" })
        }
        "users.list" => json!({ "ok": true, "members": USERS.map(user_json) }),
        "users.info" => match USERS.into_iter().find(|u| u.0 == param("user")) {
            Some(user) => json!({ "ok": true, "user": user_json(user) }),
            None => failure("user_not_found"),
        },
        "usergroups.list" => json!({ "ok": true, "usergroups": [] }),
        "users.conversations" | "conversations.list" => {
            let direct = param("types").split(',').any(|t| t == "im");
            let listed: Vec<Value> = conversations()
                .into_iter()
                .filter(|c| direct || c["is_im"] != true)
                .collect();
            json!({ "ok": true, "channels": listed })
        }
        "conversations.info" => match channel {
            Some(found) => json!({ "ok": true, "channel": found }),
            None => failure("channel_not_found"),
        },
        "conversations.history" | "conversations.replies" => match channel_id {
            Some(id) => history(&messages, id, &params),
            None => failure("channel_not_found"),
        },
        "chat.getPermalink" => json!({
            "ok": true,
            "permalink": format!(
                "https://pixelfruit.slack.com/archives/{}/p{}",
                param("channel"),
                param("message_ts").replace('.', "")
            )
        }),
        "chat.postMessage" => match channel_id {
            Some(id) => {
                let ts = stamp(Utc::now().timestamp(), messages.len() + 1);
                let thread_ts = params.get("thread_ts").cloned();
                messages.push(Message {
                    channel: id,
                    ts: ts.clone(),
                    thread_ts,
                    user: OWNER,
                    text: param("text").to_string(),
                });
                json!({
                    "ok": true, "ts": ts, "channel": id,
                    "message": { "user": OWNER, "text": param("text") }
                })
            }
            None => failure("channel_not_found"),
        },
        _ => failure(&format!("{method} is {NOT_AVAILABLE}")),
    })
}
