use super::dates::parse_iso_ms;
use super::text::ends_with_ignore_case;
use roger_protocol::OrchArtifact;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTarget {
    pub task_id: Option<String>,
    pub path: String,
    pub line_start: Option<u32>,
    pub line_end: Option<u32>,
}

pub fn find_artifact_for_path<'a>(
    artifacts: &'a [OrchArtifact],
    file_path: &str,
    task_id: Option<&str>,
) -> Option<&'a OrchArtifact> {
    let is_at_path = |artifact: &&OrchArtifact| {
        let path = artifact.path.as_deref().filter(|path| !path.is_empty());
        path.is_some_and(|path| {
            file_path
                .strip_suffix(path)
                .is_some_and(|folder| folder.is_empty() || folder.ends_with('/'))
        })
    };
    artifacts
        .iter()
        .rev()
        .filter(|artifact| task_id.is_none_or(|id| artifact.task_id == id))
        .filter(is_at_path)
        .max_by_key(|artifact| (parse_iso_ms(&artifact.created_at), &artifact.created_at))
}

pub fn is_image_path(path: &str) -> bool {
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"]
        .iter()
        .any(|extension| ends_with_ignore_case(path, extension))
}

fn is_drive(text: &str) -> bool {
    matches!(text.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}

pub fn resolve_doc_relative_path(document_path: &str, target: &str) -> String {
    let target = target.trim();
    let is_on_drive = target.get(..2).is_some_and(is_drive) && target[2..].starts_with(['/', '\\']);
    if target.is_empty() || target.starts_with('/') || target.starts_with("~/") || is_on_drive {
        return target.to_string();
    }
    let document = document_path.replace('\\', "/");
    let is_absolute = document.starts_with('/');
    let mut segments: Vec<&str> = document.split('/').filter(|s| !s.is_empty()).collect();
    segments.pop();
    // why: `..` never climbs above `/` or a Windows drive root.
    let has_drive = !is_absolute && segments.first().is_some_and(|first| is_drive(first));
    let root = usize::from(has_drive);
    let target = target.replace('\\', "/");
    for part in target.split('/').filter(|p| !p.is_empty() && *p != ".") {
        let can_climb = segments.len() > root && segments.last() != Some(&"..");
        if part != ".." {
            segments.push(part);
        } else if can_climb {
            segments.pop();
        } else if !is_absolute && !has_drive {
            segments.push(part);
        }
    }
    let joined = segments.join("/");
    if is_absolute {
        format!("/{joined}")
    } else {
        joined
    }
}
