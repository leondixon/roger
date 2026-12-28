use roger_protocol::MergeBlockerInfo;
use serde_json::Value;

const UNREACHABLE: &str =
    "Roger's backend isn't responding. Check Roger is running, then try again.";
const TIMED_OUT: &str = "Roger's backend took too long to answer. Try again.";
const CONNECTION_LOST: &str = "The connection to Roger's backend was lost. Try again.";
const UNREADABLE: &str =
    "Roger's backend sent a reply this app can't read. Restart Roger, then try again.";

/// why: shown to the user, so it is the backend's own explanation when it gave one.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct ApiError {
    pub message: String,
    pub status: Option<u16>,
    pub data: Value,
}

impl ApiError {
    pub fn local(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
            data: Value::Null,
        }
    }

    pub(super) fn transport(request: &str, error: &reqwest::Error) -> Self {
        tracing::warn!(%request, detail = %chain(error), "could not talk to the backend");
        #[cfg(not(target_arch = "wasm32"))]
        let unreachable = error.is_connect();
        #[cfg(target_arch = "wasm32")]
        let unreachable = !error.is_timeout();
        Self::local(if unreachable {
            UNREACHABLE
        } else if error.is_timeout() {
            TIMED_OUT
        } else {
            CONNECTION_LOST
        })
    }

    pub(super) fn unreadable(request: &str, error: impl std::fmt::Display) -> Self {
        tracing::warn!(%request, detail = %error, "could not read the backend's reply");
        Self::local(UNREADABLE)
    }

    pub(super) fn from_body(status: u16, body: &str) -> Self {
        let data = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
        let message = data["error"]
            .as_str()
            .map(str::trim)
            .filter(|error| !error.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                tracing::warn!(status, %body, "the backend failed without saying why");
                format!("Roger's backend couldn't do that (status {status}). Try again.")
            });
        Self {
            message,
            status: Some(status),
            data,
        }
    }

    pub fn merge_blocker(&self) -> Option<MergeBlockerInfo> {
        serde_json::from_value(self.data.get("blocker")?.clone()).ok()
    }

    pub fn code(&self) -> Option<&str> {
        self.data["code"].as_str()
    }
}

pub(super) fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}
