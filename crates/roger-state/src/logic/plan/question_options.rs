use super::text::{
    is_space, normalize_newlines, paragraphs, strip_prefix_ignore_ascii_case,
    strip_suffix_ignore_ascii_case, trim, trim_end, trim_start,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionAnswer {
    pub index: usize,
    pub question: String,
    pub answer: String,
}

/// Text after an option's number or letter: `[1] `, `(B) `, `2. ` or `c) `.
fn strip_option_index(text: &str) -> Option<&str> {
    let bracket = text.chars().next().filter(|c| matches!(c, '[' | '('));
    let index = &text[bracket.map_or(0, char::len_utf8)..];
    let digits = index.len() - index.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let len = if digits > 0 {
        digits
    } else {
        usize::from(index.starts_with(|c: char| matches!(c, 'A'..='H' | 'a'..='h')))
    };
    if len == 0 {
        return None;
    }
    let after = match bracket {
        Some('[') => index[len..].strip_prefix(']')?,
        Some(_) => index[len..].strip_prefix(')')?,
        None => index[len..].strip_prefix(['.', ')'])?,
    };
    let after_separator = trim_start(after).strip_prefix([':', '.', ')', '-', '—', '–']);
    after_separator
        .into_iter()
        .chain([after])
        .find(|rest| rest.starts_with(is_space))
        .map(trim)
}

fn strip_bracketed_prefix(text: &str) -> Option<&str> {
    let close = match text.chars().next()? {
        '(' => ')',
        '[' => ']',
        _ => return None,
    };
    let rest = strip_prefix_ignore_ascii_case(trim_start(&text[1..]), "recommended")?;
    trim_start(rest).strip_prefix(close).map(trim_start)
}

fn strip_recommended_suffix(text: &str) -> Option<&str> {
    let (inner, open) = if let Some(inner) = text.strip_suffix(')') {
        (inner, Some('('))
    } else if let Some(inner) = text.strip_suffix(']') {
        (inner, Some('['))
    } else {
        (text, None)
    };
    let before = trim_end(strip_suffix_ignore_ascii_case(
        trim_end(inner),
        "recommended",
    )?);
    let before = match open {
        Some(open) => before.strip_suffix(open)?,
        None => ["—", "--", "-", ":"]
            .iter()
            .find_map(|dash| before.strip_suffix(dash))?,
    };
    Some(trim_end(before))
}

fn clean_answer(text: &str) -> &str {
    let stripped = strip_option_index(text).unwrap_or(text);
    let stripped = strip_bracketed_prefix(stripped).unwrap_or(stripped);
    let stripped = strip_recommended_suffix(stripped).unwrap_or(stripped);
    if stripped.is_empty() {
        text
    } else {
        stripped
    }
}

/// Reads a `1. Question` / indented answer reply back into its items, or `None` for other text.
pub fn parse_formatted_question_answers(content: &str) -> Option<Vec<QuestionAnswer>> {
    let content = normalize_newlines(content);
    let items: Vec<QuestionAnswer> = paragraphs(trim(&content))
        .enumerate()
        .map(|(at, block)| {
            let mut lines = block.split('\n');
            let (number, question) = lines.next()?.split_once('.')?;
            if !number.chars().all(|c| c.is_ascii_digit())
                || number.parse() != Ok(at + 1)
                || !question.starts_with(is_space)
                || question.chars().count() < 2
            {
                return None;
            }
            let answer = lines
                .map(|line| {
                    let text = line.trim_start_matches([' ', '\t']);
                    let indent = line.len() - text.len();
                    (indent > 2 || (indent == 2 && !text.is_empty())).then(|| trim(text))
                })
                .collect::<Option<Vec<_>>>()?
                .join("\n");
            let answer = trim(&answer);
            (!answer.is_empty()).then(|| QuestionAnswer {
                index: at + 1,
                question: trim(question).to_string(),
                answer: clean_answer(answer).to_string(),
            })
        })
        .collect::<Option<_>>()?;
    (!items.is_empty()).then_some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(content: &str) -> Vec<(usize, String, String)> {
        parse_formatted_question_answers(content)
            .unwrap()
            .into_iter()
            .map(|item| (item.index, item.question, item.answer))
            .collect()
    }

    fn item(index: usize, question: &str, answer: &str) -> (usize, String, String) {
        (index, question.to_string(), answer.to_string())
    }

    #[test]
    fn parses_preset_custom_and_multi_line_replies() {
        assert_eq!(
            parse("1. Pick a mode\n   Fast"),
            [item(1, "Pick a mode", "Fast")]
        );
        assert_eq!(
            parse("1. Pick a mode\n   Balanced mode please"),
            [item(1, "Pick a mode", "Balanced mode please")]
        );
        assert_eq!(
            parse("1. Pick a mode\n   First line\n   Second line"),
            [item(1, "Pick a mode", "First line\nSecond line")]
        );
    }

    #[test]
    fn strips_recommended_and_index_prefixes_from_legacy_replies() {
        let reply = [
            "1. When you say \"my team around me can start chatting with me\", who do you mean?",
            "   [1] (Recommended) Just my AI personas (PM, engineer, QA, etc.)",
            "",
            "2. Where should git repos, worktrees, and coding sessions actually run?",
            "   [1] (Recommended) Hybrid: VM runs personas & synced state, coding sessions can still run locally on Mac",
        ]
        .join("\n");
        assert_eq!(
            parse(&reply),
            [
                item(
                    1,
                    "When you say \"my team around me can start chatting with me\", who do you mean?",
                    "Just my AI personas (PM, engineer, QA, etc.)"
                ),
                item(
                    2,
                    "Where should git repos, worktrees, and coding sessions actually run?",
                    "Hybrid: VM runs personas & synced state, coding sessions can still run locally on Mac"
                ),
            ]
        );
    }

    #[test]
    fn strips_markers_in_every_supported_shape() {
        for (raw, clean) in [
            ("b) - Keep it (recommended)", "Keep it"),
            ("(C) Keep it — Recommended", "Keep it"),
            ("2.: Keep it [ Recommended ]", "Keep it"),
            ("Keep it -- recommended", "Keep it"),
            ("i. Keep it", "i. Keep it"),
            ("(recommended)", "(recommended)"),
            ("1.5 seconds", "1.5 seconds"),
        ] {
            assert_eq!(clean_answer(raw), clean);
        }
    }

    #[test]
    fn rejects_ordinary_messages_and_lists_without_indented_answers() {
        assert_eq!(
            parse_formatted_question_answers("Just a normal user message"),
            None
        );
        assert_eq!(
            parse_formatted_question_answers("1. First item\n2. Second item"),
            None
        );
        assert_eq!(parse_formatted_question_answers("  \n "), None);
    }
}
