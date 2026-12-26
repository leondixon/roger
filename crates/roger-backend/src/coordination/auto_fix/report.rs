//! The wire format of a dev-mode error report, redaction, and the signature that groups repeats.

use crate::coordination::orchestrator::types::cap_text;
use ring::digest;
use serde::{Deserialize, Serialize};

const MAX_MESSAGE_CHARS: usize = 4_000;
const MAX_STACK_CHARS: usize = 8_000;
const MAX_LABEL_CHARS: usize = 300;
const MAX_URL_CHARS: usize = 1_000;
const MAX_LINE_CHARS: usize = 500;
const MAX_DISPLAYED: usize = 20;
const MAX_API_CALLS: usize = 20;
const MAX_CONSOLE_LINES: usize = 30;
const MAX_BACKEND_LOG_LINES: usize = 100;
const MAX_SIGNATURE_MESSAGE_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Js,
    Promise,
    Api,
    Media,
    Mermaid,
    Toast,
    Alert,
    BackendCrash,
    WindowCrash,
    AppPanic,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Js => "js",
            Self::Promise => "promise",
            Self::Api => "api",
            Self::Media => "media",
            Self::Mermaid => "mermaid",
            Self::Toast => "toast",
            Self::Alert => "alert",
            Self::BackendCrash => "backend_crash",
            Self::WindowCrash => "window_crash",
            Self::AppPanic => "app_panic",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiCall {
    pub method: String,
    pub path: String,
    pub status: Option<i64>,
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConsoleLine {
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ErrorReport {
    pub source: Source,
    pub message: String,
    pub stack: Option<String>,
    pub component: Option<String>,
    pub view: Option<String>,
    pub url: Option<String>,
    pub status: Option<i64>,
    pub task_id: Option<String>,
    pub artifact_id: Option<String>,
    pub artifact_kind: Option<String>,
    pub artifact_path: Option<String>,
    pub displayed_as: Option<Vec<String>>,
    pub api_calls: Option<Vec<ApiCall>>,
    pub console: Option<Vec<ConsoleLine>>,
    pub backend_log: Option<Vec<String>>,
    pub backend_stale: Option<bool>,
    pub screenshot_png_base64: Option<String>,
}

fn clean(value: &str, max_chars: usize) -> String {
    cap_text(&redact(value), max_chars)
}

fn clean_opt(value: &mut Option<String>, max_chars: usize) {
    *value = value
        .take()
        .map(|v| clean(&v, max_chars))
        .filter(|v| !v.is_empty());
}

fn keep_last<T>(list: &mut Option<Vec<T>>, max: usize) {
    if let Some(items) = list {
        items.drain(..items.len().saturating_sub(max));
    }
}

impl ErrorReport {
    /// Parse, redact and cap, so nothing downstream ever sees the raw capture.
    pub fn parse(body: &[u8]) -> Result<Self, String> {
        let mut report: Self =
            serde_json::from_slice(body).map_err(|e| format!("Invalid error report: {e}"))?;
        report.message = clean(&report.message, MAX_MESSAGE_CHARS);
        if report.message.is_empty() {
            return Err("Invalid error report: message is required".to_string());
        }
        clean_opt(&mut report.stack, MAX_STACK_CHARS);
        clean_opt(&mut report.component, MAX_LABEL_CHARS);
        clean_opt(&mut report.view, MAX_LABEL_CHARS);
        clean_opt(&mut report.url, MAX_URL_CHARS);
        clean_opt(&mut report.task_id, MAX_LABEL_CHARS);
        clean_opt(&mut report.artifact_id, MAX_LABEL_CHARS);
        clean_opt(&mut report.artifact_kind, MAX_LABEL_CHARS);
        clean_opt(&mut report.artifact_path, MAX_URL_CHARS);
        keep_last(&mut report.api_calls, MAX_API_CALLS);
        keep_last(&mut report.console, MAX_CONSOLE_LINES);
        keep_last(&mut report.backend_log, MAX_BACKEND_LOG_LINES);
        if let Some(shown) = &mut report.displayed_as {
            shown.truncate(MAX_DISPLAYED);
            shown.iter_mut().for_each(|s| *s = clean(s, MAX_URL_CHARS));
        }
        for call in report.api_calls.iter_mut().flatten() {
            call.method = clean(&call.method, 16);
            call.path = clean(&call.path, MAX_LINE_CHARS);
        }
        for line in report.console.iter_mut().flatten() {
            line.level = clean(&line.level, 16);
            line.message = clean(&line.message, MAX_LINE_CHARS);
        }
        for line in report.backend_log.iter_mut().flatten() {
            *line = clean(line, MAX_LINE_CHARS);
        }
        Ok(report)
    }

    /// Short stable hash shared by every report of the same underlying error.
    pub fn signature(&self) -> String {
        let key = if self.source == Source::Mermaid && is_diagram_syntax_error(&self.message) {
            "mermaid-syntax".to_string()
        } else {
            let message = cap_text(
                &normalise_message(&self.message),
                MAX_SIGNATURE_MESSAGE_CHARS,
            );
            match self.source {
                // Where a message was shown from says nothing about the error behind it.
                Source::Toast | Source::Alert => format!("shown\n{message}"),
                // Servers reuse generic texts, so the endpoint is what tells API failures apart.
                Source::Api => format!(
                    "api\n{message}\n{}",
                    normalise_message(self.url.as_deref().unwrap_or_default())
                ),
                source => format!(
                    "{}\n{message}\n{}\n{}",
                    source.as_str(),
                    self.stack
                        .as_deref()
                        .and_then(app_frame)
                        .unwrap_or_default(),
                    self.component.as_deref().unwrap_or_default()
                ),
            }
        };
        digest::digest(&digest::SHA256, key.as_bytes()).as_ref()[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

fn is_diagram_syntax_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "parse error",
        "syntax error",
        "lexical error",
        "no diagram type detected",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

struct Secret {
    marker: &'static str,
    /// Only match where a word starts, so "task-1" is not read as an `sk-` key.
    word_start: bool,
    min_len: usize,
    keep_marker: bool,
}

const fn secret(
    marker: &'static str,
    word_start: bool,
    min_len: usize,
    keep_marker: bool,
) -> Secret {
    Secret {
        marker,
        word_start,
        min_len,
        keep_marker,
    }
}

const SECRETS: &[Secret] = &[
    secret("token=", false, 1, true),
    secret("pt=", true, 1, true),
    secret("bearer ", true, 8, true),
    secret("xox", true, 8, false),
    secret("xapp-", true, 8, false),
    secret("lin_api_", false, 4, false),
    secret("lin_oauth_", false, 4, false),
    secret("sk-", true, 8, false),
    secret("ghp_", false, 8, false),
    secret("github_pat_", false, 8, false),
    secret("clks_", false, 4, false),
];

pub fn redact(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    let mut at = 0;
    while at < bytes.len() {
        let found = SECRETS.iter().find_map(|s| {
            if !lower.as_bytes()[at..].starts_with(s.marker.as_bytes())
                || (s.word_start && at > 0 && bytes[at - 1].is_ascii_alphanumeric())
            {
                return None;
            }
            let value_start = at + s.marker.len();
            let len = bytes[value_start..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || b"._~+/=-%".contains(b))
                .count();
            (len >= s.min_len).then_some((s, value_start, value_start + len))
        });
        match found {
            Some((s, value_start, end)) => {
                out.push_str(&input[copied..if s.keep_marker { value_start } else { at }]);
                out.push_str("[redacted]");
                copied = end;
                at = end;
            }
            None => at += 1,
        }
    }
    out.push_str(&input[copied..]);
    out
}

const ID_PREFIXES: &[&str] = &[
    "otask_", "oart_", "odec_", "oann_", "omsg_", "wrk_", "att-", "proj-", "chat-", "msg-",
];

const FILESYSTEM_ROOTS: &[&str] = &[
    "/Users/",
    "/home/",
    "/var/",
    "/tmp/",
    "/private/",
    "/opt/",
    "/usr/",
    "/Volumes/",
    "/Applications/",
    "/Library/",
];

/// Strip everything that differs between two occurrences of the same error.
pub fn normalise_message(message: &str) -> String {
    message
        // The data directory has a space in it, which would split its paths into two words.
        .replace("Application Support", "Application_Support")
        .split_whitespace()
        .map(normalise_word)
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalise_word(word: &str) -> String {
    let word = match word.find('?') {
        Some(at) if word[at..].contains('=') => &word[..at],
        _ => word,
    };
    let mut word = word.to_string();
    if let Some(scheme_end) = word.find("://") {
        let scheme_start = word[..scheme_end]
            .rfind(|c: char| !c.is_ascii_alphanumeric())
            .map_or(0, |i| i + 1);
        let host_start = scheme_end + 3;
        let path_start = word[host_start..]
            .find('/')
            .map_or(word.len(), |i| host_start + i);
        word.replace_range(scheme_start..path_start, "");
    }
    if let Some(at) = FILESYSTEM_ROOTS.iter().filter_map(|r| word.find(r)).min() {
        word.truncate(at);
        word.push_str("<path>");
    }
    replace_ids(&replace_uuids(&word))
}

fn is_uuid(candidate: &[u8]) -> bool {
    candidate.iter().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => *b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

fn replace_uuids(word: &str) -> String {
    let bytes = word.as_bytes();
    let mut out = String::with_capacity(word.len());
    let mut copied = 0;
    let mut at = 0;
    while at + 36 <= bytes.len() {
        if is_uuid(&bytes[at..at + 36]) {
            out.push_str(&word[copied..at]);
            out.push_str("<id>");
            at += 36;
            copied = at;
        } else {
            at += 1;
        }
    }
    out.push_str(&word[copied..]);
    out
}

fn replace_ids(word: &str) -> String {
    word.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .map(|piece| {
            let run = piece
                .trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'));
            let separator = &piece[run.len()..];
            let prefixed_id = ID_PREFIXES
                .iter()
                .any(|p| run.len() > p.len() && run.starts_with(p));
            let replaced = if prefixed_id {
                "<id>".to_string()
            } else {
                run.split_inclusive(['_', '-'])
                    .map(replace_numbers)
                    .collect()
            };
            format!("{replaced}{separator}")
        })
        .collect()
}

fn replace_numbers(segment: &str) -> String {
    let body = segment.trim_end_matches(['_', '-']);
    let joiner = &segment[body.len()..];
    let has_digit = body.bytes().any(|b| b.is_ascii_digit());
    let hex = body.len() >= 6 && body.bytes().all(|b| b.is_ascii_hexdigit());
    let token = body.len() >= 20 && body.bytes().all(|b| b.is_ascii_alphanumeric());
    if has_digit && (hex || token) {
        return format!("<n>{joiner}");
    }
    let mut out = String::with_capacity(segment.len());
    let mut in_number = false;
    for c in body.chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !in_number {
            out.push_str("<n>");
        }
        in_number = c.is_ascii_digit();
    }
    out.push_str(joiner);
    out
}

/// The first frame in our own code as `function path`, without origin, query, line or column.
fn app_frame(stack: &str) -> Option<String> {
    stack
        .lines()
        // Dependencies such as Svelte ship their own `src/` folders.
        .filter(|line| !line.contains("node_modules"))
        .find_map(|line| {
            let start = line
                .find("crates/")
                .or_else(|| line.find("/src/").map(|i| i + 1))?;
            let path = line[start..]
                .split(|c: char| matches!(c, '?' | ':' | ')' | '#') || c.is_whitespace())
                .next()?;
            let trimmed = line.trim();
            let function = match trimmed.strip_prefix("at ") {
                Some(rest) => rest.rsplit_once(" (").map(|(f, _)| f),
                None => trimmed.split_once('@').map(|(f, _)| f),
            }
            .unwrap_or_default()
            .trim_start_matches("async ")
            .trim_start_matches("new ");
            Some(format!("{function} {path}"))
        })
}
