use super::BackendClient;
use roger_protocol::encode_component;
use url::Url;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactPreviewOptions {
    pub variant: Option<String>,
    pub nonce: Option<String>,
    /// `interact` or `annotate`.
    pub mode: Option<String>,
    pub version: Option<i64>,
    pub sandbox: Option<String>,
}

/// A token that opens one artifact, so previewed pages never see the backend's own token.
pub fn artifact_preview_token(token: &str, artifact_id: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, token.as_bytes());
    let message = format!("orchestrator-artifact-preview:{artifact_id}");
    ring::hmac::sign(&key, message.as_bytes())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl BackendClient {
    pub fn ws_url(&self) -> String {
        let ws_base = if let Some(rest) = self.base_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else if self.base_url.starts_with("ws://") || self.base_url.starts_with("wss://") {
            self.base_url.clone()
        } else {
            format!("ws://{}", self.base_url)
        };
        let raw = format!("{ws_base}/api/ws");
        match (&self.auth_token, Url::parse(&raw)) {
            (Some(token), Ok(mut parsed)) => {
                parsed.query_pairs_mut().append_pair("token", token);
                parsed.to_string()
            }
            (Some(token), Err(_)) => format!("{raw}?token={}", encode_component(token)),
            (None, _) => raw,
        }
    }

    /// Makes a media link loadable. The token is only added to links to this backend.
    pub fn resolve_media_url(&self, url: &str) -> String {
        if url.starts_with("data:") {
            return url.to_string();
        }
        let absolute = url.starts_with("http://") || url.starts_with("https://");
        let full = if absolute {
            url.to_string()
        } else {
            self.endpoint(url)
        };
        let Some(token) = &self.auth_token else {
            return full;
        };
        if !self.owns_url(&full) || full.contains("?token=") || full.contains("&token=") {
            return full;
        }
        let separator = if full.contains('?') { '&' } else { '?' };
        format!("{full}{separator}token={}", encode_component(token))
    }

    pub(super) fn owns_url(&self, url: &str) -> bool {
        url == self.base_url || url.starts_with(&format!("{}/", self.base_url))
    }

    pub fn html_preview_url(&self, url: &str, version: Option<&str>) -> String {
        let separator = if url.contains('?') { '&' } else { '?' };
        let mut target = format!("{url}{separator}preview=1");
        if let Some(version) = version {
            target.push_str(&format!("&_cb={}", encode_component(version)));
        }
        self.resolve_media_url(&target)
    }

    pub fn artifact_preview_url(
        &self,
        artifact_id: &str,
        options: &ArtifactPreviewOptions,
    ) -> String {
        let token = self
            .auth_token
            .as_deref()
            .map(|token| artifact_preview_token(token, artifact_id));
        let version = options.version.map(|version| version.to_string());
        let query: Vec<String> = [
            ("pt", &token),
            ("variant", &options.variant),
            ("nonce", &options.nonce),
            ("mode", &options.mode),
            ("v", &version),
            ("sandbox", &options.sandbox),
        ]
        .into_iter()
        .filter_map(|(name, value)| {
            let value = value.as_deref().filter(|value| !value.is_empty())?;
            Some(format!("{name}={}", encode_component(value)))
        })
        .collect();
        let path = self.endpoint(&format!(
            "/api/orchestrator/artifacts/{}/preview",
            encode_component(artifact_id)
        ));
        if query.is_empty() {
            path
        } else {
            format!("{path}?{}", query.join("&"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> BackendClient {
        BackendClient::new("http://127.0.0.1:5000/", Some("s&t".into()))
    }

    #[test]
    fn only_this_backend_receives_the_token() {
        let client = client();
        assert_eq!(
            client.resolve_media_url("/api/attachments/a.png"),
            "http://127.0.0.1:5000/api/attachments/a.png?token=s%26t"
        );
        assert_eq!(
            client.resolve_media_url("https://example.com/a.png"),
            "https://example.com/a.png"
        );
        assert_eq!(
            client.resolve_media_url("http://127.0.0.1:50001/a.png"),
            "http://127.0.0.1:50001/a.png"
        );
        assert_eq!(client.resolve_media_url("data:abc"), "data:abc");
        assert_eq!(
            client.html_preview_url("/x.html?a=1", Some("2")),
            "http://127.0.0.1:5000/x.html?a=1&preview=1&_cb=2&token=s%26t"
        );
    }

    #[test]
    fn artifact_previews_use_a_derived_token() {
        assert_ne!(
            artifact_preview_token("key", "a"),
            artifact_preview_token("key", "b")
        );
        let url = client().artifact_preview_url(
            "a/1",
            &ArtifactPreviewOptions {
                variant: Some("b".into()),
                version: Some(3),
                ..Default::default()
            },
        );
        assert_eq!(
            url,
            format!(
                "http://127.0.0.1:5000/api/orchestrator/artifacts/a%2F1/preview?pt={}&variant=b&v=3",
                artifact_preview_token("s&t", "a/1")
            )
        );
    }
}
