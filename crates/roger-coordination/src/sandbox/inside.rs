//! why: both the code that starts a sandbox and the backend running as one read these.

/// why: written last, so the launcher never connects a mockup to half-filled data.
pub const SEEDED_FILE: &str = "seeded";
pub const SANDBOX_MODEL: &str = "haiku";

pub fn enabled() -> bool {
    std::env::var("ROGER_SANDBOX").as_deref() == Ok("1")
}

pub fn model_override() -> Option<&'static str> {
    enabled().then_some(SANDBOX_MODEL)
}

pub fn integration_urls() -> Option<(String, String)> {
    if !enabled() {
        return None;
    }
    // why: with no port the URL is unusable, which beats falling back to the real services.
    let port = std::env::var("ROGER_PORT").unwrap_or_default();
    let base = format!("http://127.0.0.1:{port}/sandbox");
    Some((format!("{base}/linear"), format!("{base}/slack")))
}
