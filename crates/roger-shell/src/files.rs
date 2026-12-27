use anyhow::{bail, Context, Result};
use roger_core::PickedFile;
use std::path::{Path, PathBuf};
use url::Url;

pub const MAX_PICKED_FILE_BYTES: u64 = 25 * 1024 * 1024;
// why: screen recordings outgrow the limit for attachments.
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ATTACHMENT_NAME: usize = 200;

/// why: the Electron app and the backend share this settings folder.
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

/// why: stored as a file so that a pasted picture attaches like any other.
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

pub fn dev_captures_dir() -> PathBuf {
    std::env::temp_dir().join("roger-dev-captures")
}

pub fn new_dev_capture_path(ext: &str) -> Result<PathBuf> {
    let dir = dev_captures_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create {}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    Ok(dir.join(format!("roger-capture-{}-{stamp}.{ext}", std::process::id())))
}

pub fn prune_dev_captures(max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dev_captures_dir()) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if now.duration_since(modified).is_ok_and(|age| age > max_age) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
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
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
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

/// why: everything but the file's identity is stripped before it is saved or copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendFile {
    pub url: Url,
    pub max_bytes: u64,
}

impl BackendFile {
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

    #[test]
    fn describe_picked_file_classifies_video_and_gif_mimes() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("roger-files-test-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let mp4 = dir.join("clip.mp4");
        let gif = dir.join("anim.gif");
        std::fs::write(&mp4, b"mp4").unwrap();
        std::fs::write(&gif, b"gif").unwrap();

        let mp4_info = describe_picked_file(&mp4).unwrap();
        assert_eq!(mp4_info.mime, "video/mp4");
        assert!(!mp4_info.is_image);

        let gif_info = describe_picked_file(&gif).unwrap();
        assert_eq!(gif_info.mime, "image/gif");
        assert!(gif_info.is_image);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_dev_capture_path_uses_dev_captures_dir() {
        let path = new_dev_capture_path("png").unwrap();
        assert_eq!(path.parent(), Some(dev_captures_dir().as_path()));
        assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some("png"));
        assert!(dev_captures_dir().is_dir());
    }
}
