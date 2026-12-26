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

/// Scope of messages about the whole decision rather than one of its questions.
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

/// Removes what `marker_len` matches at the start of each line.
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

/// Text without its outcome tags, and the content of the last one.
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

/// Drops an outcome tag that is still streaming in, down to its first letter.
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

/// Splits an advisor reply into what to show and the outcome it proposes. Safe on a reply that is
/// still streaming.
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

/// How applying an advisor reply changes the decision's answer.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Vec<OrchDecisionOption> {
        let option = |id: &str, label: &str, recommended| OrchDecisionOption {
            id: id.to_string(),
            label: label.to_string(),
            description: None,
            recommended,
        };
        vec![
            option("keep_alarms", "Keep AWS alarms on existing topic", true),
            option("skip_alarms", "Skip AWS alarms", false),
        ]
    }

    fn parse(raw: &str) -> DecisionChatReply {
        parse_decision_chat_reply(raw, &options())
    }

    fn outcome(
        mode: DecisionOutcomeMode,
        option: Option<(&str, &str)>,
        summary: &str,
    ) -> Option<DecisionOutcome> {
        Some(DecisionOutcome {
            mode,
            option_id: option.map(|(id, _)| id.to_string()),
            option_label: option.map(|(_, label)| label.to_string()),
            summary: summary.to_string(),
        })
    }

    #[test]
    fn extracts_an_option_outcome_and_strips_its_tag() {
        let parsed = parse(
            "Checked `infra/alerts.ts`: no Slack subscriber is attached yet.\n\n<decision-outcome>\n{\"mode\":\"option\",\"option_id\":\"keep_alarms\",\"summary\":\"Keep alarms but drop the 14d warning to reduce noise.\"}\n</decision-outcome>",
        );
        assert_eq!(
            parsed.body_markdown,
            "Checked `infra/alerts.ts`: no Slack subscriber is attached yet."
        );
        assert_eq!(
            parsed.outcome,
            outcome(
                DecisionOutcomeMode::Option,
                Some(("keep_alarms", "Keep AWS alarms on existing topic")),
                "Keep alarms but drop the 14d warning to reduce noise."
            )
        );
    }

    #[test]
    fn reads_fenced_json_and_uses_the_last_tag() {
        let parsed = parse(
            "First thought.\n<decision-outcome>{\"mode\":\"option\",\"option_id\":\"skip_alarms\",\"summary\":\"Skip it.\"}</decision-outcome>\nActually, after checking retries:\n<decision-outcome>\n```json\n{\"mode\":\"custom\",\"summary\":\"Keep only 401 and rotation alarms.\"}\n```\n</decision-outcome>",
        );
        assert!(!parsed.body_markdown.contains("<decision-outcome>"));
        assert_eq!(
            parsed.outcome,
            outcome(
                DecisionOutcomeMode::Custom,
                None,
                "Keep only 401 and rotation alarms."
            )
        );
    }

    #[test]
    fn hides_a_tag_that_is_still_streaming() {
        let parsed = parse("Checking details now.\n\n<decision-outcome>\n{\"mode\":\"opt");
        assert_eq!(parsed.body_markdown, "Checking details now.");
        assert_eq!(parsed.outcome, None);
        for partial in ["<d", "<decis", "<DECISION-OUT", "</decision-outcome"] {
            assert_eq!(
                parse(&format!("Checking details now.\n{partial}")).body_markdown,
                "Checking details now."
            );
        }
        assert_eq!(parse("a <div").body_markdown, "a <div");
    }

    #[test]
    fn degrades_an_unknown_option_and_tolerates_malformed_json() {
        let unknown = parse(
            "Try a hybrid approach.\n<decision-outcome>{\"mode\":\"option\",\"option_id\":\"nonexistent\",\"summary\":\"Hybrid path\"}</decision-outcome>",
        );
        assert_eq!(
            unknown.outcome,
            outcome(DecisionOutcomeMode::Custom, None, "Hybrid path")
        );

        let broken =
            parse("Use logs first.\n<decision-outcome>{not valid json}</decision-outcome>");
        assert_eq!(broken.outcome, None);
        assert_eq!(broken.body_markdown, "Use logs first.");
        assert_eq!(broken.fallback_summary, "Use logs first.");
    }

    #[test]
    fn matches_an_option_by_its_label() {
        let parsed = parse(
            "Go with skipping.\n<decision-outcome>{\"mode\":\"option\",\"option_id\":\"Skip AWS alarms\",\"summary\":\"Skip AWS alarms\"}</decision-outcome>",
        );
        let outcome = parsed.outcome.unwrap();
        assert_eq!(outcome.option_id.as_deref(), Some("skip_alarms"));
        assert_eq!(outcome.mode, DecisionOutcomeMode::Option);
    }

    #[test]
    fn falls_back_to_the_last_paragraph_as_plain_text() {
        assert_eq!(
            parse("## Findings\n\n```sh\nls\n```\n\n- **Keep** the `logs` for another week.")
                .fallback_summary,
            "Keep the logs for another week."
        );
        assert_eq!(
            parse("> The first paragraph is used.\n\nToo short.").fallback_summary,
            "The first paragraph is used."
        );
    }

    fn apply(
        kind: ApplyKind,
        raw: &str,
        edited: Option<&str>,
        current: &str,
        note: &str,
        allow_custom: bool,
    ) -> AppliedDecisionUpdate {
        let options = options();
        resolve_smart_apply_action(
            kind,
            &parse(raw),
            edited,
            ApplyContext {
                options: &options,
                current_option_id: Some(current),
                existing_note: note,
                allow_custom,
            },
        )
    }

    fn update(
        option_id: &str,
        custom_text: Option<&str>,
        note: Option<&str>,
        mode_used: DecisionOutcomeMode,
        feedback_label: &str,
    ) -> AppliedDecisionUpdate {
        AppliedDecisionUpdate {
            option_id: option_id.to_string(),
            custom_text: custom_text.map(str::to_string),
            note: note.map(str::to_string),
            mode_used,
            feedback_label: feedback_label.to_string(),
        }
    }

    const KEEP: &str = "Keep them.\n<decision-outcome>{\"mode\":\"option\",\"option_id\":\"keep_alarms\",\"summary\":\"SUMMARY\"}</decision-outcome>";

    #[test]
    fn smart_apply_selects_the_option_and_notes_the_nuance() {
        assert_eq!(
            apply(
                ApplyKind::Smart,
                &KEEP.replace("SUMMARY", "Only 3 alarms (skip 14d)."),
                None,
                "skip_alarms",
                "",
                true
            ),
            update(
                "keep_alarms",
                None,
                Some("Only 3 alarms (skip 14d)."),
                DecisionOutcomeMode::Option,
                "Selected “Keep AWS alarms on existing topic” with note"
            )
        );
    }

    #[test]
    fn smart_apply_omits_a_note_that_repeats_the_label() {
        assert_eq!(
            apply(
                ApplyKind::Smart,
                &KEEP.replace("SUMMARY", "Keep AWS alarms on existing topic"),
                None,
                "skip_alarms",
                "",
                true
            ),
            update(
                "keep_alarms",
                None,
                None,
                DecisionOutcomeMode::Option,
                "Selected “Keep AWS alarms on existing topic”"
            )
        );
    }

    #[test]
    fn custom_apply_replaces_the_answer() {
        assert_eq!(
            apply(
                ApplyKind::Custom,
                &KEEP.replace("SUMMARY", "Use a custom threshold."),
                None,
                "keep_alarms",
                "",
                true
            ),
            update(
                PLAN_OTHER_OPTION_ID,
                Some("Use a custom threshold."),
                None,
                DecisionOutcomeMode::Custom,
                "Applied as custom direction"
            )
        );
    }

    #[test]
    fn custom_apply_becomes_a_note_when_custom_answers_are_off() {
        assert_eq!(
            apply(
                ApplyKind::Custom,
                "Custom note text.",
                None,
                "keep_alarms",
                "Existing context.",
                false
            ),
            update(
                "keep_alarms",
                None,
                Some("Existing context.\nCustom note text."),
                DecisionOutcomeMode::Note,
                "Applied to decision note"
            )
        );
    }

    #[test]
    fn note_apply_appends_edited_text_once() {
        let first = apply(
            ApplyKind::Note,
            "Initial takeaway.",
            Some("Edited nuance."),
            "skip_alarms",
            "Keep logs structured.",
            true,
        );
        assert_eq!(first.option_id, "skip_alarms");
        let note = first.note.unwrap();
        assert_eq!(note, "Keep logs structured.\nEdited nuance.");

        let again = apply(
            ApplyKind::Note,
            "Initial takeaway.",
            Some("edited nuance."),
            "skip_alarms",
            &note,
            true,
        );
        assert_eq!(again.note, Some(note));
    }

    #[test]
    fn note_apply_extends_a_custom_answer() {
        assert_eq!(
            apply(
                ApplyKind::Note,
                "More detail.",
                None,
                PLAN_OTHER_OPTION_ID,
                "My way.",
                true
            ),
            update(
                PLAN_OTHER_OPTION_ID,
                Some("My way.\nMore detail."),
                None,
                DecisionOutcomeMode::Custom,
                "Updated custom direction"
            )
        );
    }

    #[test]
    fn groups_messages_by_question() {
        let message = |id: &str, question: &str| OrchDecisionChatMessage {
            id: id.to_string(),
            question_id: question.to_string(),
            ..OrchDecisionChatMessage::default()
        };
        let messages = [
            message("m1", ""),
            message("m2", "q1"),
            message("m3", "q1"),
            message("m4", "  "),
        ];
        let grouped = group_decision_chat_messages_by_scope(&messages);
        assert_eq!(
            grouped[ROOT_DECISION_CHAT_SCOPE],
            [&messages[0], &messages[3]]
        );
        assert_eq!(grouped["q1"], [&messages[1], &messages[2]]);
    }
}
