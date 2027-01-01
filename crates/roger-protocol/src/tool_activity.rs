use crate::{OrchTaskStep, StepState, ToolCallRecord};
use serde_json::Value;

const MAX_INTENT_CHARS: usize = 72;
const MAX_FALLBACK_TITLE_CHARS: usize = 56;
const MAX_UNBROKEN_TOKEN_CHARS: usize = 32;
const MAX_BASENAME_CHARS: usize = 40;
const MAX_TERM_CHARS: usize = 40;
const MAX_PROGRAM_CHARS: usize = 24;
const MAX_TARGET_CHARS: usize = 28;

pub fn merge_tool_call_record(existing: &mut ToolCallRecord, incoming: ToolCallRecord) {
    if !incoming.title.trim().is_empty() && !incoming.title.trim().eq_ignore_ascii_case("tool call")
    {
        existing.title = incoming.title;
    }
    if !incoming.kind.trim().is_empty() {
        existing.kind = incoming.kind;
    }
    if !incoming.status.trim().is_empty() {
        existing.status = incoming.status;
    }
    if incoming.input.is_some() {
        existing.input = incoming.input;
    }
    if incoming.output.is_some() {
        existing.output = incoming.output;
    }
    if incoming.diff.is_some() {
        existing.diff = incoming.diff;
    }
}

pub fn upsert_tool_call_record(list: &mut Vec<ToolCallRecord>, incoming: ToolCallRecord) {
    if let Some(existing) = list.iter_mut().find(|tc| tc.id == incoming.id) {
        merge_tool_call_record(existing, incoming);
    } else {
        list.push(incoming);
    }
}

pub fn format_tool_activity(call: &ToolCallRecord) -> String {
    format_tool_activity_parts(&call.kind, &call.title, call.input.as_ref())
}

pub fn derive_live_task_breakdown(calls: &[ToolCallRecord]) -> Vec<OrchTaskStep> {
    let mut steps: Vec<OrchTaskStep> = Vec::new();
    for call in calls {
        if is_plan_meta_tool(call) {
            continue;
        }
        let Some(label) = high_level_step_label(call) else {
            continue;
        };
        let state = tool_call_step_state(&call.status);
        if let Some(last) = steps.last_mut() {
            if last.label.eq_ignore_ascii_case(&label) {
                last.state = combine_step_state(last.state, state);
                continue;
            }
        }
        let idx = steps.len() + 1;
        steps.push(OrchTaskStep {
            id: format!("live-{idx}"),
            label,
            state,
            started_at: None,
            finished_at: None,
            anchor_message_id: None,
        });
    }
    steps
}

pub fn format_tool_activity_parts(kind: &str, title: &str, input: Option<&Value>) -> String {
    if let Some(intent) = extract_explicit_intent(input) {
        return intent;
    }

    let kind_lc = kind.trim().to_ascii_lowercase();
    let mut title_clean = collapse_whitespace(title);
    if title_clean.eq_ignore_ascii_case("tool call") {
        title_clean.clear();
    }
    let title_lc = title_clean.to_ascii_lowercase();
    let command = extract_command_input(input);
    let query = extract_input_str(input, &["query", "Query", "search_query", "searchQuery"]);
    let url = extract_input_str(input, &["url", "Url", "URL", "uri"]);
    let pattern = extract_input_str(input, &["pattern", "Pattern", "regex"]);
    let path = extract_input_str(
        input,
        &[
            "Path",
            "path",
            "file_path",
            "filePath",
            "file",
            "absolute_path",
            "target_file",
            "TargetFile",
        ],
    );

    if title_lc.contains("browser_capture") || title_lc.contains("take_screenshot") {
        return "Capturing browser page…".to_string();
    }

    if kind_lc == "fetch"
        || title_lc.contains("webfetch")
        || title_lc.contains("web_fetch")
        || title_lc.contains("fetch_url")
        || title_lc.contains("read_url")
        || title_lc.contains("browser_")
        || title_lc.contains("http_get")
    {
        if let Some(host) = url
            .and_then(extract_url_host)
            .or_else(|| extract_url_host(&title_clean))
        {
            return format!("Fetching {host}…");
        }
        return "Fetching web page…".to_string();
    }

    if matches!(
        kind_lc.as_str(),
        "web_search" | "websearch" | "search_web"
    ) || is_web_search_title(&title_lc)
        || looks_like_web_search_query(&title_clean)
        || (kind_lc == "search"
            && (input_has_key(input, "domain")
                || query.is_some_and(looks_like_web_search_query)
                || title_clean.starts_with('"')))
    {
        return match query.filter(|q| !looks_like_web_search_query(q) && !looks_like_raw_execution(q)) {
            Some(q) => format!("Searching the web for {}…", quoted_term(q)),
            None => "Searching the web…".to_string(),
        };
    }

    if let Some(label) = known_tool_label(&title_lc) {
        return label.to_string();
    }

    if matches!(
        kind_lc.as_str(),
        "execute" | "shell" | "bash" | "terminal" | "command" | "run"
    ) || matches!(
        title_lc.as_str(),
        "run_command" | "bash" | "shell" | "terminal" | "execute" | "exec"
    ) || (kind_lc != "search" && looks_like_shell_command(&title_clean))
    {
        let cmd_text = command.as_deref().or_else(|| {
            looks_like_shell_command(&title_clean).then_some(title_clean.as_str())
        });
        if let Some(cmd) = cmd_text {
            return classify_command_intent(cmd);
        }
        if !title_clean.is_empty()
            && !is_generic_execute_title(&title_lc)
            && !looks_like_raw_execution(&title_clean)
            && title_clean.chars().count() <= MAX_INTENT_CHARS
        {
            return title_clean;
        }
        return "Running command…".to_string();
    }

    if kind_lc == "delete"
        || matches!(title_lc.as_str(), "delete" | "delete_file" | "remove_file")
        || title_lc.starts_with("delete ")
        || title_lc.starts_with("remove ")
    {
        return match extract_target_basename(path, &title_clean) {
            Some(name) => format!("Removing {name}…"),
            None => "Removing files…".to_string(),
        };
    }

    if kind_lc == "write"
        || matches!(
            title_lc.as_str(),
            "write" | "write_file" | "write_to_file" | "create_file"
        )
        || title_lc.starts_with("write ")
        || title_lc.starts_with("writing ")
        || title_lc.starts_with("create ")
    {
        return match extract_target_basename(path, &title_clean) {
            Some(name) => format!("Writing {name}…"),
            None => "Writing file…".to_string(),
        };
    }

    if matches!(kind_lc.as_str(), "edit" | "patch")
        || matches!(
            title_lc.as_str(),
            "edit"
                | "edit_file"
                | "replace_file_content"
                | "multi_replace_file_content"
                | "apply_patch"
                | "str_replace"
                | "str_replace_editor"
                | "notebookedit"
        )
        || title_lc.starts_with("edit ")
        || title_lc.starts_with("editing ")
        || title_lc.starts_with("patch ")
    {
        return match extract_target_basename(path, &title_clean) {
            Some(name) => format!("Editing {name}…"),
            None => "Editing file…".to_string(),
        };
    }

    if kind_lc == "read"
        || matches!(
            title_lc.as_str(),
            "read" | "read_file" | "view_file" | "open_file"
        )
        || title_lc.starts_with("read ")
        || title_lc.starts_with("reading ")
        || title_lc.starts_with("view ")
    {
        return match extract_target_basename(path, &title_clean) {
            Some(name) => format!("Reading {name}…"),
            None => "Reading file…".to_string(),
        };
    }

    if matches!(
        title_lc.as_str(),
        "glob" | "find_by_name" | "list_dir" | "list_directory" | "find_files" | "ls"
    ) {
        return match pattern {
            Some(p) => format!("Finding {}…", quoted_term(p)),
            None => "Finding files…".to_string(),
        };
    }

    if kind_lc == "search"
        || matches!(
            title_lc.as_str(),
            "grep" | "grep_search" | "search" | "code_search" | "search_files"
        )
    {
        return match pattern.or(query) {
            Some(term) => format!("Searching for {}…", quoted_term(term)),
            None => "Searching codebase…".to_string(),
        };
    }

    if kind_lc == "think" {
        return "Thinking…".to_string();
    }

    if let Some(label) = mcp_tool_label(&title_clean) {
        return label;
    }

    if let Some(name) = path.and_then(basename_from_token) {
        let tool = if title_clean.is_empty() || looks_like_raw_execution(&title_clean) {
            "Working on"
        } else {
            &title_clean
        };
        return truncate_chars(&format!("{tool} {name}"), MAX_INTENT_CHARS);
    }

    if title_clean.is_empty()
        || looks_like_raw_execution(&title_clean)
        || title_clean.chars().count() > MAX_FALLBACK_TITLE_CHARS
        || title_clean
            .split_whitespace()
            .any(|tok| tok.chars().count() > MAX_UNBROKEN_TOKEN_CHARS)
    {
        return "Working…".to_string();
    }

    title_clean
}

fn quoted_term(term: &str) -> String {
    format!("“{}”", truncate_chars(&collapse_whitespace(term), MAX_TERM_CHARS))
}

fn mcp_tool_label(title: &str) -> Option<String> {
    let (server, tool) = title.strip_prefix("mcp__")?.split_once("__")?;
    let words = tool.replace(['_', '-'], " ");
    Some(truncate_chars(
        &format!("{server}: {}…", collapse_whitespace(&words)),
        MAX_INTENT_CHARS,
    ))
}

fn extract_explicit_intent(input: Option<&Value>) -> Option<String> {
    let map = input?.as_object()?;
    for key in ["toolSummary", "tool_summary", "summary", "intent"] {
        if let Some(raw) = map.get(key).and_then(Value::as_str) {
            if let Some(cleaned) = clean_intent_phrase(raw, MAX_INTENT_CHARS) {
                return Some(cleaned);
            }
        }
    }
    if let Some(raw) = map.get("description").and_then(Value::as_str) {
        if !raw.contains('\n') && raw.trim().chars().count() <= 64 {
            if let Some(cleaned) = clean_intent_phrase(raw, MAX_INTENT_CHARS) {
                return Some(cleaned);
            }
        }
    }
    None
}

fn clean_intent_phrase(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = collapse_whitespace(raw);
    if collapsed.is_empty() || collapsed.chars().count() > 120 {
        return None;
    }
    if looks_like_web_search_query(&collapsed) || looks_like_raw_execution(&collapsed) {
        return None;
    }
    Some(truncate_chars(&collapsed, max_chars))
}

fn extract_input_str<'a>(input: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let map = input?.as_object()?;
    keys.iter()
        .find_map(|key| map.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_command_input(input: Option<&Value>) -> Option<String> {
    let map = input?.as_object()?;
    for key in [
        "command",
        "CommandLine",
        "cmd",
        "cmd_line",
        "script",
        "shell_command",
        "argv",
        "args",
    ] {
        let Some(val) = map.get(key) else {
            continue;
        };
        if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        } else if let Some(arr) = val.as_array() {
            let parts: Vec<&str> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
    }
    None
}

fn is_generic_execute_title(title_lc: &str) -> bool {
    matches!(
        title_lc,
        "run_command"
            | "bash"
            | "shell"
            | "terminal"
            | "execute"
            | "exec"
            | "command"
            | "run"
            | "run command"
            | "running command"
            | "running command…"
            | "shell command"
    )
}

fn input_has_key(input: Option<&Value>, key: &str) -> bool {
    input
        .and_then(Value::as_object)
        .is_some_and(|map| map.contains_key(key))
}

fn collapse_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

fn is_web_search_title(title_lc: &str) -> bool {
    [
        "search_web",
        "web_search",
        "websearch",
        "web search",
        "brave_search",
        "tavily",
        "perplexity",
        "google_search",
    ]
    .iter()
    .any(|needle| title_lc.contains(needle))
}

fn looks_like_web_search_query(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("site:")
        || lower.contains("filetype:")
        || lower.contains("inurl:")
        || lower.contains("intitle:")
        || lower.contains("http://")
        || lower.contains("https://")
    {
        return true;
    }
    text.contains(" OR ") || text.contains(" AND ")
}

fn looks_like_raw_execution(text: &str) -> bool {
    if text.starts_with('"')
        || text.starts_with('{')
        || text.starts_with('[')
        || text.starts_with('/')
        || text.starts_with("~/")
        || text.starts_with("./")
        || text.starts_with("mcp__")
    {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("site:")
        || text.contains("&&")
        || text.contains("||")
        || text.contains(" | ")
        || text.contains("$(")
        || text.contains(" --")
        || text.contains(" > ")
        || text.contains(" >> ")
        || text.contains("__")
    {
        return true;
    }
    text.split_whitespace().count() == 1 && text.contains('_')
}

fn looks_like_shell_command(text: &str) -> bool {
    let trimmed = text.trim_start_matches(['`', '"', '\'', '$']);
    let lower = trimmed.to_ascii_lowercase();
    let lower = lower.strip_prefix("run `").unwrap_or(&lower);
    if lower.contains("&&") || lower.contains("||") || lower.contains(" | ") || lower.contains("$(")
    {
        return true;
    }
    let first = lower
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\''));
    matches!(
        first,
        "cargo"
            | "rustc"
            | "git"
            | "npm"
            | "pnpm"
            | "bun"
            | "bunx"
            | "npx"
            | "yarn"
            | "rg"
            | "grep"
            | "ag"
            | "ack"
            | "find"
            | "fd"
            | "ls"
            | "tree"
            | "cat"
            | "head"
            | "tail"
            | "sed"
            | "awk"
            | "python"
            | "python3"
            | "pytest"
            | "node"
            | "bash"
            | "sh"
            | "zsh"
            | "mkdir"
            | "rm"
            | "cp"
            | "mv"
            | "chmod"
            | "curl"
            | "wget"
            | "echo"
            | "env"
            | "cd"
            | "pwd"
            | "wc"
            | "docker"
            | "kubectl"
            | "jq"
            | "sqlite3"
            | "which"
            | "make"
            | "cmake"
            | "go"
            | "vitest"
            | "jest"
            | "tsc"
            | "eslint"
            | "ruff"
            | "mypy"
            | "prettier"
    )
}

fn known_tool_label(title_lc: &str) -> Option<&'static str> {
    let entries: &[(&str, &str)] = &[
        ("toolsearch", "Looking up tools…"),
        ("linear_get", "Checking Linear…"),
        ("linear_list", "Checking Linear…"),
        ("linear_update", "Updating Linear…"),
        ("linear_comment", "Updating Linear…"),
        ("slack_channels", "Checking Slack…"),
        ("slack_history", "Checking Slack…"),
        ("slack_post", "Posting to Slack…"),
        ("task_request_decision", "Preparing decision…"),
        ("task_publish_artifact", "Publishing artifact…"),
        ("task_complete", "Finishing up…"),
        ("task_get_source", "Reading source thread…"),
        ("task_block", "Updating dependencies…"),
        ("status_get", "Checking status…"),
        ("task_spawn_subthreads", "Starting sub-threads…"),
        ("task_run_writers", "Starting writers…"),
        ("update_steps", "Updating plan…"),
        ("todowrite", "Updating plan…"),
        ("todo_write", "Updating plan…"),
        ("update_plan", "Updating plan…"),
        ("invoke_subagent", "Starting sub-agent…"),
        ("subagent", "Starting sub-agent…"),
        ("send_message", "Sending message…"),
    ];
    entries
        .iter()
        .find_map(|(needle, label)| title_lc.contains(needle).then_some(*label))
}

fn classify_command_intent(raw: &str) -> String {
    let unwrapped = unwrap_shell_wrapper(raw);
    let cleaned = unwrapped
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '(' | ')'));
    let segments = split_shell_segments(cleaned);
    if let Some(intent) = segments.iter().copied().find_map(classify_single_command) {
        return intent;
    }
    match segments.into_iter().find_map(program_name) {
        Some(program) => format!("Running {program}…"),
        None => "Running command…".to_string(),
    }
}

fn unwrap_shell_wrapper(raw: &str) -> String {
    let mut current = raw.trim().to_string();
    for _ in 0..3 {
        let trimmed = current
            .trim()
            .trim_matches(|c: char| matches!(c, '`' | '(' | ')'));
        let Some(inner) = strip_shell_c_prefix(trimmed) else {
            break;
        };
        current = inner;
    }
    current
}

fn strip_shell_c_prefix(cmd: &str) -> Option<String> {
    let mut rest = cmd.trim();
    loop {
        let (first, after) = split_first_token(rest)?;
        let bin = first
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '`'))
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(bin.as_str(), "env" | "sudo" | "command" | "nohup" | "time") {
            rest = after.trim_start();
            continue;
        }
        if first.contains('=') && !first.starts_with('-') {
            rest = after.trim_start();
            continue;
        }
        if matches!(bin.as_str(), "bash" | "sh" | "zsh" | "fish") {
            let mut flag_rest = after.trim_start();
            while let Some((flag, tail)) = split_first_token(flag_rest) {
                if flag == "-c" || flag == "-lc" || flag == "-ic" || flag == "-ec" {
                    let inner = tail.trim();
                    let unquoted = strip_matching_quotes(inner).trim();
                    if !unquoted.is_empty() {
                        return Some(unquoted.to_string());
                    }
                    return None;
                }
                if flag.starts_with('-') {
                    flag_rest = tail.trim_start();
                    continue;
                }
                return None;
            }
        }
        return None;
    }
}

fn split_first_token(input: &str) -> Option<(&str, &str)> {
    let trimmed = input.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.find(char::is_whitespace) {
        Some(idx) => Some((&trimmed[..idx], &trimmed[idx..])),
        None => Some((trimmed, "")),
    }
}

fn strip_matching_quotes(s: &str) -> &str {
    let bytes = s.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn program_name(segment: &str) -> Option<String> {
    let tokens: Vec<&str> = segment
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '(' | ')')))
        .filter(|t| !t.is_empty())
        .collect();
    let stripped = strip_command_prefixes(&tokens);
    let first = stripped.first()?;
    let name = first.rsplit('/').next()?;
    let is_plain = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.len() <= MAX_PROGRAM_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (is_plain && !matches!(name, "cd" | "export" | "set" | "true" | "pwd")).then(|| name.to_string())
}

fn split_shell_segments(cmd: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = cmd.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let two = bytes.get(i..i + 2);
        if matches!(two, Some(b"&&") | Some(b"||")) {
            let seg = cmd[start..i].trim();
            if !seg.is_empty() {
                parts.push(seg);
            }
            i += 2;
            start = i;
        } else if matches!(bytes[i], b';' | b'|' | b'\n') {
            let seg = cmd[start..i].trim();
            if !seg.is_empty() {
                parts.push(seg);
            }
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    let tail = cmd[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn strip_command_prefixes<'a, 'b>(tokens: &'a [&'b str]) -> &'a [&'b str] {
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        if matches!(tok, "env" | "sudo" | "command" | "nohup" | "time") {
            i += 1;
            continue;
        }
        if tok == "timeout" && i + 1 < tokens.len() {
            i += 2;
            continue;
        }
        if tok == "-u" && i + 1 < tokens.len() {
            i += 2;
            continue;
        }
        if tok.contains('=') && !tok.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    &tokens[i..]
}

fn classify_single_command(segment: &str) -> Option<String> {
    let raw_tokens: Vec<&str> = segment
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '(' | ')')))
        .filter(|t| !t.is_empty())
        .collect();
    let tokens = strip_command_prefixes(&raw_tokens);
    let bin = tokens.first()?.to_ascii_lowercase();
    let bin_name = bin.rsplit('/').next().unwrap_or(&bin);
    let sub = tokens.get(1).map(|s| s.to_ascii_lowercase());
    let sub2 = tokens.get(2).map(|s| s.to_ascii_lowercase());

    let target = extract_cargo_target(tokens);

    match (bin_name, sub.as_deref(), sub2.as_deref()) {
        ("cd", _, _) | ("export", _, _) | ("set", _, _) | ("true", _, _) | ("pwd", _, _) => None,
        ("cargo", Some("test" | "nextest"), _) => Some(match target {
            Some(t) => format!("Running tests ({t})…"),
            None => "Running tests…".to_string(),
        }),
        ("cargo", Some("clippy" | "fmt"), _) => Some(match target {
            Some(t) => format!("Running checks ({t})…"),
            None => "Running checks…".to_string(),
        }),
        ("cargo", Some("build" | "check" | "doc"), _) => Some(match target {
            Some(t) => format!("Building {t}…"),
            None => "Building project…".to_string(),
        }),
        ("cargo", Some("run"), _) => Some(match target {
            Some(t) => format!("Running {t}…"),
            None => "Running app…".to_string(),
        }),
        ("pytest" | "vitest" | "jest" | "mocha" | "rspec", _, _) => {
            Some(match extract_first_file_target(&tokens[1..]) {
                Some(t) => format!("Running tests ({t})…"),
                None => "Running tests…".to_string(),
            })
        }
        ("npm" | "pnpm" | "bun" | "yarn", Some("test"), _) => Some("Running tests…".to_string()),
        ("npm" | "pnpm" | "bun" | "yarn", Some("run"), Some("test")) => {
            Some("Running tests…".to_string())
        }
        ("npm" | "pnpm" | "bun" | "yarn", Some("build"), _) => Some("Building project…".to_string()),
        ("npm" | "pnpm" | "bun" | "yarn", Some("run"), Some("build")) => {
            Some("Building project…".to_string())
        }
        ("npm" | "pnpm" | "bun" | "yarn", Some("lint"), _) => Some("Running checks…".to_string()),
        ("npm" | "pnpm" | "bun" | "yarn", Some("run"), Some("lint" | "check" | "typecheck")) => {
            Some("Running checks…".to_string())
        }
        ("npm" | "pnpm" | "bun" | "yarn", Some("run"), Some(script)) => {
            clean_compact_target(script).map(|s| format!("Running {s}…"))
        }
        ("python" | "python3" | "node" | "bun" | "deno" | "bash" | "sh" | "zsh", _, _) => {
            extract_first_file_target(&tokens[1..]).map(|script| format!("Running {script}…"))
        }
        ("go", Some("test"), _) => Some("Running tests…".to_string()),
        ("go", Some("build" | "vet"), _) => Some("Building project…".to_string()),
        ("eslint" | "ruff" | "prettier" | "tsc" | "mypy" | "clippy-driver", _, _) => {
            Some("Running checks…".to_string())
        }
        ("make" | "cmake", _, _) => Some("Building project…".to_string()),
        ("git", Some("status"), _) => Some("Checking git status…".to_string()),
        ("git", Some("diff"), _) => Some("Viewing git diff…".to_string()),
        ("git", Some("log" | "show" | "blame"), _) => Some("Checking git history…".to_string()),
        ("git", Some("branch"), _) => Some("Checking git branches…".to_string()),
        ("git", Some("commit"), _) => Some("Committing changes…".to_string()),
        ("git", Some("push"), _) => Some("Pushing changes…".to_string()),
        ("git", Some("pull" | "fetch"), _) => Some("Fetching git updates…".to_string()),
        ("git", Some("checkout" | "switch" | "merge" | "rebase" | "stash" | "cherry-pick"), _) => {
            Some("Updating git branch…".to_string())
        }
        ("git", Some("grep"), _) => Some("Searching codebase…".to_string()),
        ("rg" | "grep" | "ag" | "ack", _, _) => Some("Searching codebase…".to_string()),
        ("ls" | "find" | "fd" | "tree", _, _) => Some("Listing files…".to_string()),
        ("cat" | "head" | "tail", _, _) => Some("Reading file…".to_string()),
        ("rm", _, _) => Some("Removing files…".to_string()),
        ("mkdir" | "cp" | "mv", _, _) => Some("Organizing files…".to_string()),
        ("curl" | "wget", _, _) => Some("Fetching data…".to_string()),
        ("run", Some("npm" | "pnpm" | "bun" | "yarn" | "cargo"), _) => {
            classify_single_command(&tokens[1..].join(" "))
        }
        _ => None,
    }
}

fn extract_cargo_target(tokens: &[&str]) -> Option<String> {
    let mut i = 1;
    while i < tokens.len() {
        let tok = tokens[i];
        if matches!(tok, "-p" | "--package" | "--test" | "--bin" | "--example") {
            if let Some(next) = tokens.get(i + 1) {
                if let Some(target) = clean_compact_target(next) {
                    return Some(target);
                }
            }
        }
        if let Some(val) = tok
            .strip_prefix("--package=")
            .or_else(|| tok.strip_prefix("--test="))
            .or_else(|| tok.strip_prefix("--bin="))
        {
            if let Some(target) = clean_compact_target(val) {
                return Some(target);
            }
        }
        i += 1;
    }
    None
}

fn extract_first_file_target(tokens: &[&str]) -> Option<String> {
    for tok in tokens {
        if tok.starts_with('-') {
            continue;
        }
        if let Some(name) = basename_from_token(tok) {
            return clean_compact_target(&name);
        }
    }
    None
}

fn clean_compact_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c: char| matches!(c, '`' | '"' | '\''));
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains(['=', '?', '&', '%', '$', ' '])
    {
        return None;
    }
    Some(truncate_chars(trimmed, MAX_TARGET_CHARS))
}

fn is_plan_meta_tool(call: &ToolCallRecord) -> bool {
    let title_lc = call.title.trim().to_ascii_lowercase();
    ["update_steps", "todowrite", "todo_write", "update_plan"]
        .iter()
        .any(|needle| title_lc.contains(needle))
}

fn tool_call_step_state(status: &str) -> StepState {
    match status.trim().to_ascii_lowercase().as_str() {
        "completed" | "complete" | "done" | "finished" | "ok" | "success" => StepState::Completed,
        "failed" | "error" => StepState::Failed,
        "cancelled" | "canceled" | "skipped" => StepState::Skipped,
        "pending" => StepState::Pending,
        _ => StepState::InProgress,
    }
}

fn combine_step_state(a: StepState, b: StepState) -> StepState {
    if a == StepState::InProgress || b == StepState::InProgress {
        StepState::InProgress
    } else if a == StepState::Failed || b == StepState::Failed {
        StepState::Failed
    } else if a == StepState::Completed || b == StepState::Completed {
        StepState::Completed
    } else if a == StepState::Pending || b == StepState::Pending {
        StepState::Pending
    } else {
        StepState::Skipped
    }
}

fn high_level_step_label(call: &ToolCallRecord) -> Option<String> {
    if let Some(intent) = extract_explicit_intent(call.input.as_ref()) {
        return Some(trim_trailing_ellipsis(&intent));
    }

    let kind_lc = call.kind.trim().to_ascii_lowercase();
    let title_lc = collapse_whitespace(&call.title).to_ascii_lowercase();

    if (matches!(kind_lc.as_str(), "read" | "search")
        || matches!(
            title_lc.as_str(),
            "read"
                | "read_file"
                | "view_file"
                | "open_file"
                | "glob"
                | "find_by_name"
                | "list_dir"
                | "list_directory"
                | "find_files"
                | "ls"
                | "grep"
                | "grep_search"
                | "search"
                | "code_search"
                | "search_files"
        )
        || title_lc.starts_with("read ")
        || title_lc.starts_with("reading ")
        || title_lc.starts_with("view "))
        && !is_web_search_title(&title_lc)
        && !looks_like_web_search_query(&call.title)
    {
        return Some("Exploring codebase".to_string());
    }

    if matches!(kind_lc.as_str(), "edit" | "patch" | "write" | "delete")
        || matches!(
            title_lc.as_str(),
            "edit"
                | "edit_file"
                | "replace_file_content"
                | "multi_replace_file_content"
                | "apply_patch"
                | "str_replace"
                | "str_replace_editor"
                | "notebookedit"
                | "write"
                | "write_file"
                | "write_to_file"
                | "create_file"
                | "delete"
                | "delete_file"
                | "remove_file"
        )
        || title_lc.starts_with("edit ")
        || title_lc.starts_with("editing ")
        || title_lc.starts_with("write ")
        || title_lc.starts_with("writing ")
        || title_lc.starts_with("create ")
        || title_lc.starts_with("delete ")
        || title_lc.starts_with("remove ")
    {
        return Some("Updating code".to_string());
    }

    let formatted = format_tool_activity(call);
    let clean = trim_trailing_ellipsis(&formatted);
    match clean.as_str() {
        "" | "Working" | "Thinking" => None,
        "Searching codebase" | "Listing files" | "Reading file" | "Finding files" => {
            Some("Exploring codebase".to_string())
        }
        "Editing file" | "Writing file" | "Removing files" | "Organizing files" => {
            Some("Updating code".to_string())
        }
        "Checking git status"
        | "Viewing git diff"
        | "Checking git history"
        | "Checking git branches" => Some("Checking git state".to_string()),
        _ if clean.starts_with("Reading ")
            || clean.starts_with("Searching for ")
            || clean.starts_with("Finding ") =>
        {
            Some("Exploring codebase".to_string())
        }
        _ if clean.starts_with("Editing ")
            || clean.starts_with("Writing ")
            || clean.starts_with("Removing ") =>
        {
            Some("Updating code".to_string())
        }
        _ => Some(clean),
    }
}

fn trim_trailing_ellipsis(text: &str) -> String {
    text.trim()
        .trim_end_matches('…')
        .trim_end_matches("...")
        .trim()
        .to_string()
}

fn extract_url_host(text: &str) -> Option<String> {
    for token in text.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '(' | ')' | ','));
        let after_scheme = trimmed
            .strip_prefix("https://")
            .or_else(|| trimmed.strip_prefix("http://"));
        if let Some(rest) = after_scheme {
            let host = rest
                .split(['/', '?', '#', ':'])
                .next()
                .unwrap_or("")
                .trim();
            if !host.is_empty() && host.contains('.') && host.chars().count() <= 48 {
                return Some(host.to_string());
            }
        }
    }
    None
}

fn extract_target_basename(path: Option<&str>, title: &str) -> Option<String> {
    if let Some(path) = path {
        if let Some(name) = basename_from_token(path) {
            return Some(name);
        }
    }
    for token in title.split_whitespace() {
        if let Some(name) = basename_from_token(token) {
            return Some(name);
        }
    }
    None
}

fn basename_from_token(token: &str) -> Option<String> {
    let trimmed =
        token.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '(' | ')' | ':' | ','));
    let cleaned = trimmed.split([':', '#']).next().unwrap_or(trimmed);
    if cleaned.contains("://") {
        return None;
    }
    let name = cleaned.rsplit('/').find(|part| !part.is_empty())?;
    let looks_like_file = name.contains('.')
        || matches!(
            name,
            "Makefile" | "Dockerfile" | "LICENSE" | "README" | "Cargo.toml"
        );
    if !looks_like_file
        || name.chars().count() > MAX_BASENAME_CHARS
        || name.contains(['=', '?', '&', '%', '$'])
    {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summarizes_web_search_queries_as_intent() {
        let truncated_query = ToolCallRecord {
            id: "tc-1".into(),
            title: "\"site:huggingface.co/datasets/daftAI2026/lowpoly-world-assets villager OR peasant OR character OR hu".into(),
            kind: "search".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&truncated_query), "Searching the web…");

        let bare_query = ToolCallRecord {
            id: "tc-2".into(),
            title: "\"site:docs.rs tokio select fairness OR cancellation\"".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&bare_query), "Searching the web…");

        let search_web_input = ToolCallRecord {
            id: "tc-3".into(),
            title: "search_web".into(),
            kind: "search".into(),
            input: Some(json!({ "query": "rust nextest workspaces" })),
            ..Default::default()
        };
        assert_eq!(
            format_tool_activity(&search_web_input),
            "Searching the web for “rust nextest workspaces”…"
        );
    }

    #[test]
    fn prefers_explicit_summary_and_hides_raw_shell_commands() {
        let with_summary = ToolCallRecord {
            id: "tc-1".into(),
            title: "run_command".into(),
            kind: "execute".into(),
            input: Some(json!({
                "CommandLine": "cargo nextest run --workspace",
                "toolSummary": "Unit test execution"
            })),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&with_summary), "Unit test execution");

        let with_description = ToolCallRecord {
            id: "tc-2".into(),
            title: "Bash".into(),
            kind: "execute".into(),
            input: Some(json!({
                "command": "rg -n foo crates/",
                "description": "Search for foo references"
            })),
            ..Default::default()
        };
        assert_eq!(
            format_tool_activity(&with_description),
            "Search for foo references"
        );

        let raw_test_cmd = ToolCallRecord {
            id: "tc-3".into(),
            title: "env -u GIT_EDITOR cargo nextest run --workspace".into(),
            kind: "execute".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&raw_test_cmd), "Running tests…");

        let raw_clippy_cmd = ToolCallRecord {
            id: "tc-4".into(),
            title: "cargo clippy --workspace --all-targets -- -D warnings".into(),
            kind: "execute".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&raw_clippy_cmd), "Running checks…");

        let raw_echo_cmd = ToolCallRecord {
            id: "tc-5".into(),
            title: "echo secret_value".into(),
            kind: "execute".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&raw_echo_cmd), "Running echo…");

        let raw_chained_cmd = ToolCallRecord {
            id: "tc-6".into(),
            title: "cd crates/roger-app && git status".into(),
            kind: "execute".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&raw_chained_cmd), "Checking git status…");
    }

    #[test]
    fn summarizes_file_fetch_and_unknown_tool_calls() {
        let read_call = ToolCallRecord {
            id: "tc-1".into(),
            title: "Read /Users/leon/repo/crates/roger-state/src/lib.rs".into(),
            kind: "read".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&read_call), "Reading lib.rs…");

        let edit_call = ToolCallRecord {
            id: "tc-2".into(),
            title: "edit_file".into(),
            kind: "edit".into(),
            input: Some(json!({ "Path": "/repo/src/main.rs" })),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&edit_call), "Editing main.rs…");

        let fetch_call = ToolCallRecord {
            id: "tc-3".into(),
            title: "https://docs.rs/tokio/latest/tokio/macro.select.html".into(),
            kind: "fetch".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&fetch_call), "Fetching docs.rs…");

        let unknown_raw = ToolCallRecord {
            id: "tc-4".into(),
            title: "Reading_very_long_unbroken_artifact_side_chat_working_tool_title_that_must_wrap_cleanly".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&unknown_raw), "Working…");

        let mcp_raw = ToolCallRecord {
            id: "tc-5".into(),
            title: "mcp__github__list_pull_requests".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&mcp_raw), "github: list pull requests…");

        let clean_phrase = ToolCallRecord {
            id: "tc-6".into(),
            title: "Checking billing quota".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&clean_phrase), "Checking billing quota");

        let raw_summary_rejected = ToolCallRecord {
            id: "tc-7".into(),
            title: "search_web".into(),
            input: Some(json!({ "summary": "site:example.com foo OR bar" })),
            ..Default::default()
        };
        assert_eq!(
            format_tool_activity(&raw_summary_rejected),
            "Searching the web…"
        );
    }

    #[test]
    fn names_the_target_of_common_calls_and_never_says_tool_call() {
        let cases = [
            ("search", "grep", json!({ "pattern": "fn tick" }), "Searching for “fn tick”…"),
            ("search", "Find", json!({ "pattern": "**/*.rs" }), "Searching for “**/*.rs”…"),
            ("", "Glob", json!({ "pattern": "**/*.rs" }), "Finding “**/*.rs”…"),
            ("execute", "Terminal", json!({ "command": "cd x && ./scripts/dev.sh --headless" }), "Running dev.sh…"),
            ("execute", "Terminal", json!({}), "Running command…"),
            ("", "Tool call", json!({ "file_path": "/repo/src/clock.rs" }), "Working on clock.rs"),
            ("", "Tool call", json!({}), "Working…"),
            ("", "", json!({}), "Working…"),
        ];
        for (kind, title, input, expected) in cases {
            assert_eq!(
                format_tool_activity_parts(kind, title, Some(&input)),
                expected,
                "{kind} {title} {input}"
            );
        }
        assert_eq!(format_tool_activity_parts("", "Tool call", None), "Working…");
    }

    #[test]
    fn unwraps_shell_wrappers_preserves_human_titles_and_extracts_targets() {
        let wrapped = ToolCallRecord {
            id: "tc-1".into(),
            title: "bash".into(),
            kind: "execute".into(),
            input: Some(json!({ "command": "/bin/zsh -lc \"cd web && cargo nextest run -p roger-app\"" })),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&wrapped), "Running tests (roger-app)…");

        let argv_cmd = ToolCallRecord {
            id: "tc-2".into(),
            title: "exec".into(),
            kind: "execute".into(),
            input: Some(json!({ "argv": ["python3", "scripts/seed.py", "--all"] })),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&argv_cmd), "Running seed.py…");

        let human_title = ToolCallRecord {
            id: "tc-3".into(),
            title: "Seed all AoE maps".into(),
            kind: "execute".into(),
            input: Some(json!({})),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&human_title), "Seed all AoE maps");

        let cargo_build_pkg = ToolCallRecord {
            id: "tc-4".into(),
            title: "cargo build -p roger-backend --bins".into(),
            kind: "execute".into(),
            ..Default::default()
        };
        assert_eq!(format_tool_activity(&cargo_build_pkg), "Building roger-backend…");
    }

    #[test]
    fn merges_sparse_tool_call_updates_and_derives_high_level_breakdown() {
        let mut calls = Vec::new();
        upsert_tool_call_record(
            &mut calls,
            ToolCallRecord {
                id: "c1".into(),
                title: "Read tool_activity.rs".into(),
                kind: "read".into(),
                status: "in_progress".into(),
                input: Some(json!({ "Path": "crates/roger-protocol/src/tool_activity.rs" })),
                ..Default::default()
            },
        );
        upsert_tool_call_record(
            &mut calls,
            ToolCallRecord {
                id: "c1".into(),
                title: "Tool call".into(),
                kind: String::new(),
                status: "completed".into(),
                ..Default::default()
            },
        );
        assert_eq!(calls[0].title, "Read tool_activity.rs");
        assert_eq!(calls[0].kind, "read");
        assert!(calls[0].input.is_some());
        assert_eq!(calls[0].status, "completed");

        upsert_tool_call_record(
            &mut calls,
            ToolCallRecord {
                id: "c2".into(),
                title: "grep".into(),
                kind: "search".into(),
                status: "completed".into(),
                input: Some(json!({ "pattern": "Running command" })),
                ..Default::default()
            },
        );
        upsert_tool_call_record(
            &mut calls,
            ToolCallRecord {
                id: "c3".into(),
                title: "edit_file".into(),
                kind: "edit".into(),
                status: "completed".into(),
                input: Some(json!({ "Path": "crates/roger-views/src/features/cards/progress.rs" })),
                ..Default::default()
            },
        );
        upsert_tool_call_record(
            &mut calls,
            ToolCallRecord {
                id: "c4".into(),
                title: "edit_file".into(),
                kind: "edit".into(),
                status: "completed".into(),
                input: Some(json!({ "Path": "crates/roger-views/src/features/cards/steps.rs" })),
                ..Default::default()
            },
        );
        upsert_tool_call_record(
            &mut calls,
            ToolCallRecord {
                id: "c5".into(),
                title: "run_command".into(),
                kind: "execute".into(),
                status: "in_progress".into(),
                input: Some(json!({ "CommandLine": "cargo nextest run -p roger-app" })),
                ..Default::default()
            },
        );

        let breakdown = derive_live_task_breakdown(&calls);
        let summary: Vec<(&str, StepState)> = breakdown
            .iter()
            .map(|s| (s.label.as_str(), s.state))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Exploring codebase", StepState::Completed),
                ("Updating code", StepState::Completed),
                ("Running tests (roger-app)", StepState::InProgress),
            ]
        );
    }
}
