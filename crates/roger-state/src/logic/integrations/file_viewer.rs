use roger_protocol::OrchArtifact;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_TABLE_ROWS: usize = 2000;
pub const MAX_JSONL_RECORDS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CsvTable {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub is_truncated: bool,
}

fn read_records(content: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c != '"' {
                field.push(c);
            } else if chars.next_if_eq(&'"').is_some() {
                field.push('"');
            } else {
                in_quotes = false;
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delimiter {
            record.push(std::mem::take(&mut field));
        } else if matches!(c, '\r' | '\n') {
            if c == '\r' {
                chars.next_if_eq(&'\n');
            }
            record.push(std::mem::take(&mut field));
            let is_blank = record.len() == 1 && record[0].is_empty();
            let record = std::mem::take(&mut record);
            if !is_blank || records.is_empty() {
                records.push(record);
            }
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    while records
        .last()
        .is_some_and(|last| last.iter().all(String::is_empty))
    {
        records.pop();
    }
    records
}

pub fn parse_csv_table(content: &str, delimiter: char, max_rows: usize) -> CsvTable {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    if content.trim().is_empty() {
        return CsvTable::default();
    }
    let mut records = read_records(content, delimiter);
    if records.is_empty() {
        return CsvTable::default();
    }
    let columns = records.iter().map(Vec::len).max().unwrap_or(0);
    let mut rows = records.split_off(1);
    let mut headers = records.remove(0);
    headers.resize(columns, String::new());
    for (index, header) in headers.iter_mut().enumerate() {
        *header = match header.trim() {
            "" => format!("Column {}", index + 1),
            name => name.to_string(),
        };
    }
    let total_rows = rows.len();
    rows.truncate(max_rows);
    for row in &mut rows {
        row.resize(columns, String::new());
    }
    CsvTable {
        headers,
        rows,
        total_rows,
        is_truncated: total_rows > max_rows,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonlRecord {
    pub line: usize,
    pub raw: String,
    pub formatted: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JsonView {
    Document {
        formatted: String,
        summary: String,
        error: Option<String>,
    },
    Lines {
        records: Vec<JsonlRecord>,
        summary: String,
        is_valid: bool,
        is_truncated: bool,
    },
}

impl JsonView {
    pub fn parses(&self) -> bool {
        match self {
            Self::Document { error, .. } => error.is_none(),
            Self::Lines { records, .. } => records.iter().any(|record| record.error.is_none()),
        }
    }
}

pub fn json_extension_for_path(path: &str) -> Option<&'static str> {
    let lower = path.trim().to_ascii_lowercase();
    if lower.ends_with(".json") {
        Some("json")
    } else if lower.ends_with(".jsonc") {
        Some("jsonc")
    } else if lower.ends_with(".jsonl") {
        Some("jsonl")
    } else if lower.ends_with(".ndjson") {
        Some("ndjson")
    } else {
        None
    }
}

pub fn json_extension_for_language(language: &str) -> Option<&'static str> {
    match language.trim().to_ascii_lowercase().as_str() {
        "json" => Some("json"),
        "jsonc" => Some("jsonc"),
        "jsonl" => Some("jsonl"),
        "ndjson" => Some("ndjson"),
        _ => None,
    }
}

pub fn json_extension_for_content(content: &str) -> Option<&'static str> {
    let trimmed = content.strip_prefix('\u{feff}').unwrap_or(content).trim();
    if trimmed.is_empty() {
        return None;
    }
    let looks_json = (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'));
    if !looks_json {
        return None;
    }
    if serde_json::from_str::<Value>(trimmed).is_ok() {
        return Some("json");
    }
    let mut count = 0usize;
    for line in trimmed
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(MAX_JSONL_RECORDS)
    {
        let line_looks_json = (line.starts_with('{') && line.ends_with('}'))
            || (line.starts_with('[') && line.ends_with(']'));
        if !line_looks_json || serde_json::from_str::<Value>(line).is_err() {
            return None;
        }
        count += 1;
    }
    (count >= 2).then_some("jsonl")
}

pub fn json_extension_for_artifact(
    artifact: &OrchArtifact,
    content: Option<&str>,
) -> Option<&'static str> {
    if !matches!(artifact.kind.as_str(), "doc" | "spec" | "script") {
        return None;
    }
    artifact.metadata["language"]
        .as_str()
        .and_then(json_extension_for_language)
        .or_else(|| artifact.path.as_deref().and_then(json_extension_for_path))
        .or_else(|| json_extension_for_path(&artifact.title))
        .or_else(|| {
            content
                .or(artifact.content.as_deref())
                .and_then(json_extension_for_content)
        })
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '/' if chars.next_if_eq(&'/').is_some() => {
                while chars.next_if(|c| *c != '\n').is_some() {}
            }
            '/' if chars.next_if_eq(&'*').is_some() => {
                while let Some(c) = chars.next() {
                    if c == '*' && chars.next_if_eq(&'/').is_some() {
                        break;
                    }
                }
            }
            '}' | ']' => {
                let kept = out.trim_end();
                if let Some(kept) = kept.strip_suffix(',') {
                    out.truncate(kept.len());
                }
                out.push(c);
            }
            _ => {
                in_string = c == '"';
                out.push(c);
            }
        }
    }
    out
}

/// why: reindents rather than reserialising, so keys keep their order and numbers every digit.
fn indent_json(source: &str) -> String {
    let mut out = String::with_capacity(source.len() * 2);
    let mut depth = 0;
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut chars = source
        .chars()
        .scan((false, false), |(in_string, is_escaped), c| {
            let was_in_string = *in_string;
            if *is_escaped {
                *is_escaped = false;
            } else if c == '"' {
                *in_string = !*in_string;
            } else if c == '\\' {
                *is_escaped = true;
            }
            Some((c, was_in_string))
        })
        .filter(|(c, in_string)| *in_string || !c.is_ascii_whitespace())
        .peekable();
    while let Some((c, in_string)) = chars.next() {
        if in_string {
            out.push(c);
            continue;
        }
        match c {
            '{' | '[' => {
                out.push(c);
                if let Some((close, _)) = chars.next_if(|(next, _)| matches!(next, '}' | ']')) {
                    out.push(close);
                } else {
                    depth += 1;
                    new_line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                new_line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                new_line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            _ => out.push(c),
        }
    }
    out
}

fn counted(count: usize, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{count} {noun}")
}

fn summarize_json(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("Array · {}", counted(items.len(), "item", "items")),
        Value::Object(map) => format!("Object · {}", counted(map.len(), "key", "keys")),
        Value::Null => "null".to_string(),
        Value::Bool(_) => "boolean".to_string(),
        Value::Number(_) => "number".to_string(),
        Value::String(_) => "string".to_string(),
    }
}

fn parse_json_lines(content: &str) -> JsonView {
    let lines: Vec<(usize, &str)> = content
        .split('\n')
        .map(str::trim)
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
        .collect();
    let records: Vec<JsonlRecord> = lines
        .iter()
        .take(MAX_JSONL_RECORDS)
        .map(|(index, raw)| {
            let error = serde_json::from_str::<Value>(raw)
                .err()
                .map(|error| error.to_string());
            JsonlRecord {
                line: index + 1,
                raw: raw.to_string(),
                formatted: if error.is_none() {
                    indent_json(raw)
                } else {
                    raw.to_string()
                },
                error,
            }
        })
        .collect();
    let invalid = records.iter().filter(|r| r.error.is_some()).count();
    let mut summary = counted(lines.len(), "record", "records");
    if invalid > 0 {
        summary.push_str(&format!(" · {invalid} invalid"));
    }
    JsonView::Lines {
        is_valid: invalid == 0,
        is_truncated: lines.len() > records.len(),
        records,
        summary,
    }
}

pub fn parse_json_for_viewer(content: &str, extension: Option<&str>) -> JsonView {
    let is = |name: &str| extension.is_some_and(|ext| ext.eq_ignore_ascii_case(name));
    if is("jsonl") || is("ndjson") {
        return parse_json_lines(content);
    }
    let stripped = is("jsonc").then(|| strip_comments(content));
    let source = stripped.as_deref().unwrap_or(content);
    match serde_json::from_str::<Value>(source) {
        Ok(value) => JsonView::Document {
            formatted: indent_json(source),
            summary: summarize_json(&value),
            error: None,
        },
        Err(error) => JsonView::Document {
            formatted: content.to_string(),
            summary: "Invalid JSON".to_string(),
            error: Some(error.to_string()),
        },
    }
}

pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    // why: `{:.0}` rounds halves to even, and sizes on a half are common here.
    let scaled = |unit: f64| {
        let value = size / unit;
        if value < 10.0 {
            format!("{:.1}", (value * 10.0 + 0.5).floor() / 10.0)
        } else {
            format!("{}", (value + 0.5).floor())
        }
    };
    if size < KB {
        format!("{bytes} B")
    } else if size < KB * KB {
        format!("{} KB", scaled(KB))
    } else if size < KB * KB * KB {
        format!("{} MB", scaled(KB * KB))
    } else {
        format!("{:.2} GB", size / (KB * KB * KB))
    }
}

pub fn format_media_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return String::new();
    }
    let total = seconds as u64;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
