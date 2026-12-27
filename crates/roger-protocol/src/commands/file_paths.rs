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

pub fn task_image_path(task_id: &str, path: &str) -> String {
    with_query(
        &route!("/api/orchestrator/tasks/{}/image", task_id),
        &[("path", Some(path))],
    )
}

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
