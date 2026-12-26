use super::block::{fence_open, heading, is_list_item, list_end, scan_fence, slugify};
use super::inline::{plain_inline_text, protect_literals, strip_slot_markers, Slots};
use super::{regex, replace_all};
use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub id: String,
    pub level: u8,
    pub text: String,
}

fn strip_inline_syntax(raw: &str) -> String {
    static BREAK_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^[ \t]*(?:$|[-*+][ \t]|[0-9]{1,9}[.)][ \t]|#|>|\|)"));
    let mut slots = Slots::default();
    let text = protect_literals(&strip_slot_markers(raw), &mut slots);
    // Emphasis cannot span blocks, so each run of prose lines is reduced on its own.
    let mut parts: Vec<String> = Vec::new();
    for line in text.split('\n') {
        match parts.last_mut() {
            Some(part) if !BREAK_RE.is_match(line).unwrap_or(true) => {
                part.push('\n');
                part.push_str(line);
            }
            _ => parts.push(line.to_string()),
        }
    }
    let parts: Vec<_> = parts.iter().map(|p| plain_inline_text(p, &slots)).collect();
    parts.join("\n").trim().to_string()
}

/// Top-level headings with the same ids that [`super::parse`] gives them.
pub fn extract_headings(input: &str) -> Vec<Heading> {
    let normalized = input.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut used = HashMap::new();
    let mut headings = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if is_list_item(line) {
            i = list_end(&lines, i);
            continue;
        }
        if let Some(fence) = fence_open(line) {
            i = scan_fence(&lines, i, &fence).next;
            continue;
        }
        i += 1;
        let Some((level, content)) = heading(line.trim()) else {
            continue;
        };
        let text = strip_inline_syntax(content);
        if !text.is_empty() {
            headings.push(Heading {
                id: slugify(&text, &mut used),
                level,
                text,
            });
        }
    }
    headings
}

/// Strips inline syntax while leaving fenced code exactly as written.
pub fn strip_for_plain_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut parts = Vec::new();
    let mut prose_start = 0;
    let mut i = 0;
    let flush = |parts: &mut Vec<String>, from: usize, to: usize| {
        if to > from {
            parts.push(strip_inline_syntax(&lines[from..to].join("\n")));
        }
    };
    while i < lines.len() {
        let Some(fence) = fence_open(lines[i]) else {
            i += 1;
            continue;
        };
        flush(&mut parts, prose_start, i);
        let next = scan_fence(&lines, i, &fence).next;
        parts.push(lines[i..next].join("\n"));
        i = next;
        prose_start = next;
    }
    flush(&mut parts, prose_start, lines.len());
    parts.join("\n").trim().to_string()
}

/// Removes the `_[Thinking...]_` and `_[Using tool: …]_` markers agents write into their text.
pub fn strip_acp_activity_markers(raw: &str) -> String {
    static MARKERS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
        [
            regex(r"(?i)_{1,2}\[\s*thinking(?:\.\.\.|…)?\s*\]_{1,2}"),
            regex(r"(?i)_{1,2}\[\s*using tool:[\s\S]*?\]_{1,2}"),
            regex(r"(?i)_{1,2}\[\s*using tool:[^\n\]]*\]"),
            regex(r"(?i)_{1,2}\[\s*(?:thinking|using tool:)[^\n]*"),
        ]
    });
    let mut text = raw.replace("\r\n", "\n");
    if text.contains("_[") {
        for marker in MARKERS.iter() {
            text = replace_all(marker, &text, |_| String::new());
        }
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut after_blank = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(fence) = fence_open(line) {
            // Blank lines inside code are content, not leftovers from removed markers.
            let next = scan_fence(&lines, i, &fence).next;
            kept.extend(&lines[i..next]);
            i = next;
            after_blank = false;
            continue;
        }
        i += 1;
        let lower = line.trim().to_lowercase();
        let is_marker = lower.starts_with("[thinking...")
            || lower == "[thinking…]"
            || (lower.starts_with("[using tool:") && lower.ends_with(']'));
        if is_marker {
            continue;
        }
        if lower.is_empty() {
            if !after_blank && !kept.is_empty() {
                kept.push("");
            }
            after_blank = true;
        } else {
            after_blank = false;
            kept.push(line.trim_end());
        }
    }
    // The first line keeps its indentation: it decides how a list nests.
    let first = kept.iter().position(|l| !l.trim().is_empty()).unwrap_or(kept.len());
    kept[first..].join("\n").trim_end().to_string()
}
