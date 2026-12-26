//! why: a native page sits above the GPU canvas, so anything painted after it is cut out of it.
//! why: pages are isolated: own in-memory storage, no sight of the token, no leaving the document.
//! why: a page may post only JSON, up to 4M characters, from its top frame; it is untrusted.
//! why: leaving an id out of one frame, or changing its content, discards that page's state.

mod diagram;
mod media;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::WebHost;
#[cfg(not(target_os = "macos"))]
mod unsupported;
#[cfg(not(target_os = "macos"))]
pub use unsupported::WebHost;

use anyhow::{bail, Context, Result};
use roger_core::WebAuth;
use url::Url;

/// why: has to match the backend's policy for artifact previews.
pub const HTML_CSP: &str = "sandbox allow-scripts; default-src 'none'; \
    script-src 'unsafe-inline' 'unsafe-eval' data: blob: http: https:; \
    style-src 'unsafe-inline' data: blob: http: https:; img-src data: blob: http: https:; \
    media-src data: blob: http: https:; font-src data: blob: http: https:; connect-src 'none'";

/// why: only this backend may receive the app's token.
#[derive(Clone)]
pub struct WebBackend {
    origin: Url,
    token: Option<String>,
}

impl WebBackend {
    pub fn new(base_url: &str, token: Option<String>) -> Result<Self> {
        let origin = Url::parse(base_url)
            .with_context(|| format!("backend address {base_url:?} is not a URL"))?;
        Ok(Self { origin, token })
    }

    pub fn origin(&self) -> &Url {
        &self.origin
    }
}

fn authorization(url: &Url, auth: WebAuth, backend: Option<&WebBackend>) -> Result<Option<String>> {
    if auth == WebAuth::None {
        return Ok(None);
    }
    let Some(backend) = backend else {
        bail!(
            "{} needs the backend token, but there is no backend",
            url.path()
        );
    };
    if !crate::url_policy::is_same_origin(url, &backend.origin) {
        bail!(
            "refusing to send the backend token to {}",
            url.origin().ascii_serialization()
        );
    }
    Ok(backend
        .token
        .as_ref()
        .map(|token| format!("Bearer {token}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_goes_only_to_the_backend_and_only_when_asked() {
        let backend = WebBackend::new("http://127.0.0.1:48000", Some("secret".into())).unwrap();
        let file = Url::parse("http://127.0.0.1:48000/api/x").unwrap();
        let header = |url: &Url, auth| authorization(url, auth, Some(&backend));

        assert_eq!(header(&file, WebAuth::None).unwrap(), None);
        assert_eq!(
            header(&file, WebAuth::Backend).unwrap().as_deref(),
            Some("Bearer secret")
        );
        for elsewhere in [
            "http://127.0.0.1:48001/api/x",
            "https://example.com/",
            "file:///x",
        ] {
            let url = Url::parse(elsewhere).unwrap();
            assert!(header(&url, WebAuth::Backend).is_err(), "{elsewhere}");
        }
    }
}
