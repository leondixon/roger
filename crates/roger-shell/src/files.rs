//! Files that move between the user's disk and the backend.

use anyhow::{bail, Context, Result};
use roger_core::PickedFile;
use std::path::{Path, PathBuf};
use url::Url;

pub const MAX_PICKED_FILE_BYTES: u64 = 25 * 1024 * 1024;
// why: screen recordings outgrow the limit for attachments.
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ATTACHMENT_NAME: usize = 200;

/// The folder that holds Roger's settings files, which the Electron app and the backend share.
pub fn user_data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("ROGER_DATA_DIR").filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").context("HOME is not set, so there is no data folder")?;
    Ok(PathBuf::from(home).join("Library/Application Support/Clankers"))
}

pub fn describe_picked_file(path: &Path) -> Result<PickedFile> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .with_context(|| format!("{} has no file name", path.display()))?;
    let metadata =
        std::fs::metadata(path).with_context(|| format!("failed to read {}", path.display()))?;
    if !metadata.is_file() {
        bail!("\"{name}\" is not a file.");
    }
    if metadata.len() > MAX_PICKED_FILE_BYTES {
        bail!("File \"{name}\" exceeds the 25MB size limit.");
    }
    let mime = mime_for_path(path);
    Ok(PickedFile {
        path: path.to_string_lossy().into_owned(),
        name,
        mime: mime.to_string(),
        size: metadata.len(),
        is_image: mime.starts_with("image/"),
    })
}

/// Stores a pasted picture as a file, so that it can be attached like any other.
pub fn store_pasted_image(png: &[u8]) -> Result<PickedFile> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("roger-paste-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let path = dir.join("image.png");
    std::fs::write(&path, png).with_context(|| format!("failed to write {}", path.display()))?;
    describe_picked_file(&path)
}

fn mime_for_path(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref().unwrap_or_default() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "csv" => "text/csv",
        "ts" => "text/typescript",
        "js" => "text/javascript",
        "rs" => "text/x-rust",
        "py" => "text/x-python",
        "go" => "text/x-go",
        "html" => "text/html",
        "css" => "text/css",
        "yaml" | "yml" => "text/yaml",
        "toml" => "text/toml",
        "xml" => "application/xml",
        "sh" => "text/x-shellscript",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// A file on the backend that may be saved or copied, with everything but its identity stripped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendFile {
    pub url: Url,
    pub max_bytes: u64,
}

impl BackendFile {
    /// Accepts chat files, thread images, artifact files and attachments of this backend, and
    /// nothing else.
    pub fn resolve(raw: &str, backend: &Url) -> Result<Self> {
        Self::parse(raw.trim(), backend)
            .with_context(|| format!("{raw:?} is not a file the backend serves"))
    }

    fn parse(raw: &str, backend: &Url) -> Option<Self> {
        if raw.is_empty() || raw.contains('\\') || raw.starts_with("//") {
            return None;
        }
        let parsed = if raw.starts_with('/') {
            backend.join(raw).ok()?
        } else {
            Url::parse(raw).ok()?
        };
        if !crate::url_policy::is_same_origin(&parsed, backend) {
            return None;
        }
        let segments: Vec<&str> = parsed.path().split('/').skip(1).collect();
        let mut url = backend.clone();
        url.set_query(None);
        url.set_fragment(None);
        url.set_path(parsed.path());
        let mut max_bytes = MAX_PICKED_FILE_BYTES;
        let query = |name: &str| {
            parsed
                .query_pairs()
                .find_map(|(key, value)| (key == name).then_some(value))
                .filter(|value| !value.is_empty() && !value.contains('\0'))
        };
        match segments.as_slice() {
            ["api", "chats", chat, "files", "raw"] if !chat.is_empty() => {
                url.query_pairs_mut().append_pair("path", &query("path")?);
                if let Some(from) = query("from") {
                    url.query_pairs_mut().append_pair("from", &from);
                }
            }
            ["api", "orchestrator", "tasks", id, "image"] if is_plain_id(id) => {
                url.query_pairs_mut().append_pair("path", &query("path")?);
            }
            ["api", "orchestrator", "artifacts", id, "download" | "media" | "still"]
                if is_plain_id(id) =>
            {
                max_bytes = MAX_ARTIFACT_BYTES;
            }
            ["api", "attachments", name] if is_plain_name(&decode(name)) => {}
            _ => return None,
        }
        Some(Self { url, max_bytes })
    }

    fn fallback_name(&self) -> String {
        self.url
            .path_segments()
            .and_then(Iterator::last)
            .map(decode)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "attachment".to_string())
    }

    pub fn save_name(&self, requested: Option<&str>) -> String {
        let base = requested
            .unwrap_or_default()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        let printable: String = base.chars().filter(|c| !c.is_ascii_control()).collect();
        let name = printable.trim_start_matches('.').trim();
        if name.is_empty() {
            self.fallback_name()
        } else {
            name.to_string()
        }
    }

    pub async fn fetch(&self, token: Option<&str>) -> Result<Vec<u8>> {
        let client = reqwest::Client::builder()
            .read_timeout(std::time::Duration::from_secs(15))
            .build()?;
        let mut request = client.get(self.url.clone());
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let mut response = request
            .send()
            .await
            .context("failed to fetch the file from the backend")?;
        if !response.status().is_success() {
            bail!(
                "Failed to fetch attachment (HTTP {})",
                response.status().as_u16()
            );
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if (bytes.len() + chunk.len()) as u64 > self.max_bytes {
                bail!("Attachment exceeds maximum allowed size");
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

fn decode(segment: &str) -> String {
    // why: a query is the one place where the `url` crate decodes percent escapes for us.
    let query = format!("v={}", segment.replace('+', "%2B"));
    url::form_urlencoded::parse(query.as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

fn is_plain_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_ATTACHMENT_NAME
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains(['/', '\\'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(raw: &str) -> Result<BackendFile> {
        BackendFile::resolve(raw, &Url::parse("http://127.0.0.1:48000").unwrap())
    }

    #[test]
    fn known_routes_resolve_without_tokens_or_extra_parameters() {
        let cases = [
            (
                "/api/attachments/shot%201.png?token=secret",
                "http://127.0.0.1:48000/api/attachments/shot%201.png",
            ),
            (
                "http://127.0.0.1:48000/api/orchestrator/artifacts/oart_1/download?x=1",
                "http://127.0.0.1:48000/api/orchestrator/artifacts/oart_1/download",
            ),
            (
                "/api/chats/c1/files/raw?path=src%2Fa.rs&token=secret",
                "http://127.0.0.1:48000/api/chats/c1/files/raw?path=src%2Fa.rs",
            ),
            (
                "/api/chats/c1/files/raw?path=a.png&download=1&from=docs%2Fb.md",
                "http://127.0.0.1:48000/api/chats/c1/files/raw?path=a.png&from=docs%2Fb.md",
            ),
            (
                "/api/orchestrator/tasks/orch_1/image?path=img%2Fa.png&token=secret",
                "http://127.0.0.1:48000/api/orchestrator/tasks/orch_1/image?path=img%2Fa.png",
            ),
            (
                "/api/orchestrator/artifacts/art_1/still",
                "http://127.0.0.1:48000/api/orchestrator/artifacts/art_1/still",
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(resolve(raw).unwrap().url.as_str(), expected);
        }
    }

    #[test]
    fn other_hosts_routes_and_traversal_are_refused() {
        for raw in [
            "",
            "//evil.com/api/attachments/a.png",
            "https://evil.com/api/attachments/a.png",
            "http://127.0.0.1:48001/api/attachments/a.png",
            "/api/settings",
            "/api/attachments/",
            "/api/attachments/a%2Fb.png",
            "/api/attachments/%2E%2Ehidden",
            "/api/attachments/..%5Cx",
            "/api/chats/c1/files/raw",
            "/api/orchestrator/artifacts/a.b/download",
            "/api/orchestrator/artifacts/art_1/delete",
            "/api/orchestrator/tasks/orch_1/image",
            "/api/orchestrator/tasks/%2E%2E/image?path=a.png",
        ] {
            assert!(resolve(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn save_names_lose_folders_and_control_characters() {
        let file = resolve("/api/attachments/shot%201.png").unwrap();
        assert_eq!(file.save_name(Some("../../etc/.pass\nwd")), "passwd");
        assert_eq!(file.save_name(Some("C:\\x\\report.pdf")), "report.pdf");
        assert_eq!(file.save_name(Some("...")), "shot 1.png");
        assert_eq!(file.save_name(None), "shot 1.png");
    }

    #[test]
    fn picked_files_are_described_and_large_ones_refused() {
        let dir = std::env::temp_dir().join(format!("roger-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("Shot.PNG");
        std::fs::write(&small, b"abc").unwrap();
        let picked = describe_picked_file(&small).unwrap();
        assert_eq!((picked.mime.as_str(), picked.size), ("image/png", 3));
        assert!(picked.is_image);

        let large = dir.join("big.bin");
        let file = std::fs::File::create(&large).unwrap();
        file.set_len(MAX_PICKED_FILE_BYTES + 1).unwrap();
        assert!(describe_picked_file(&large)
            .unwrap_err()
            .to_string()
            .contains("25MB"));
        assert!(describe_picked_file(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
