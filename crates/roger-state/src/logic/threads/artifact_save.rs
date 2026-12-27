use super::test_results::parse_test_results;
use super::text::{fold_accents, starts_with_ci, utf16_prefix};
use roger_protocol::OrchArtifact;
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
