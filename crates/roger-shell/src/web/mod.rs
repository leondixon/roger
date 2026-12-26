//! Web pages and video inside the native UI.
//!
//! A view declares *what* to show and *where* with `roger_layout::Element::web`; it never touches a web view.
//! Layout turns the element into a [`WebSurface`] on the frame, and the app hands every frame's
//! surfaces to [`WebHost::sync`], which creates, moves, clips and removes the native views.
//!
//! ```ignore
//! // In a view: an artifact preview that fills its panel.
//! Element::web(
//!     format!("artifact-{}", artifact.id),
//!     WebContent::Url { url: preview_url, auth: WebAuth::None },
//! )
//! .with_style(LayoutStyle::column().w_full().grow(1.0))
//! .child(loading_spinner)
//!
//! // In the state: read what the page said, and answer.
//! for json in state.take_web_messages("artifact-oart_1") { /* {"type":"roger:ready",…} */ }
//! state.apply_action(UiAction::Native(NativeAction::PostWebMessage {
//!     surface_id: "artifact-oart_1".into(),
//!     json: r#"{"type":"roger:set-mode","mode":"annotate","nonce":"…"}"#.into(),
//! }));
//! ```
//!
//! # Lifetime
//!
//! A page keeps running, with its scroll position and script state, while consecutive frames
//! declare the same id with equal content. Scrolling it out of view or covering it only hides it.
//! Changing the content reloads it, and leaving the id out of a frame destroys it.
//!
//! # Drawing over a page
//!
//! A native view always sits above the GPU canvas. Whatever the frame paints after the element
//! (a popover, a dialog, a scrim) is therefore cut out of the page, and clicks there reach the
//! canvas. An element's own children are painted beneath the page and show until it loads.
//!
//! # Keyboard
//!
//! AppKit's first responder is either the canvas or one page. [`WebHost::enter`] moves it, and
//! [`WebEventKind::Entered`] and [`WebEventKind::Left`] report every move, also those by a click, by
//! Tab past the last element of the page, or by an Escape that the page did not use.
//!
//! # Messages
//!
//! Pages written for an `<iframe>` work unchanged: `parent.postMessage(value, '*')` arrives as
//! [`WebEventKind::Message`], and [`WebHost::post_message`] fires a `message` event in the page.
//! Messages are untrusted input: validate them, and check a nonce where one is agreed on. Nothing
//! is queued for a page that has not loaded, so let the page speak first.
//!
//! # Isolation
//!
//! - Every page has its own empty, in-memory cookie and storage jar.
//! - [`WebContent::Html`] runs in an opaque origin with [`HTML_CSP`]: scripts and remote images
//!   work, network connections do not.
//! - No page sees the backend token. [`WebAuth::Backend`] adds it to the first request of a page,
//!   or to each media request, on the native side, and only for the backend's own origin.
//! - A page cannot leave its document; see [`decide_navigation`](crate::url_policy::decide_navigation).
//!   Links the user clicks open in the browser. Downloads, dialogs, pop-ups, camera and microphone
//!   are refused.
//!
//! [`WebSurface`]: roger_core::WebSurface
//! [`WebContent::Html`]: roger_core::WebContent::Html
//! [`WebAuth::Backend`]: roger_core::WebAuth::Backend
//! [`WebEventKind::Entered`]: roger_core::WebEventKind::Entered
//! [`WebEventKind::Left`]: roger_core::WebEventKind::Left
//! [`WebEventKind::Message`]: roger_core::WebEventKind::Message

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

/// The policy for markup, the same as the backend's for artifact previews.
pub const HTML_CSP: &str = "sandbox allow-scripts; default-src 'none'; \
    script-src 'unsafe-inline' 'unsafe-eval' data: blob: http: https:; \
    style-src 'unsafe-inline' data: blob: http: https:; img-src data: blob: http: https:; \
    media-src data: blob: http: https:; font-src data: blob: http: https:; connect-src 'none'";

/// The backend that may receive the app's token.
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
