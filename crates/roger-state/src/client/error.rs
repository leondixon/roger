use roger_protocol::MergeBlockerInfo;
use serde_json::Value;

const UNREACHABLE: &str =
    "Roger's backend isn't responding. Check Roger is running, then try again.";
const TIMED_OUT: &str = "Roger's backend took too long to answer. Try again.";
const CONNECTION_LOST: &str = "The connection to Roger's backend was lost. Try again.";
const UNREADABLE: &str =
    "Roger's backend sent a reply this app can't read. Restart Roger, then try again.";
const HOST_UNREACHABLE: &str =
    "The server holding this file can't be reached. Check your connection, then try again.";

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
        Self::local(if error.is_connect() {
            UNREACHABLE
        } else if error.is_timeout() {
            TIMED_OUT
        } else {
            CONNECTION_LOST
        })
    }

    pub(super) fn media_host(error: &reqwest::Error) -> Self {
        tracing::warn!(detail = %chain(error), "could not load media from another host");
        Self::local(HOST_UNREACHABLE)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backends_explanation_is_what_people_read() {
        let error = ApiError::from_body(409, r#"{"error":"Branch is behind","code":"stale"}"#);
        assert_eq!(error.to_string(), "Branch is behind");
        assert_eq!(error.code(), Some("stale"));
        assert_eq!(error.status, Some(409));
        assert!(error.merge_blocker().is_none());
    }

    #[test]
    fn bodies_without_an_explanation_become_a_plain_sentence() {
        for body in ["", "boom"] {
            assert_eq!(
                ApiError::from_body(502, body).to_string(),
                "Roger's backend couldn't do that (status 502). Try again."
            );
        }
    }

    fn read_only(url: String) -> crate::client::BackendClient {
        crate::client::BackendClient::new(url, None)
    }

    #[tokio::test]
    async fn a_stopped_backend_is_explained_without_its_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = read_only(url).health().await.unwrap_err();
        assert_eq!(error.message, UNREACHABLE);
    }

    #[tokio::test]
    async fn a_dropped_connection_and_a_garbled_reply_are_explained_plainly() {
        for (reply, expected) in [
            (
                "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n9\r\n{",
                CONNECTION_LOST,
            ),
            (
                "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n[]",
                UNREADABLE,
            ),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                use std::io::{Read, Write};
                let (mut socket, _) = listener.accept().unwrap();
                let _ = socket.read(&mut [0; 4096]).unwrap();
                socket.write_all(reply.as_bytes()).unwrap();
            });
            let error = read_only(url).health().await.unwrap_err();
            server.join().unwrap();
            assert_eq!(error.message, expected);
        }
    }
}
