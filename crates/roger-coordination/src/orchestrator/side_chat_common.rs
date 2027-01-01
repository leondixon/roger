use axum::{
    http::StatusCode,
    response::{sse::Event, IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Deserializer};
use serde_json::json;
use std::convert::Infallible;
use tokio::sync::mpsc;

pub(super) type ApiError = (StatusCode, String);

pub(super) fn internal(e: String) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e)
}

pub(super) fn bad_request(msg: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, msg.into())
}

pub(super) fn conflict(msg: impl Into<String>) -> ApiError {
    (StatusCode::CONFLICT, msg.into())
}

pub(super) fn not_found(msg: impl Into<String>) -> ApiError {
    (StatusCode::NOT_FOUND, msg.into())
}

pub(super) fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

pub(super) fn respond<T: IntoResponse>(result: Result<T, ApiError>) -> Response {
    match result {
        Ok(body) => body.into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

pub(super) fn deserialize_optional_nullable<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

pub(super) async fn emit_sse(
    tx: &mpsc::Sender<Result<Event, Infallible>>,
    event_name: &str,
    data: String,
) {
    let _ = tx
        .send(Ok(Event::default().event(event_name).data(data)))
        .await;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ScannerEvent {
    Text(String),
    EditBlock(String),
}

#[derive(Debug)]
pub(super) struct EditTagScanner {
    open: &'static str,
    close: &'static str,
    buffer: String,
    in_tag: bool,
}

impl EditTagScanner {
    pub(super) fn new(open: &'static str, close: &'static str) -> Self {
        Self {
            open,
            close,
            buffer: String::new(),
            in_tag: false,
        }
    }

    pub(super) fn push(&mut self, chunk: &str) -> Vec<ScannerEvent> {
        self.buffer.push_str(chunk);
        let mut out = Vec::new();
        loop {
            if !self.in_tag {
                if let Some(pos) = self.buffer.find(self.open) {
                    if pos > 0 {
                        out.push(ScannerEvent::Text(self.buffer[..pos].to_string()));
                    }
                    self.buffer.drain(..pos + self.open.len());
                    self.in_tag = true;
                    continue;
                }
                let partial = (1..self.open.len())
                    .rev()
                    .find(|len| self.buffer.ends_with(&self.open[..*len]))
                    .unwrap_or(0);
                let safe_len = self.buffer.len() - partial;
                if safe_len > 0 {
                    out.push(ScannerEvent::Text(self.buffer[..safe_len].to_string()));
                    self.buffer.drain(..safe_len);
                }
                break;
            } else if let Some(pos) = self.buffer.find(self.close) {
                out.push(ScannerEvent::EditBlock(self.buffer[..pos].to_string()));
                self.buffer.drain(..pos + self.close.len());
                self.in_tag = false;
            } else {
                break;
            }
        }
        out
    }

    pub(super) fn finish(self) -> Vec<ScannerEvent> {
        if !self.in_tag && !self.buffer.is_empty() {
            vec![ScannerEvent::Text(self.buffer)]
        } else {
            Vec::new()
        }
    }
}

fn strip_fence_opener(text: &str) -> Option<&str> {
    let text = text.trim_end();
    text.strip_suffix("```json")
        .or_else(|| text.strip_suffix("```xml"))
}

pub(super) fn strip_tagged_edits(content: &str, open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut rest = content;
    while let Some(start) = rest.find(open) {
        let head = &rest[..start];
        let after_open = &rest[start + open.len()..];
        let tail = after_open
            .find(close)
            .map(|end| &after_open[end + close.len()..]);
        let fenced_head = strip_fence_opener(head);
        match tail {
            Some(tail) => {
                let (head, tail) = match (fenced_head, tail.trim_start().strip_prefix("```")) {
                    (Some(head), Some(tail)) => (head, tail),
                    _ => (head, tail),
                };
                out.push_str(head);
                rest = tail;
            }
            None => {
                out.push_str(fenced_head.unwrap_or(head));
                rest = "";
            }
        }
    }
    let partial = (1..open.len())
        .rev()
        .find(|len| rest.ends_with(&open[..*len]));
    match partial {
        Some(len) => {
            let head = &rest[..rest.len() - len];
            out.push_str(strip_fence_opener(head).unwrap_or(head));
        }
        None => out.push_str(rest),
    }
    out.trim().to_string()
}

pub const CUT_OFF_NOTE: &str = "_This reply was interrupted before it finished._";

/// why: the app quit, the user pressed Stop or the agent failed, so what was written is kept and says it is partial. The note
/// leads because a partial reply may end inside an open code block.
pub fn cut_off(reply: &str) -> String {
    match reply.trim() {
        "" => String::new(),
        partial => format!("{CUT_OFF_NOTE}\n\n{partial}"),
    }
}
