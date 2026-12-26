//! Which addresses Roger opens, and which ones embedded pages may move to.

use url::Url;

/// Whether an address may be handed to the user's browser.
pub fn is_allowed_external_url(raw: &str) -> bool {
    Url::parse(raw.trim()).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "claude"))
}

pub(crate) fn is_same_origin(url: &Url, origin: &Url) -> bool {
    url.origin().is_tuple() && url.origin() == origin.origin()
}

#[derive(Debug, Clone, Copy)]
pub struct FrameNavigation<'a> {
    pub target: &'a str,
    /// The address the surface was declared with.
    pub content: &'a str,
    pub is_main_frame: bool,
    /// The declared content has not arrived yet, so this may be a redirect on the way to it.
    pub is_initial_load: bool,
    /// The user clicked or typed in the page just now.
    pub has_user_gesture: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationDecision {
    Allow,
    OpenExternal,
    Block,
}

/// Agents write the pages Roger embeds, and a page could carry data out in an address it moves to.
/// So a page stays on its own document, and only a user's click opens a link, in the browser.
pub fn decide_navigation(
    navigation: FrameNavigation<'_>,
    backend_origin: Option<&Url>,
) -> NavigationDecision {
    let Ok(target) = Url::parse(navigation.target) else {
        return NavigationDecision::Block;
    };
    if !navigation.is_main_frame {
        return match target.scheme() {
            "http" | "https" | "about" | "blob" | "data" => NavigationDecision::Allow,
            _ => NavigationDecision::Block,
        };
    }
    let Ok(content) = Url::parse(navigation.content) else {
        return NavigationDecision::Block;
    };
    if is_same_document(&target, &content) {
        return NavigationDecision::Allow;
    }

    let on_backend = |url: &Url| backend_origin.is_some_and(|origin| is_same_origin(url, origin));
    if on_backend(&content) {
        if on_backend(&target)
            && is_artifact_preview_path(content.path())
            && is_artifact_preview_path(target.path())
        {
            return NavigationDecision::Allow;
        }
    } else if matches!(content.scheme(), "http" | "https") {
        let is_redirect = navigation.is_initial_load && matches!(target.scheme(), "http" | "https");
        if (is_redirect && !on_backend(&target)) || is_same_origin(&target, &content) {
            return NavigationDecision::Allow;
        }
    }

    if navigation.has_user_gesture
        && is_allowed_external_url(navigation.target)
        && !on_backend(&target)
    {
        return NavigationDecision::OpenExternal;
    }
    NavigationDecision::Block
}

fn is_same_document(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
        && a.path() == b.path()
}

fn is_artifact_preview_path(path: &str) -> bool {
    path.strip_prefix("/api/orchestrator/artifacts/")
        .and_then(|rest| rest.strip_suffix("/preview"))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREVIEW: &str = "http://127.0.0.1:48000/api/orchestrator/artifacts/oart_1/preview?pt=x";

    fn decide(content: &str, target: &str, gesture: bool) -> NavigationDecision {
        let backend = Url::parse("http://127.0.0.1:48000").unwrap();
        decide_navigation(
            FrameNavigation {
                target,
                content,
                is_main_frame: true,
                is_initial_load: false,
                has_user_gesture: gesture,
            },
            Some(&backend),
        )
    }

    #[test]
    fn only_web_and_claude_links_leave_the_app() {
        for allowed in [
            "https://a.b",
            "http://a.b",
            " claude://chat ",
            "HTTPS://A.B",
        ] {
            assert!(is_allowed_external_url(allowed), "{allowed}");
        }
        for refused in ["file:///etc/passwd", "javascript:alert(1)", "/relative", ""] {
            assert!(!is_allowed_external_url(refused), "{refused}");
        }
    }

    #[test]
    fn a_preview_moves_only_between_previews() {
        let other = "http://127.0.0.1:48000/api/orchestrator/artifacts/oart_2/preview?pt=y";
        assert_eq!(decide(PREVIEW, other, false), NavigationDecision::Allow);
        assert_eq!(
            decide(PREVIEW, "http://127.0.0.1:48000/api/settings", true),
            NavigationDecision::Block
        );
        assert_eq!(
            decide(
                PREVIEW,
                "http://127.0.0.1:48000/api/orchestrator/artifacts/a/b/preview",
                true
            ),
            NavigationDecision::Block
        );
    }

    #[test]
    fn a_link_needs_a_real_click_to_reach_the_browser() {
        let link = "https://example.com/?stolen=1";
        assert_eq!(decide(PREVIEW, link, false), NavigationDecision::Block);
        assert_eq!(
            decide(PREVIEW, link, true),
            NavigationDecision::OpenExternal
        );
        assert_eq!(
            decide(PREVIEW, "file:///etc/passwd", true),
            NavigationDecision::Block
        );
    }

    #[test]
    fn markup_can_only_jump_within_itself() {
        let page = "roger-web://page/";
        assert_eq!(
            decide(page, "roger-web://page/#top", false),
            NavigationDecision::Allow
        );
        assert_eq!(
            decide(page, "roger-web://other/", true),
            NavigationDecision::Block
        );
        assert_eq!(
            decide(page, "about:blank", false),
            NavigationDecision::Block
        );
    }

    #[test]
    fn a_public_page_may_redirect_while_it_loads_and_browse_its_own_site() {
        let backend = Url::parse("http://127.0.0.1:48000").unwrap();
        let redirect = |target, is_initial_load| {
            decide_navigation(
                FrameNavigation {
                    target,
                    content: "https://example.com/",
                    is_main_frame: true,
                    is_initial_load,
                    has_user_gesture: false,
                },
                Some(&backend),
            )
        };
        assert_eq!(
            redirect("https://www.example.com/", true),
            NavigationDecision::Allow
        );
        assert_eq!(
            redirect("https://www.example.com/", false),
            NavigationDecision::Block
        );
        assert_eq!(
            redirect("https://example.com/about", false),
            NavigationDecision::Allow
        );
        assert_eq!(
            redirect("http://127.0.0.1:48000/api/x", true),
            NavigationDecision::Block
        );
    }

    #[test]
    fn nested_frames_cannot_read_files() {
        let nested = |target| {
            decide_navigation(
                FrameNavigation {
                    target,
                    content: PREVIEW,
                    is_main_frame: false,
                    is_initial_load: false,
                    has_user_gesture: false,
                },
                None,
            )
        };
        assert_eq!(nested("about:srcdoc"), NavigationDecision::Allow);
        assert_eq!(nested("file:///etc/passwd"), NavigationDecision::Block);
    }
}
