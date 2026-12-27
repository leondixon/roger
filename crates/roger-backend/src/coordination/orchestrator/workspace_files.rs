use crate::workspace::markdown_files;
use base64::Engine;
use serde::Serialize;
use std::path::{Component, Path as FsPath, PathBuf};

pub(super) const MAX_FILE_READ_BYTES: usize = 512 * 1024;


pub(super) const MAX_PREVIEW_BYTES: u64 = 5 * 1024 * 1024;


pub(super) const MAX_IMAGE_READ_BYTES: u64 = 25 * 1024 * 1024;


pub(super) const MAX_ARTIFACT_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;


#[derive(Debug, Serialize)]
pub(crate) struct SafeReadFileResponse {
    pub(crate) path: String,
    pub(crate) display_path: String,
    pub(crate) content: String,
    pub(crate) truncated: bool,
}


pub(crate) enum SafeFileError {
    BadRequest(String),
    Forbidden(String),
    NotFound(String),
    Internal(String),
}


pub(super) fn resolve_safe_workspace_path(
    workspace: &FsPath,
    requested: &str,
) -> Result<(PathBuf, String), SafeFileError> {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return Err(SafeFileError::BadRequest("path is required".to_string()));
    }
    if trimmed.contains('\0') {
        return Err(SafeFileError::BadRequest("invalid path".to_string()));
    }
    let req_path = FsPath::new(trimmed);
    for comp in req_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SafeFileError::Forbidden(
                "Path traversal outside task workspace is not allowed".to_string(),
            ));
        }
    }

    let canon_root = std::fs::canonicalize(workspace)
        .map_err(|e| SafeFileError::Internal(format!("Workspace unavailable: {e}")))?;
    let candidate = if req_path.is_absolute() {
        req_path.to_path_buf()
    } else {
        canon_root.join(req_path)
    };
    let canon_target = std::fs::canonicalize(&candidate).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SafeFileError::NotFound(format!("File not found: {trimmed}"))
        } else {
            SafeFileError::Internal(format!("Failed to access file: {e}"))
        }
    })?;

    if !canon_target.starts_with(&canon_root) {
        return Err(SafeFileError::Forbidden(
            "Path escapes task workspace".to_string(),
        ));
    }
    let meta = std::fs::metadata(&canon_target)
        .map_err(|e| SafeFileError::Internal(format!("Failed to read file metadata: {e}")))?;
    if !meta.is_file() {
        return Err(SafeFileError::BadRequest(format!(
            "Not a regular file: {trimmed}"
        )));
    }
    let display_path = canon_target
        .strip_prefix(&canon_root)
        .unwrap_or(&canon_target)
        .to_string_lossy()
        .replace('\\', "/");
    Ok((canon_target, display_path))
}


pub(crate) fn read_safe_workspace_text(
    workspace: &FsPath,
    requested: &str,
) -> Result<SafeReadFileResponse, SafeFileError> {
    let (resolved, display_path) = resolve_safe_workspace_path(workspace, requested)?;
    read_text_file(&resolved, display_path)
}


pub(super) fn read_text_file(
    resolved: &FsPath,
    display_path: String,
) -> Result<SafeReadFileResponse, SafeFileError> {
    let bytes = std::fs::read(resolved)
        .map_err(|e| SafeFileError::Internal(format!("Failed to read file: {e}")))?;
    let truncated = bytes.len() > MAX_FILE_READ_BYTES;
    let slice = if truncated {
        &bytes[..MAX_FILE_READ_BYTES]
    } else {
        &bytes[..]
    };
    let content = String::from_utf8_lossy(slice).to_string();
    Ok(SafeReadFileResponse {
        path: display_path.clone(),
        display_path,
        content,
        truncated,
    })
}


pub(super) fn write_safe_workspace_text(
    workspace: &FsPath,
    requested: &str,
    content: &str,
) -> Result<String, SafeFileError> {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return Err(SafeFileError::BadRequest("path is required".to_string()));
    }
    if trimmed.contains('\0') {
        return Err(SafeFileError::BadRequest("invalid path".to_string()));
    }
    let req_path = FsPath::new(trimmed);
    for comp in req_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SafeFileError::Forbidden(
                "Path traversal outside task workspace is not allowed".to_string(),
            ));
        }
    }
    let canon_root = std::fs::canonicalize(workspace)
        .map_err(|e| SafeFileError::Internal(format!("Workspace unavailable: {e}")))?;
    let candidate = if req_path.is_absolute() {
        req_path.to_path_buf()
    } else {
        canon_root.join(req_path)
    };
    let canon_target = if candidate.exists() {
        let resolved = std::fs::canonicalize(&candidate)
            .map_err(|e| SafeFileError::Internal(format!("Failed to access file: {e}")))?;
        if !resolved.starts_with(&canon_root) {
            return Err(SafeFileError::Forbidden(
                "Path escapes task workspace".to_string(),
            ));
        }
        let meta = std::fs::metadata(&resolved)
            .map_err(|e| SafeFileError::Internal(format!("Failed to read file metadata: {e}")))?;
        if !meta.is_file() {
            return Err(SafeFileError::BadRequest(format!(
                "Not a regular file: {trimmed}"
            )));
        }
        resolved
    } else {
        let parent = candidate.parent().ok_or_else(|| {
            SafeFileError::BadRequest(format!("Invalid file path: {trimmed}"))
        })?;
        let canon_parent = std::fs::canonicalize(parent).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                SafeFileError::NotFound(format!("Parent directory not found: {trimmed}"))
            } else {
                SafeFileError::Internal(format!("Failed to access parent directory: {e}"))
            }
        })?;
        if !canon_parent.starts_with(&canon_root) {
            return Err(SafeFileError::Forbidden(
                "Path escapes task workspace".to_string(),
            ));
        }
        let file_name = candidate.file_name().ok_or_else(|| {
            SafeFileError::BadRequest(format!("Invalid file name: {trimmed}"))
        })?;
        canon_parent.join(file_name)
    };

    std::fs::write(&canon_target, content.as_bytes())
        .map_err(|e| SafeFileError::Internal(format!("Failed to write file: {e}")))?;
    let display_path = canon_target
        .strip_prefix(&canon_root)
        .unwrap_or(&canon_target)
        .to_string_lossy()
        .replace('\\', "/");
    Ok(display_path)
}


pub(super) fn image_content_type(path: &FsPath) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}


pub(super) fn media_content_type(path: &FsPath) -> Option<&'static str> {
    image_content_type(path).or_else(|| video_content_type(path))
}


pub(super) fn video_content_type(path: &FsPath) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        "ogv" => Some("video/ogg"),
        "mkv" => Some("video/x-matroska"),
        _ => None,
    }
}


/// A media file is the artifact itself; any inline content beside it is only a caption.
pub(super) fn is_media_artifact_path(path: &str) -> bool {
    let Some(ext) = FsPath::new(path.trim()).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "mp4" | "m4v" | "mov" | "webm" | "mkv" | "ogv"
            | "mp3" | "wav" | "m4a" | "pdf" | "zip"
    )
}


pub(super) fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let (meta, data) = url.strip_prefix("data:")?.split_once(',')?;
    if meta.ends_with(";base64") {
        let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(compact).ok()
    } else {
        Some(markdown_files::percent_decode(data).into_bytes())
    }
}

