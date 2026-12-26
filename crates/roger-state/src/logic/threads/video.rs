use super::artifact_save::{file_extension, is_local_file_path};
use roger_protocol::OrchArtifact;

const VIDEO_EXTENSIONS: [&str; 6] = ["mp4", "m4v", "mov", "webm", "mkv", "ogv"];

pub fn is_local_video_path(path: &str) -> bool {
    is_local_file_path(path) && VIDEO_EXTENSIONS.contains(&file_extension(path).as_str())
}

/// Decided by the file, not the kind: agents publish recordings as `doc` or `image` too.
pub fn is_video_artifact(artifact: &OrchArtifact) -> bool {
    inline_video_src(artifact).is_some()
        || artifact.path.as_deref().is_some_and(is_local_video_path)
}

/// None when the video is a file the backend has to stream.
pub fn inline_video_src(artifact: &OrchArtifact) -> Option<&str> {
    let content = artifact.content.as_deref()?.trim();
    content.starts_with("data:video/").then_some(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn artifact(kind: &str, path: Option<&str>, content: Option<&str>) -> OrchArtifact {
        serde_json::from_value(json!({
            "id": "a", "kind": kind, "path": path, "content": content
        }))
        .unwrap()
    }

    #[test]
    fn plays_any_artifact_backed_by_a_video_file() {
        for (kind, path) in [
            ("doc", "/tmp/walkthrough.mp4"),
            ("image", "shots/demo.WEBM"),
            ("doc", "demo.mov"),
            ("mockup", "demo.m4v"),
            ("video", "out/render.mp4"),
            (
                "url",
                "/Users/dev/Library/Application Support/films/out/duck-bar.mp4",
            ),
            ("url", "films/duck-bar/out/duck-bar.webm"),
            (
                "url",
                "file:///Users/dev/Library/Application%20Support/duck-bar.mov",
            ),
        ] {
            let artifact = artifact(kind, Some(path), Some("A caption"));
            assert!(is_video_artifact(&artifact), "{path}");
        }
    }

    #[test]
    fn leaves_links_and_other_files_alone() {
        for (kind, path) in [
            ("url", "https://x.test/a.mp4"),
            ("url", "http://x.test/a.webm"),
            ("url", "/tmp/notes.md"),
            ("doc", "notes.md"),
            ("image", "shot.png"),
        ] {
            assert!(
                !is_video_artifact(&artifact(kind, Some(path), None)),
                "{path}"
            );
        }
    }

    #[test]
    fn plays_inline_data_directly_and_streams_files() {
        let data = "data:video/mp4;base64,AAAA";
        let padded = format!("\n{data} ");
        let inline = artifact("image", None, Some(&padded));
        assert!(is_video_artifact(&inline));
        assert_eq!(inline_video_src(&inline), Some(data));
        let captioned = artifact("doc", Some("a.mp4"), Some("A caption"));
        assert_eq!(inline_video_src(&captioned), None);
        assert_eq!(
            inline_video_src(&artifact("url", Some("/tmp/a.mp4"), None)),
            None
        );
    }
}
