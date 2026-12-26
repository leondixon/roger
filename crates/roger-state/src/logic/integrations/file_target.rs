use super::dates::parse_iso_ms;
use super::text::ends_with_ignore_case;
use roger_protocol::OrchArtifact;
use serde::{Deserialize, Serialize};

/// A workspace file opened read-only in the inspector.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTarget {
    /// Thread whose folder the path is read from; `None` reads from Roger's own chat.
    pub task_id: Option<String>,
    pub path: String,
    pub line_start: Option<u32>,
    pub line_end: Option<u32>,
}

/// The newest artifact at `file_path`, which may be relative to the thread's folder or absolute.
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

/// Resolves a link or image found inside a document against that document's folder.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(id: &str, task_id: &str, path: &str, created_at: &str) -> OrchArtifact {
        OrchArtifact {
            id: id.to_string(),
            task_id: task_id.to_string(),
            path: Some(path.to_string()),
            created_at: created_at.to_string(),
            ..OrchArtifact::default()
        }
    }

    fn artifacts() -> [OrchArtifact; 3] {
        [
            artifact("old", "otask_1", "docs/plan.md", "2026-01-01T00:00:00Z"),
            artifact("new", "otask_1", "docs/plan.md", "2026-02-01T00:00:00Z"),
            artifact("other", "otask_2", "notes.md", "2026-03-01T00:00:00Z"),
        ]
    }

    fn find(path: &str, task_id: Option<&str>) -> Option<String> {
        find_artifact_for_path(&artifacts(), path, task_id).map(|artifact| artifact.id.clone())
    }

    #[test]
    fn targets_match_on_thread_path_and_lines() {
        let target = FileTarget {
            task_id: Some("otask_1".to_string()),
            path: "src/a.ts".to_string(),
            line_start: Some(3),
            line_end: None,
        };
        let changed = |change: fn(&mut FileTarget)| {
            let mut other = target.clone();
            change(&mut other);
            other
        };
        assert_eq!(changed(|_| {}), target);
        assert_ne!(changed(|t| t.task_id = None), target);
        assert_ne!(changed(|t| t.path = "src/b.ts".to_string()), target);
        assert_ne!(changed(|t| t.line_start = Some(4)), target);
        assert_ne!(changed(|t| t.line_end = Some(9)), target);
    }

    #[test]
    fn the_newest_artifact_at_a_path_is_found() {
        assert_eq!(
            find("docs/plan.md", Some("otask_1")).as_deref(),
            Some("new")
        );
        assert_eq!(find("/tmp/wt/docs/plan.md", None).as_deref(), Some("new"));
    }

    #[test]
    fn a_link_keeps_to_its_own_thread() {
        assert_eq!(find("notes.md", Some("otask_1")), None);
        assert_eq!(find("notes.md", None).as_deref(), Some("other"));
    }

    #[test]
    fn part_of_a_file_name_does_not_match() {
        assert_eq!(find("release-notes.md", None), None);
    }

    #[test]
    fn links_resolve_against_the_documents_folder() {
        let resolve = resolve_doc_relative_path;
        assert_eq!(resolve("docs/plan.md", "./other.md"), "docs/other.md");
        assert_eq!(resolve("docs/plan.md", "../README.md"), "README.md");
        assert_eq!(resolve("/a/b/c.md", "../../../d.md"), "/d.md");
        assert_eq!(resolve("docs/plan.md", "../../x.md"), "../x.md");
        assert_eq!(resolve("C:\\docs\\plan.md", "..\\..\\x.md"), "C:/x.md");
    }

    #[test]
    fn absolute_links_are_left_alone() {
        for path in ["/etc/x.md", "~/x.md", "C:\\x.md", ""] {
            assert_eq!(resolve_doc_relative_path("docs/plan.md", path), path);
        }
    }

    #[test]
    fn recognises_images() {
        assert!(is_image_path("shots/a.PNG"));
        assert!(!is_image_path("a.ts"));
        assert!(!is_image_path("é"));
    }
}
