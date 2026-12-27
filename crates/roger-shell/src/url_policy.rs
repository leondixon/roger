use url::Url;

pub fn is_allowed_external_url(raw: &str) -> bool {
    Url::parse(raw.trim()).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "claude"))
}

pub(crate) fn is_same_origin(url: &Url, origin: &Url) -> bool {
    url.origin().is_tuple() && url.origin() == origin.origin()
}

#[derive(Debug, Clone, Copy)]
pub struct FrameNavigation<'a> {
    pub target: &'a str,
    pub content: &'a str,
    pub is_main_frame: bool,
    /// why: until the declared content arrives, a navigation may be a redirect on the way to it.
    pub is_initial_load: bool,
    pub has_user_gesture: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationDecision {
    Allow,
    OpenExternal,
    Block,
}

/// why: agent pages could leak data in an address, so only a user's click opens a link.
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
