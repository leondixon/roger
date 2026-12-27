use super::markdown_text::{drop_code_fences, strip_activity_markers, strip_markdown};
use super::plan_card::PLAN_OTHER_OPTION_ID;
use super::text::{
    collapse_and_trim, ellipsize_at_word, find_ignore_ascii_case, heading_marker, is_space,
    list_marker_len, non_empty, normalize_newlines, paragraphs, squeeze_blank_lines,
    strip_prefix_ignore_ascii_case, trim, trim_start, utf16_len,
};
use roger_protocol::{OrchDecisionChatMessage, OrchDecisionOption};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

pub const ROOT_DECISION_CHAT_SCOPE: &str = "";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecisionOutcomeMode {
    Option,
    Custom,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionOutcome {
    pub mode: DecisionOutcomeMode,
    pub option_id: Option<String>,
    pub option_label: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionChatReply {
    pub body_markdown: String,
    pub outcome: Option<DecisionOutcome>,
    pub fallback_summary: String,
}

const SUMMARY_MAX: usize = 320;
const OUTCOME_SUMMARY_MAX: usize = 400;
const OUTCOME_OPEN: &str = "<decision-outcome>";
const OUTCOME_CLOSE: &str = "</decision-outcome>";

fn strip_line_markers(text: &str, marker_len: impl Fn(&str) -> usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        rest = &rest[marker_len(rest)..];
        let line_end = rest.find('\n').map_or(rest.len(), |at| at + 1);
        out.push_str(&rest[..line_end]);
        rest = &rest[line_end..];
    }
    out
}

fn strip_markdown_for_summary(markdown: &str) -> String {
    let text = drop_code_fences(markdown);
    let text = strip_line_markers(&text, |line| {
        heading_marker(line, 6).map_or(0, |(_, rest)| line.len() - trim_start(rest).len())
    });
    let text = strip_line_markers(&text, |line| match line.strip_prefix('>') {
        Some(rest) => {
            let space = rest.chars().next().filter(|c| is_space(*c));
            1 + space.map_or(0, char::len_utf8)
        }
        None => 0,
    });
    let text = strip_line_markers(&text, |line| list_marker_len(line).unwrap_or(0));
    collapse_and_trim(&strip_markdown(&text))
}

fn truncate_summary(text: &str, max: usize) -> String {
    let normalized = collapse_and_trim(text);
    if utf16_len(&normalized) <= max {
        return normalized;
    }
    ellipsize_at_word(&normalized, max - 1, max, &[',', ';', ':', '-', '·'])
}

fn derive_fallback_summary(body: &str) -> String {
    let body = normalize_newlines(body);
    let blocks: Vec<String> = paragraphs(&body)
        .map(strip_markdown_for_summary)
        .filter(|block| !block.is_empty())
        .collect();
    let Some(last) = blocks.last() else {
        return String::new();
    };
    let source = if (24..=360).contains(&utf16_len(last)) {
        last
    } else {
        &blocks[0]
    };
    truncate_summary(source, SUMMARY_MAX)
}

fn match_option<'a>(
    raw: Option<&str>,
    options: &'a [OrchDecisionOption],
) -> Option<&'a OrchDecisionOption> {
    let needle = non_empty(raw.map(trim))?;
    let lower = needle.to_lowercase();
    options
        .iter()
        .find(|o| o.id == needle)
        .or_else(|| options.iter().find(|o| o.id.to_lowercase() == lower))
        .or_else(|| {
            options
                .iter()
                .find(|o| trim(&o.label).to_lowercase() == lower)
        })
}

fn parse_outcome(inner: &str, options: &[OrchDecisionOption]) -> Option<DecisionOutcome> {
    let (start, end) = (inner.find('{')?, inner.rfind('}')?);
    let parsed: Value = serde_json::from_str(inner.get(start..=end)?).ok()?;
    let field = |name: &str| parsed.get(name).and_then(Value::as_str);

    let matched = match_option(field("option_id").or_else(|| field("optionId")), options);
    let raw_mode = field("mode").map(|mode| trim(mode).to_lowercase());
    let mode = match (raw_mode.as_deref(), matched) {
        (Some("custom"), _) => DecisionOutcomeMode::Custom,
        (Some("note"), _) => DecisionOutcomeMode::Note,
        (_, Some(_)) => DecisionOutcomeMode::Option,
        (_, None) => DecisionOutcomeMode::Custom,
    };
    let summary = non_empty(field("summary").map(trim))
        .or(matched.map(|option| option.label.as_str()))
        .unwrap_or_default();
    let summary = truncate_summary(summary, OUTCOME_SUMMARY_MAX);
    if summary.is_empty() && matched.is_none() {
        return None;
    }
    let chosen = matched.filter(|_| mode == DecisionOutcomeMode::Option);
    Some(DecisionOutcome {
        mode,
        option_id: chosen.map(|option| option.id.clone()),
        option_label: chosen.map(|option| option.label.clone()),
        summary,
    })
}

fn take_outcome_tags(text: &str) -> (String, Option<&str>) {
    let mut body = String::with_capacity(text.len());
    let mut last = None;
    let mut from = 0;
    while let Some(open) = find_ignore_ascii_case(text, OUTCOME_OPEN, from) {
        let inner = open + OUTCOME_OPEN.len();
        let Some(close) = find_ignore_ascii_case(text, OUTCOME_CLOSE, inner) else {
            break;
        };
        body.push_str(&text[from..open]);
        last = Some(trim(&text[inner..close]));
        from = close + OUTCOME_CLOSE.len();
    }
    body.push_str(&text[from..]);
    (body, last)
}

fn cut_partial_outcome(body: &mut String) {
    let tag = OUTCOME_OPEN.trim_end_matches('>');
    let mut from = 0;
    while let Some(open) = find_ignore_ascii_case(body, tag, from) {
        from = open + tag.len();
        if !body[from..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            body.truncate(open);
            break;
        }
    }
    let Some(open) = body.rfind('<') else {
        return;
    };
    let name = &body[open + 1..];
    let name = name.strip_prefix('/').unwrap_or(name);
    if !name.is_empty() && strip_prefix_ignore_ascii_case(&tag[1..], name).is_some() {
        body.truncate(open);
    }
}

pub fn streaming_body(raw: &str) -> &str {
    let tag = OUTCOME_OPEN.trim_end_matches('>').as_bytes();
    let cut = raw.match_indices('<').map(|(at, _)| at).find(|&at| {
        let rest = &raw.as_bytes()[at..];
        let shared = rest.len().min(tag.len());
        shared > 1 && rest[..shared].eq_ignore_ascii_case(&tag[..shared])
    });
    cut.map_or(raw, |at| raw[..at].trim_end())
}

/// why: has to be safe on a reply that is still streaming.
pub fn parse_decision_chat_reply(raw: &str, options: &[OrchDecisionOption]) -> DecisionChatReply {
    let cleaned = strip_activity_markers(raw);
    let (mut body, inner) = take_outcome_tags(&cleaned);
    cut_partial_outcome(&mut body);
    let body_markdown = squeeze_blank_lines(trim(&body));
    let outcome = inner.and_then(|inner| parse_outcome(inner, options));
    let fallback_summary = match &outcome {
        Some(outcome) if !outcome.summary.is_empty() => outcome.summary.clone(),
        _ => derive_fallback_summary(&body_markdown),
    };
    DecisionChatReply {
        body_markdown,
        outcome,
        fallback_summary,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyKind {
    Smart,
    Custom,
    Note,
}

#[derive(Debug, Clone, Copy)]
pub struct ApplyContext<'a> {
    pub options: &'a [OrchDecisionOption],
    pub current_option_id: Option<&'a str>,
    pub existing_note: &'a str,
    pub allow_custom: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedDecisionUpdate {
    pub option_id: String,
    pub custom_text: Option<String>,
    pub note: Option<String>,
    pub mode_used: DecisionOutcomeMode,
    pub feedback_label: String,
}

fn append_note(existing: &str, incoming: &str) -> String {
    let (base, next) = (trim(existing), trim(incoming));
    if base.is_empty() {
        next.to_string()
    } else if base.to_lowercase().contains(&next.to_lowercase()) {
        base.to_string()
    } else {
        format!("{base}\n{next}")
    }
}

fn custom_update(text: String, feedback: &str) -> AppliedDecisionUpdate {
    AppliedDecisionUpdate {
        option_id: PLAN_OTHER_OPTION_ID.to_string(),
        custom_text: Some(text),
        note: None,
        mode_used: DecisionOutcomeMode::Custom,
        feedback_label: feedback.to_string(),
    }
}

fn option_update(option: &OrchDecisionOption, text: &str) -> AppliedDecisionUpdate {
    let redundant = text.is_empty() || text.to_lowercase() == trim(&option.label).to_lowercase();
    let suffix = if redundant { "" } else { " with note" };
    AppliedDecisionUpdate {
        option_id: option.id.clone(),
        custom_text: None,
        note: (!redundant).then(|| text.to_string()),
        mode_used: DecisionOutcomeMode::Option,
        feedback_label: format!("Selected “{}”{suffix}", option.label),
    }
}

pub fn resolve_smart_apply_action(
    kind: ApplyKind,
    reply: &DecisionChatReply,
    edited_text: Option<&str>,
    context: ApplyContext<'_>,
) -> AppliedDecisionUpdate {
    let ApplyContext {
        options,
        current_option_id,
        existing_note,
        allow_custom,
    } = context;
    let outcome = reply.outcome.as_ref();
    let text = non_empty(edited_text.map(trim))
        .or_else(|| non_empty(outcome.map(|outcome| outcome.summary.as_str())))
        .unwrap_or(&reply.fallback_summary);
    let text = trim(text);
    let is_custom_answer = current_option_id == Some(PLAN_OTHER_OPTION_ID);
    let preset = options
        .iter()
        .find(|o| !is_custom_answer && current_option_id == Some(o.id.as_str()));

    let as_custom = || custom_update(text.to_string(), "Applied as custom direction");
    let as_note = || {
        if is_custom_answer && allow_custom {
            let merged = append_note(existing_note, text);
            return custom_update(merged, "Updated custom direction");
        }
        let target = preset
            .or_else(|| options.iter().find(|o| o.recommended))
            .or(options.first());
        AppliedDecisionUpdate {
            option_id: target
                .map_or(PLAN_OTHER_OPTION_ID, |o| o.id.as_str())
                .to_string(),
            custom_text: None,
            note: Some(append_note(existing_note, text)),
            mode_used: DecisionOutcomeMode::Note,
            feedback_label: "Applied to decision note".to_string(),
        }
    };

    match kind {
        ApplyKind::Custom if allow_custom => return as_custom(),
        ApplyKind::Custom | ApplyKind::Note => return as_note(),
        ApplyKind::Smart => {}
    }
    match outcome.map(|outcome| outcome.mode) {
        Some(DecisionOutcomeMode::Option) => {
            let id = outcome.and_then(|outcome| outcome.option_id.as_deref());
            if let Some(option) = options.iter().find(|o| Some(o.id.as_str()) == id) {
                return option_update(option, text);
            }
        }
        Some(DecisionOutcomeMode::Custom) if allow_custom => return as_custom(),
        Some(DecisionOutcomeMode::Note) => return as_note(),
        _ => {}
    }
    if preset.is_none() && allow_custom {
        as_custom()
    } else {
        as_note()
    }
}

pub fn group_decision_chat_messages_by_scope(
    messages: &[OrchDecisionChatMessage],
) -> HashMap<&str, Vec<&OrchDecisionChatMessage>> {
    let mut grouped: HashMap<&str, Vec<_>> = HashMap::new();
    for message in messages {
        grouped
            .entry(trim(&message.question_id))
            .or_default()
            .push(message);
    }
    grouped
}
