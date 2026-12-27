use super::test_results::parse_test_results;
use super::text::{fold_accents, starts_with_ci, utf16_prefix};
use roger_protocol::OrchArtifact;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArtifactSaveSource {
    Data,
    Content,
    File,
    Link,
}

const MEDIA_EXTENSIONS: [&str; 16] = [
    "png", "jpg", "jpeg", "gif", "webp", "mp4", "m4v", "mov", "webm", "mkv", "ogv", "mp3", "wav",
    "m4a", "pdf", "zip",
];

const TEXT_EXTENSIONS: [&str; 27] = [
    "md", "markdown", "mdx", "txt", "html", "htm", "mmd", "sh", "bash", "zsh", "json", "yaml",
    "yml", "toml", "csv", "tsv", "diff", "patch", "svg", "xml", "py", "rs", "ts", "js", "css",
    "sql", "log",
];

/// why: these open in a viewer rather than run, so files written by agents are safe to hand to
/// the OS.
const OPENABLE_EXTENSIONS: [&str; 20] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "pdf", "mp4", "m4v", "mov", "webm", "mp3", "wav",
    "m4a", "md", "txt", "html", "htm", "json", "csv",
];

const MAX_SLUG_CHARS: usize = 80;

fn is_text_extension(extension: &str) -> bool {
    TEXT_EXTENSIONS.contains(&extension)
}

fn is_media_extension(extension: &str) -> bool {
    MEDIA_EXTENSIONS.contains(&extension)
}

fn kind_extension(kind: &str) -> &'static str {
    match kind {
        "spec" | "doc" | "review_guide" => "md",
        "design" | "mockup" => "html",
        "mermaid" => "mmd",
        "script" => "sh",
        "diff" => "diff",
        "image" => "png",
        "video" => "mp4",
        _ => "txt",
    }
}

fn data_url_extension(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        _ => return None,
    })
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte != b'%' {
            bytes.push(byte);
            rest = tail;
            continue;
        }
        let digit = |index: usize| char::from(*tail.get(index)?).to_digit(16);
        bytes.push((digit(0)? * 16 + digit(1)?) as u8);
        rest = &tail[2..];
    }
    String::from_utf8(bytes).ok()
}

fn has_url_scheme(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

pub fn normalize_local_file_path(path: &str) -> Option<Cow<'_, str>> {
    let trimmed = path.trim();
    if starts_with_ci(trimmed, "file://") {
        let rest = &trimmed["file://".len()..];
        let local = rest
            .strip_prefix("localhost")
            .filter(|rest| rest.starts_with('/'))
            .unwrap_or(rest);
        return local
            .starts_with('/')
            .then(|| percent_decode(local).map_or(Cow::Borrowed(local), Cow::Owned));
    }
    (!trimmed.is_empty() && !has_url_scheme(trimmed)).then_some(Cow::Borrowed(trimmed))
}

pub fn is_local_file_path(path: &str) -> bool {
    normalize_local_file_path(path).is_some()
}

fn basename(path: &str) -> String {
    normalize_local_file_path(path)
        .unwrap_or(Cow::Borrowed(path.trim()))
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or_default()
        .to_owned()
}

pub fn file_extension(path: &str) -> String {
    let name = basename(path);
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && !stem.ends_with('.')
                && !extension.is_empty()
                && extension.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            extension.to_ascii_lowercase()
        }
        _ => String::new(),
    }
}

pub fn slugify_title(title: &str) -> String {
    let mut slug = String::new();
    for c in fold_accents(title).to_lowercase().chars() {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = utf16_prefix(&slug, MAX_SLUG_CHARS).trim_matches('-');
    if slug.is_empty() {
        "artifact".into()
    } else {
        slug.into()
    }
}

fn trimmed(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default().trim()
}

/// why: must match the precedence of `api_artifact_download` in the backend.
pub fn artifact_save_source(artifact: &OrchArtifact) -> Option<ArtifactSaveSource> {
    let content = trimmed(&artifact.content);
    let path = trimmed(&artifact.path);
    let is_local_media = is_local_file_path(path) && is_media_extension(&file_extension(path));
    let from_path = (!path.is_empty()).then_some(ArtifactSaveSource::File);
    match artifact.kind.as_str() {
        "url" if is_local_media => Some(ArtifactSaveSource::File),
        "url" => (!path.is_empty() || !content.is_empty()).then_some(ArtifactSaveSource::Link),
        "image" | "video" if content.starts_with("data:") => Some(ArtifactSaveSource::Data),
        "image" | "video"
            if ["http://", "https://"]
                .iter()
                .any(|s| content.starts_with(s)) =>
        {
            None
        }
        "image" | "video" => from_path,
        _ if !content.is_empty() && !is_local_media => Some(ArtifactSaveSource::Content),
        _ => from_path,
    }
}

pub fn artifact_save_filename(artifact: &OrchArtifact) -> String {
    artifact_save_filename_with_text(artifact, None)
}

pub fn artifact_save_filename_with_text(
    artifact: &OrchArtifact,
    loaded_text: Option<&str>,
) -> String {
    let source = artifact_save_source(artifact);
    let path = artifact.path.as_deref().unwrap_or_default();
    let keeps_path_name = match source {
        Some(ArtifactSaveSource::File) => true,
        Some(ArtifactSaveSource::Content) => is_text_extension(&file_extension(path)),
        _ => false,
    };
    if keeps_path_name {
        return basename(path);
    }

    let title = artifact.title.trim();
    let title_extension = file_extension(title);
    let is_named_by_title =
        is_text_extension(&title_extension) || is_media_extension(&title_extension);
    let stem = match title.rsplit_once('.') {
        Some((stem, _)) if is_named_by_title => slugify_title(stem),
        _ => slugify_title(title),
    };
    let extension = match source {
        Some(ArtifactSaveSource::Data) => trimmed(&artifact.content)
            .strip_prefix("data:")
            .and_then(|rest| rest.split([';', ',']).next())
            .and_then(data_url_extension),
        Some(ArtifactSaveSource::Content) if is_text_extension(&title_extension) => {
            Some(title_extension.as_str())
        }
        _ if artifact.kind == "test_results" => {
            let body = artifact
                .content
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(loaded_text);
            Some(body.map_or("txt", |raw| parse_test_results(raw).save_extension()))
        }
        _ => None,
    };
    let extension = extension.unwrap_or_else(|| kind_extension(&artifact.kind));
    format!("{stem}.{extension}")
}

/// why: the clipboard decodes only PNG and JPEG.
pub fn can_copy_artifact_image(artifact: &OrchArtifact) -> bool {
    let extension = file_extension(&artifact_save_filename(artifact));
    artifact_save_source(artifact).is_some() && matches!(extension.as_str(), "png" | "jpg" | "jpeg")
}

pub fn can_open_artifact_file(path: &str) -> bool {
    OPENABLE_EXTENSIONS.contains(&file_extension(path).as_str())
}

pub const ACTION_FEEDBACK_MS: i64 = 1600;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "message", rename_all = "snake_case")]
pub enum ActionState {
    #[default]
    Idle,
    Busy,
    Done,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionFeedback {
    state: ActionState,
    reverts_at: Option<i64>,
}

impl ActionFeedback {
    pub fn state(&self) -> &ActionState {
        &self.state
    }

    pub fn reverts_at(&self) -> Option<i64> {
        self.reverts_at
    }

    /// why: false means the action is already running, so it must not start again.
    pub fn start(&mut self) -> bool {
        if self.state == ActionState::Busy {
            return false;
        }
        self.state = ActionState::Busy;
        self.reverts_at = None;
        true
    }

    pub fn finish(&mut self, outcome: ActionOutcome, now_ms: i64) {
        self.state = match outcome {
            ActionOutcome::Done => ActionState::Done,
            ActionOutcome::Cancelled => ActionState::Idle,
            ActionOutcome::Failed(message) => ActionState::Failed(message),
        };
        self.reverts_at = (self.state != ActionState::Idle).then_some(now_ms + ACTION_FEEDBACK_MS);
    }

    pub fn poll(&mut self, now_ms: i64) {
        if self.reverts_at.is_some_and(|at| now_ms >= at) {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::merge;
    use super::*;
    use serde_json::{json, Value};

    fn artifact(kind: &str, patch: Value) -> OrchArtifact {
        let mut value = json!({ "id": "a", "kind": kind, "title": "Login Flow: v2!" });
        merge(&mut value, patch);
        serde_json::from_value(value).unwrap()
    }

    fn filename(kind: &str, patch: Value) -> String {
        artifact_save_filename(&artifact(kind, patch))
    }

    fn source(kind: &str, patch: Value) -> Option<ArtifactSaveSource> {
        artifact_save_source(&artifact(kind, patch))
    }

    #[test]
    fn inline_content_is_named_from_its_title() {
        for (kind, content, expected) in [
            ("spec", "# x", "login-flow-v2.md"),
            ("doc", "x", "login-flow-v2.md"),
            ("mockup", "<p/>", "login-flow-v2.html"),
            ("mermaid", "flowchart TD", "login-flow-v2.mmd"),
            ("diff", "diff --git", "login-flow-v2.diff"),
            ("review_guide", "# x", "login-flow-v2.md"),
            (
                "test_results",
                r#"{"cases":[{"name":"a","status":"passed"}]}"#,
                "login-flow-v2.json",
            ),
            (
                "test_results",
                r#"<testsuite name="s"><testcase name="a"/></testsuite>"#,
                "login-flow-v2.xml",
            ),
            (
                "test_results",
                "running 1 test\ntest a ... ok\n",
                "login-flow-v2.txt",
            ),
            ("test_results", "plain unreadable text", "login-flow-v2.txt"),
        ] {
            assert_eq!(filename(kind, json!({ "content": content })), expected);
        }
    }

    #[test]
    fn a_file_keeps_its_own_name() {
        for (kind, path, expected) in [
            ("image", "shots/Home Screen.JPG", "Home Screen.JPG"),
            ("doc", "/tmp/recording.mp4", "recording.mp4"),
            ("doc", r"C:\work\Makefile", "Makefile"),
            ("mockup", "designs/landing.html", "landing.html"),
        ] {
            assert_eq!(filename(kind, json!({ "path": path })), expected);
        }
    }

    #[test]
    fn a_media_file_wins_over_its_caption() {
        let video = json!({ "path": "out/demo.mov", "content": "Screen recording" });
        assert_eq!(source("doc", video.clone()), Some(ArtifactSaveSource::File));
        assert_eq!(filename("doc", video), "demo.mov");
    }

    #[test]
    fn inline_text_does_not_take_the_extension_of_a_file_it_cites() {
        let spec = json!({ "path": "src/App.svelte", "content": "# Plan" });
        assert_eq!(filename("spec", spec), "login-flow-v2.md");
        let notes = json!({ "path": "docs/Plan.md", "content": "# Plan" });
        assert_eq!(filename("spec", notes), "Plan.md");
    }

    #[test]
    fn an_extension_in_the_title_is_kept() {
        let script = json!({ "title": "set-keys.sh", "content": "echo hi" });
        assert_eq!(filename("doc", script), "set-keys.sh");
    }

    #[test]
    fn a_data_url_names_its_own_type() {
        let image = json!({ "content": "data:image/jpeg;base64,aGk=" });
        assert_eq!(filename("image", image), "login-flow-v2.jpg");
        let odd = json!({ "content": "data:image/x-odd,aGk=" });
        assert_eq!(filename("image", odd), "login-flow-v2.png");
    }

    #[test]
    fn a_link_is_saved_as_text_even_without_a_usable_title() {
        let link = json!({ "title": "///", "path": "https://example.com" });
        assert_eq!(source("url", link.clone()), Some(ArtifactSaveSource::Link));
        assert_eq!(filename("url", link), "artifact.txt");
        let remote = json!({ "path": "https://example.com/clip.mp4" });
        assert_eq!(source("url", remote), Some(ArtifactSaveSource::Link));
    }

    #[test]
    fn local_videos_are_saved_as_files_whatever_their_kind() {
        let video = json!({
            "title": "Full-quality MP4 (1080p60)",
            "path": "/Users/dev/Library/Application Support/films/duck-bar/out/duck-bar.mp4"
        });
        assert_eq!(source("url", video.clone()), Some(ArtifactSaveSource::File));
        assert_eq!(filename("url", video), "duck-bar.mp4");

        let file_url = json!({ "path": "file:///Users/dev/Application%20Support/duck%20bar.mov" });
        assert_eq!(
            source("url", file_url.clone()),
            Some(ArtifactSaveSource::File)
        );
        assert_eq!(filename("url", file_url), "duck bar.mov");

        let inline = json!({ "content": "data:video/webm;base64,AAAA" });
        assert_eq!(
            source("video", inline.clone()),
            Some(ArtifactSaveSource::Data)
        );
        assert_eq!(filename("video", inline), "login-flow-v2.webm");
    }

    #[test]
    fn a_remote_image_or_an_empty_artifact_has_nothing_to_save() {
        assert_eq!(
            source("image", json!({ "content": "https://x.test/a.png" })),
            None
        );
        assert_eq!(source("diff", json!({})), None);
        assert_eq!(source("url", json!({ "path": " " })), None);
    }

    #[test]
    fn reads_local_paths_and_file_urls() {
        for (path, expected) in [
            (" /tmp/a.md ", Some("/tmp/a.md")),
            ("notes.md", Some("notes.md")),
            ("FILE://localhost/tmp/%C3%A9.md", Some("/tmp/é.md")),
            ("file:///tmp/100%.md", Some("/tmp/100%.md")),
            ("file://server/a.md", None),
            ("https://x.test/a.md", None),
            ("", None),
        ] {
            assert_eq!(
                normalize_local_file_path(path).as_deref(),
                expected,
                "{path}"
            );
        }
    }

    #[test]
    fn reads_file_extensions() {
        for (path, expected) in [
            ("a/B.TXT", "txt"),
            ("archive.tar.gz", "gz"),
            (".bashrc", ""),
            ("a..b", ""),
            ("dir.d/file", ""),
            ("a.b c", ""),
            ("é.md", "md"),
        ] {
            assert_eq!(file_extension(path), expected, "{path}");
        }
    }

    #[test]
    fn slugs_are_plain_and_short() {
        assert_eq!(slugify_title("Café — Déjà vu"), "cafe-deja-vu");
        assert_eq!(slugify_title("日本語 plan"), "日本語-plan");
        assert_eq!(slugify_title("?!"), "artifact");
        assert_eq!(slugify_title(&"x".repeat(200)).len(), 80);
        assert_eq!(slugify_title(&format!("{} b", "x".repeat(79))).len(), 79);
    }

    #[test]
    fn images_are_copied_only_in_formats_the_clipboard_decodes() {
        let image = |path: &str| artifact("image", json!({ "path": path }));
        assert!(can_copy_artifact_image(&image("a.png")));
        assert!(!can_copy_artifact_image(&image("a.webp")));
        assert!(!can_copy_artifact_image(&artifact("image", json!({}))));
    }

    #[test]
    fn never_offers_to_open_a_runnable_file() {
        assert!(can_open_artifact_file("/tmp/a.pdf"));
        assert!(!can_open_artifact_file("/tmp/a.command"));
        assert!(!can_open_artifact_file("/tmp/a.sh"));
    }

    #[test]
    fn a_finished_action_shows_done_for_a_moment() {
        let mut feedback = ActionFeedback::default();
        assert!(feedback.start());
        assert!(!feedback.start());
        feedback.finish(ActionOutcome::Done, 1000);
        assert_eq!(feedback.state(), &ActionState::Done);
        feedback.poll(1000 + ACTION_FEEDBACK_MS - 1);
        assert_eq!(feedback.state(), &ActionState::Done);
        feedback.poll(1000 + ACTION_FEEDBACK_MS);
        assert_eq!(feedback, ActionFeedback::default());
    }

    #[test]
    fn a_cancelled_action_returns_quietly_and_a_failed_one_says_why() {
        let mut feedback = ActionFeedback::default();
        feedback.start();
        feedback.finish(ActionOutcome::Cancelled, 0);
        assert_eq!(feedback, ActionFeedback::default());
        feedback.start();
        feedback.finish(ActionOutcome::Failed("disk full".into()), 0);
        assert_eq!(feedback.state(), &ActionState::Failed("disk full".into()));
        assert!(feedback.start());
        assert_eq!(feedback.reverts_at(), None);
    }
}
