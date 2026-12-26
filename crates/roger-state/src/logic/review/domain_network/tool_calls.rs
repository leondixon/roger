use super::paths::normalize_repo_relative_path;
use crate::logic::review::text::{is_space, trim};
use roger_protocol::ToolCallRecord;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    Read,
    Edit,
    Exec,
}

impl ActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Exec => "exec",
        }
    }
}

const EDIT_WORDS: [&str; 14] = [
    "edit",
    "write",
    "create",
    "patch",
    "replace",
    "modify",
    "delete",
    "remove",
    "apply",
    "save",
    "update_file",
    "write_file",
    "edit_file",
    "multi_replace",
];
const EXEC_WORDS: [&str; 11] = [
    "bash",
    "shell",
    "command",
    "run_command",
    "exec",
    "terminal",
    "cargo",
    "bun",
    "npm",
    "pytest",
    "git",
];
const CREATE_WORDS: [&str; 6] = [
    "write_file",
    "write_to_file",
    "create_file",
    "create",
    "new_file",
    "add_file",
];
const PATH_KEYS: [&str; 13] = [
    "path",
    "Path",
    "file_path",
    "filePath",
    "TargetFile",
    "AbsolutePath",
    "DirectoryPath",
    "SearchPath",
    "files",
    "paths",
    "command",
    "CommandLine",
    "cmd",
];
const MAX_INPUT_DEPTH: usize = 3;
const MAX_INPUT_ITEMS: usize = 12;
const MAX_DIFF_LINES: usize = 40;
const MAX_PATHS_PER_TEXT: usize = 8;

fn mentions_any(call: &ToolCallRecord, words: &[&str]) -> bool {
    [&call.kind, &call.title].into_iter().any(|text| {
        text.to_lowercase()
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| words.contains(&word))
    })
}

pub fn classify_tool_call(call: &ToolCallRecord) -> ActionKind {
    let has_diff = call.diff.as_deref().is_some_and(|d| !trim(d).is_empty());
    if has_diff || mentions_any(call, &EDIT_WORDS) {
        ActionKind::Edit
    } else if mentions_any(call, &EXEC_WORDS) {
        ActionKind::Exec
    } else {
        ActionKind::Read
    }
}

pub fn is_file_creation(call: &ToolCallRecord) -> bool {
    call.diff
        .as_deref()
        .is_some_and(|d| d.contains("--- /dev/null") || d.contains("new file mode"))
        || mentions_any(call, &CREATE_WORDS)
}

fn collect_strings<'a>(input: &'a Value, depth: usize, out: &mut Vec<&'a str>) {
    if depth > MAX_INPUT_DEPTH {
        return;
    }
    match input {
        Value::String(text) => out.push(text),
        Value::Array(items) => {
            for item in items.iter().take(MAX_INPUT_ITEMS) {
                collect_strings(item, depth + 1, out);
            }
        }
        Value::Object(fields) => {
            for value in PATH_KEYS.iter().filter_map(|key| fields.get(*key)) {
                collect_strings(value, depth + 1, out);
            }
        }
        _ => {}
    }
}

fn diff_header_path(line: &str) -> Option<&str> {
    let path = match line.strip_prefix("diff --git a/") {
        Some(paths) => {
            let (old, new) = paths.split_once(is_space)?;
            new.strip_prefix("b/").filter(|_| !old.is_empty())?
        }
        None => line.strip_prefix("+++ b/")?,
    };
    (!path.is_empty()).then_some(trim(path))
}

fn has_short_extension(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        (1..=6).contains(&extension.len()) && extension.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Path-like tokens in free text: absolute paths, or relative ones with at least one slash.
fn path_tokens(text: &str) -> Vec<&str> {
    let is_segment = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    let is_absolute = |b: &u8| is_segment(b) || matches!(b, b'@' | b'/');
    let bytes = text.as_bytes();
    let run = |from: usize, accept: &dyn Fn(&u8) -> bool| {
        from + bytes[from..].iter().take_while(|b| accept(b)).count()
    };
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'/' {
            let end = run(at + 1, &is_absolute);
            if end > at + 1 {
                tokens.push(&text[at..end]);
            }
            at = end;
        } else if is_segment(&bytes[at]) {
            let first = run(at, &is_segment);
            let mut end = first;
            while bytes.get(end) == Some(&b'/') && bytes.get(end + 1).is_some_and(is_segment) {
                end = run(end + 1, &is_segment);
            }
            if end > first {
                tokens.push(&text[at..end]);
            }
            at = end;
        } else {
            at += 1;
        }
    }
    tokens
}

/// Repo-relative paths a tool call mentions in its input, title or diff headers.
pub fn extract_tool_call_paths(
    call: &ToolCallRecord,
    repo_path: Option<&str>,
    worktree_path: Option<&str>,
) -> Vec<String> {
    let mut texts = Vec::new();
    if let Some(input) = &call.input {
        collect_strings(input, 0, &mut texts);
    }
    texts.push(&call.title);
    if let Some(diff) = &call.diff {
        texts.extend(
            diff.split('\n')
                .take(MAX_DIFF_LINES)
                .filter_map(diff_header_path),
        );
    }

    let mut found: Vec<String> = Vec::new();
    let mut add = |path: String| {
        if !found.contains(&path) {
            found.push(path);
        }
    };
    for text in texts {
        let candidate = trim(text);
        if !candidate.contains(is_space) || candidate.starts_with('/') {
            let direct = normalize_repo_relative_path(candidate, repo_path, worktree_path)
                .filter(|path| path.contains('/') || has_short_extension(path));
            if let Some(path) = direct {
                add(path);
                continue;
            }
        }
        for token in path_tokens(text).into_iter().take(MAX_PATHS_PER_TEXT) {
            let relative = normalize_repo_relative_path(token, repo_path, worktree_path)
                .filter(|path| path.len() >= 2 && !path.starts_with("api/"));
            if let Some(path) = relative {
                add(path);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::test_support::{tool_call, tool_call_at};

    #[test]
    fn parses_reads_edits_and_diffs() {
        let card = "src/lib/components/orchestrator/Card.svelte";
        let edit = ToolCallRecord {
            diff: Some(format!("+++ b/{card}")),
            ..tool_call_at("edit_file", &format!("/Users/dev/roger/{card}"))
        };
        let paths = |call| extract_tool_call_paths(call, Some("/Users/dev/roger"), None);
        assert_eq!(classify_tool_call(&edit), ActionKind::Edit);
        assert_eq!(paths(&edit), [card]);

        let read = tool_call(
            "read_file",
            "read_file src/lib/stores/orchestrator.svelte.ts",
        );
        assert_eq!(classify_tool_call(&read), ActionKind::Read);
        assert_eq!(paths(&read), ["src/lib/stores/orchestrator.svelte.ts"]);
    }

    #[test]
    fn shell_calls_are_execs_and_new_files_are_creations() {
        assert_eq!(
            classify_tool_call(&tool_call("bash", "bun test")),
            ActionKind::Exec
        );
        assert!(is_file_creation(&tool_call(
            "write_file",
            "write_file a.rs"
        )));
        assert!(!is_file_creation(&tool_call("edit_file", "edit_file a.rs")));
    }

    #[test]
    fn free_text_yields_only_path_like_tokens() {
        assert_eq!(
            path_tokens("see src/a.ts, /tmp/x@2 and/ é/ü lib//b word"),
            ["src/a.ts", "/tmp/x@2", "//b"]
        );
    }
}
