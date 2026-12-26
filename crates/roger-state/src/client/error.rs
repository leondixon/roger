use roger_protocol::MergeBlockerInfo;
use serde_json::Value;

/// Why a backend request failed. Displays as the backend's own explanation when it gave one.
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
        let mut message = format!("{request}: {error}");
        let mut source = std::error::Error::source(error);
        while let Some(cause) = source {
            message.push_str(&format!(": {cause}"));
            source = cause.source();
        }
        Self::local(message)
    }

    pub(super) fn from_body(status: u16, body: &str) -> Self {
        let data = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
        let message = data["error"]
            .as_str()
            .map(str::trim)
            .filter(|error| !error.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| match body.trim() {
                "" => format!("Request failed with status {status}"),
                text => format!("Request failed with status {status}: {text}"),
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

    /// Linear failures carry a machine-readable reason, such as `rate_limited`.
    pub fn code(&self) -> Option<&str> {
        self.data["code"].as_str()
    }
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
    fn bodies_without_an_explanation_keep_the_status() {
        assert_eq!(
            ApiError::from_body(502, "").to_string(),
            "Request failed with status 502"
        );
        assert_eq!(
            ApiError::from_body(500, "boom").to_string(),
            "Request failed with status 500: boom"
        );
    }
}
