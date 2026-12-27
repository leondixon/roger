use super::{json_body, ApiRequest, HttpMethod};
use crate::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StreamCommand {
    Orchestrator {
        chat_id: String,
        body: SendChatMessageBody,
    },
    DecisionChat {
        decision_id: String,
        body: SendDecisionChatBody,
    },
    PlanSideChat {
        decision_id: String,
        chat_id: String,
        body: StreamSideChatBody,
    },
    ArtifactSideChat {
        artifact_id: String,
        chat_id: String,
        body: StreamSideChatBody,
    },
    StandaloneChat {
        chat_id: String,
        body: StreamSideChatBody,
    },
}

/// why: at most one stream runs per target.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StreamTarget {
    Orchestrator {
        chat_id: String,
    },
    DecisionChat {
        decision_id: String,
        question_id: Option<String>,
    },
    PlanSideChat {
        chat_id: String,
    },
    ArtifactSideChat {
        chat_id: String,
    },
    StandaloneChat {
        chat_id: String,
    },
}

impl StreamTarget {
    pub fn key(&self) -> String {
        match self {
            Self::Orchestrator { chat_id } => format!("orchestrator:{chat_id}"),
            Self::DecisionChat {
                decision_id,
                question_id,
            } => format!(
                "decision:{decision_id}:{}",
                question_id.as_deref().unwrap_or_default()
            ),
            Self::PlanSideChat { chat_id } => format!("plan:{chat_id}"),
            Self::ArtifactSideChat { chat_id } => format!("artifact:{chat_id}"),
            Self::StandaloneChat { chat_id } => format!("standalone:{chat_id}"),
        }
    }
}

impl StreamCommand {
    pub fn attach(&mut self, files: Vec<Attachment>) {
        match self {
            Self::Orchestrator { body, .. } => body.attachments.extend(files),
            Self::DecisionChat { body, .. } => body.attachments.extend(files),
            Self::PlanSideChat { body, .. }
            | Self::ArtifactSideChat { body, .. }
            | Self::StandaloneChat { body, .. } => body.attachments.extend(files),
        }
    }

    pub fn target(&self) -> StreamTarget {
        match self {
            Self::Orchestrator { chat_id, .. } => StreamTarget::Orchestrator {
                chat_id: chat_id.clone(),
            },
            Self::DecisionChat { decision_id, body } => StreamTarget::DecisionChat {
                decision_id: decision_id.clone(),
                question_id: body.question_id.clone(),
            },
            Self::PlanSideChat { chat_id, .. } => StreamTarget::PlanSideChat {
                chat_id: chat_id.clone(),
            },
            Self::ArtifactSideChat { chat_id, .. } => StreamTarget::ArtifactSideChat {
                chat_id: chat_id.clone(),
            },
            Self::StandaloneChat { chat_id, .. } => StreamTarget::StandaloneChat {
                chat_id: chat_id.clone(),
            },
        }
    }

    pub fn content(&self) -> &str {
        match self {
            Self::Orchestrator { body, .. } => &body.content,
            Self::DecisionChat { body, .. } => &body.content,
            Self::PlanSideChat { body, .. }
            | Self::ArtifactSideChat { body, .. }
            | Self::StandaloneChat { body, .. } => &body.content,
        }
    }

    pub fn is_retry(&self) -> bool {
        match self {
            Self::Orchestrator { .. } => false,
            Self::DecisionChat { body, .. } => body.retry,
            Self::PlanSideChat { body, .. }
            | Self::ArtifactSideChat { body, .. }
            | Self::StandaloneChat { body, .. } => body.retry,
        }
    }

    pub fn request(&self) -> ApiRequest {
        let (path, body) = match self {
            Self::Orchestrator { chat_id, body } => (
                route!("/api/chats/{}/messages/stream", chat_id),
                json_body(body),
            ),
            Self::DecisionChat { decision_id, body } => (
                route!("/api/orchestrator/decisions/{}/chat", decision_id),
                json_body(body),
            ),
            Self::PlanSideChat {
                decision_id,
                chat_id,
                body,
            } => (
                route!(
                    "/api/orchestrator/decisions/{}/side-chats/{}/stream",
                    decision_id,
                    chat_id
                ),
                // why: this route requires `attachments` even when there are none.
                json_body(body).map(|mut raw| {
                    raw["attachments"] = json!(body.attachments);
                    raw
                }),
            ),
            Self::ArtifactSideChat {
                artifact_id,
                chat_id,
                body,
            } => (
                route!(
                    "/api/orchestrator/artifacts/{}/side-chats/{}/stream",
                    artifact_id,
                    chat_id
                ),
                json_body(body),
            ),
            Self::StandaloneChat { chat_id, body } => (
                route!("/api/orchestrator/side-chats/{}/stream", chat_id),
                json_body(body),
            ),
        };
        ApiRequest {
            method: HttpMethod::Post,
            path,
            body,
            mutating: true,
            label: "send the message",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    UserMessage(Value),
    ChatUpdated(Box<Chat>),
    Delta(String),
    Thought(String),
    ToolCall(Box<ToolCallRecord>),
    Plan(Vec<PlanEntry>),
    Usage(ContextWindowUsage),
    LiveEdit {
        side_chat: Value,
    },
    ThreadProposal(Box<OrchThreadProposal>),
    Done {
        message: Option<Value>,
        side_chat: Option<Value>,
    },
    Error(String),
    Unknown {
        name: String,
        payload: Value,
    },
}

impl StreamEvent {
    pub fn parse(name: &str, data: &str) -> Result<Self, serde_json::Error> {
        fn text(payload: &Value) -> String {
            payload["text"].as_str().unwrap_or_default().to_string()
        }
        /// why: side chats wrap a value in `{ "<key>": value }`; the main chat sends it bare.
        fn unwrap(mut payload: Value, key: &str) -> Value {
            match payload.get_mut(key) {
                Some(inner) if inner.is_object() => inner.take(),
                _ => payload,
            }
        }
        let mut payload: Value = serde_json::from_str(data)?;
        Ok(match name {
            "user_message" => Self::UserMessage(unwrap(payload, "message")),
            "chat_updated" => Self::ChatUpdated(serde_json::from_value(payload)?),
            "delta" => Self::Delta(text(&payload)),
            "thought" => Self::Thought(text(&payload)),
            "tool_call" => Self::ToolCall(serde_json::from_value(unwrap(payload, "tool_call"))?),
            "plan" => Self::Plan(serde_json::from_value(payload["entries"].take())?),
            "usage" => Self::Usage(serde_json::from_value(payload)?),
            "live_edit" => Self::LiveEdit {
                side_chat: payload["side_chat"].take(),
            },
            "thread_proposal" => {
                Self::ThreadProposal(Box::new(serde_json::from_value(unwrap(
                    payload, "proposal",
                ))?))
            }
            "done" => {
                if payload.get("side_chat").is_some() || payload.get("message").is_some() {
                    let mut part = |key: &str| {
                        payload
                            .get_mut(key)
                            .map(Value::take)
                            .filter(|value| !value.is_null())
                    };
                    Self::Done {
                        message: part("message"),
                        side_chat: part("side_chat"),
                    }
                } else {
                    Self::Done {
                        message: Some(payload).filter(|value| !value.is_null()),
                        side_chat: None,
                    }
                }
            }
            "error" => Self::Error(
                payload["error"]
                    .as_str()
                    .filter(|error| !error.is_empty())
                    .unwrap_or("Stream error")
                    .to_string(),
            ),
            _ => Self::Unknown {
                name: name.to_string(),
                payload,
            },
        })
    }
}

/// why: bytes may break anywhere, even inside a character.
#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
}

impl SseParser {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<(String, String)> {
        self.buffer
            .extend(bytes.iter().copied().filter(|byte| *byte != b'\r'));
        let mut events = Vec::new();
        while let Some(end) = self.buffer.windows(2).position(|pair| pair == b"\n\n") {
            let block: Vec<u8> = self.buffer.drain(..end + 2).collect();
            events.extend(Self::parse_block(&block));
        }
        events
    }

    pub fn finish(&mut self) -> Option<(String, String)> {
        Self::parse_block(&std::mem::take(&mut self.buffer))
    }

    fn parse_block(block: &[u8]) -> Option<(String, String)> {
        let text = String::from_utf8_lossy(block);
        let mut name = "message";
        let mut data = Vec::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("event:") {
                name = rest.trim();
            } else if let Some(rest) = line.strip_prefix("data:") {
                data.push(rest.trim_start());
            }
        }
        (!data.is_empty()).then(|| (name.to_string(), data.join("\n")))
    }
}
