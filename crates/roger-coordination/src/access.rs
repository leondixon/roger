use crate::runtime::acp_manager::SessionTokenInfo;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum AuthContext {
    UiClient,
    AgentSession(SessionTokenInfo),
    Device(String),
}

/// why: Lets a route open its own previews without handing it the master token.
#[derive(Clone)]
pub struct PreviewSigner(pub Arc<String>);

impl PreviewSigner {
    pub fn sign(&self, artifact_id: &str) -> String {
        compute_artifact_preview_token(&self.0, artifact_id)
    }
}

/// why: mockup preview iframes get a single-artifact HMAC-SHA256 capability token so that their
/// `src` URL never contains the master `ROGER_AUTH_TOKEN`.
pub fn compute_artifact_preview_token(expected: &str, artifact_id: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, expected.as_bytes());
    let msg = format!("orchestrator-artifact-preview:{artifact_id}");
    let tag = ring::hmac::sign(&key, msg.as_bytes());
    let mut out = String::with_capacity(tag.as_ref().len() * 2);
    for byte in tag.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}
