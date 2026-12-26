use roger_protocol::{Project, ToolCallRecord};
use std::collections::HashSet;

/// Changes only when a project is added, removed or moved.
pub fn repo_index_project_set(projects: &[Project]) -> Vec<(&str, &str)> {
    let mut set: Vec<_> = projects
        .iter()
        .map(|project| (project.id.as_str(), project.path.as_str()))
        .collect();
    set.sort_unstable();
    set
}

/// Every pinned thread, plus the most recent others that fit in `limit`.
pub fn kept_task_detail_ids<'a>(
    recent: &'a [String],
    pinned: &HashSet<String>,
    limit: usize,
) -> Vec<&'a str> {
    let pinned_count = recent.iter().filter(|id| pinned.contains(*id)).count();
    let mut spare = limit.saturating_sub(pinned_count);
    recent
        .iter()
        .filter(|id| {
            if pinned.contains(*id) {
                return true;
            }
            let fits = spare > 0;
            spare = spare.saturating_sub(1);
            fits
        })
        .map(String::as_str)
        .collect()
}

/// why: outputs can hold megabytes of base64 screenshots, and no Orchestrator view of live work
/// reads them.
pub fn without_tool_output(tool_call: ToolCallRecord) -> ToolCallRecord {
    ToolCallRecord {
        output: None,
        ..tool_call
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn project(id: &str, path: &str, name: &str) -> Project {
        serde_json::from_value(json!({ "id": id, "path": path, "name": name })).unwrap()
    }

    #[test]
    fn the_project_set_ignores_order_and_names() {
        let before = [project("a", "/a", "A"), project("b", "/b", "B")];
        let renamed = [project("b", "/b", "New"), project("a", "/a", "A")];
        assert_eq!(
            repo_index_project_set(&before),
            repo_index_project_set(&renamed)
        );
        let moved = [project("a", "/c", "A"), project("b", "/b", "B")];
        assert_ne!(
            repo_index_project_set(&before),
            repo_index_project_set(&moved)
        );
    }

    #[test]
    fn pinned_threads_are_kept_and_use_up_the_limit() {
        let recent: Vec<String> = ["a", "b", "c", "d"].map(String::from).into();
        let kept = |pinned: &[&str], limit| {
            let pinned = pinned.iter().map(|id| id.to_string()).collect();
            kept_task_detail_ids(&recent, &pinned, limit)
        };
        assert_eq!(kept(&[], 2), ["a", "b"]);
        assert_eq!(kept(&["d"], 2), ["a", "d"]);
        assert_eq!(kept(&["b", "c", "d"], 2), ["b", "c", "d"]);
        assert_eq!(kept(&["gone"], 9), ["a", "b", "c", "d"]);
    }

    #[test]
    fn only_the_output_is_dropped() {
        let call = ToolCallRecord {
            id: "tc".into(),
            title: "Read".into(),
            input: Some(json!({ "path": "a" })),
            output: Some(json!("data:image/png;base64,AAAA")),
            ..Default::default()
        };
        let kept = without_tool_output(call.clone());
        assert_eq!(kept.output, None);
        assert_eq!((kept.title, kept.input), (call.title, call.input));
    }
}
