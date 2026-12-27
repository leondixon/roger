use super::artifact_save::{file_extension, is_local_file_path};
use roger_protocol::OrchArtifact;

const VIDEO_EXTENSIONS: [&str; 6] = ["mp4", "m4v", "mov", "webm", "mkv", "ogv"];

pub fn is_local_video_path(path: &str) -> bool {
    is_local_file_path(path) && VIDEO_EXTENSIONS.contains(&file_extension(path).as_str())
}

/// why: agents publish recordings as `doc` or `image` too, so the file decides, not the kind.
pub fn is_video_artifact(artifact: &OrchArtifact) -> bool {
    inline_video_src(artifact).is_some()
        || artifact.path.as_deref().is_some_and(is_local_video_path)
}

pub fn inline_video_src(artifact: &OrchArtifact) -> Option<&str> {
    let content = artifact.content.as_deref()?.trim();
    content.starts_with("data:video/").then_some(content)
}
