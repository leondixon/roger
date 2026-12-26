//! Backend paths that serve a file's bytes. Views load them as media, and `CopyImage` and
//! `SaveAttachment` take them as they are.

use super::with_query;

pub fn artifact_download_path(artifact_id: &str) -> String {
    route!("/api/orchestrator/artifacts/{}/download", artifact_id)
}

pub fn artifact_media_path(artifact_id: &str) -> String {
    route!("/api/orchestrator/artifacts/{}/media", artifact_id)
}

pub fn artifact_still_path(artifact_id: &str) -> String {
    route!("/api/orchestrator/artifacts/{}/still", artifact_id)
}

/// A picture in the thread's checkout.
pub fn task_image_path(task_id: &str, path: &str) -> String {
    with_query(
        &route!("/api/orchestrator/tasks/{}/image", task_id),
        &[("path", Some(path))],
    )
}

/// A file in the chat's workspace. `from` is the file whose relative link names it.
pub fn chat_file_path(chat_id: &str, path: &str, download: bool, from: Option<&str>) -> String {
    with_query(
        &route!("/api/chats/{}/files/raw", chat_id),
        &[
            ("path", Some(path)),
            ("download", download.then_some("1")),
            ("from", from),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths_are_escaped() {
        assert_eq!(
            task_image_path("a/b", "img/x y.png"),
            "/api/orchestrator/tasks/a%2Fb/image?path=img%2Fx%20y.png"
        );
        assert_eq!(
            chat_file_path("c", "a.png", true, Some("docs/b.md")),
            "/api/chats/c/files/raw?path=a.png&download=1&from=docs%2Fb.md"
        );
        assert_eq!(
            artifact_still_path("art_1"),
            "/api/orchestrator/artifacts/art_1/still"
        );
    }
}
