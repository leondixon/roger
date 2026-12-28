use super::status_refs::{find_status_links, find_status_refs, strip_status_refs};
use super::text::{
    collapse_spaces, is_space, trim, trim_at_word_boundary, trim_end, trim_start, utf16_len,
    utf16_prefix,
};

const MAX_REVIEW_CODE_LINES: usize = 10;
const MAX_REVIEW_CODE_CHARS: usize = 500;

// why: Unicode noncharacters never occur in valid text, so a summary cannot forge a held slot.
const SLOT_OPEN: char = '\u{FDD0}';
const SLOT_CLOSE: char = '\u{FDD1}';

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutcomeTextRun {
    pub text: String,
    pub code: bool,
    pub bold: bool,
}

impl OutcomeTextRun {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    fn code(text: impl Into<String>) -> Self {
        Self {
            code: true,
            ..Self::plain(text)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OutcomeBlock {
    Heading(Vec<OutcomeTextRun>),
    Paragraph(Vec<OutcomeTextRun>),
    List(Vec<Vec<OutcomeTextRun>>),
    /// why: the Markdown renderer needs their source.
    Table(String),
    Callout(String),
    Code(String),
}

/// why: limits count UTF-16 units.
#[derive(Debug, Clone, Copy, Default)]
pub struct OutcomeLimits {
    pub max_bullets: Option<usize>,
    pub max_bullet_chars: Option<usize>,
    pub max_lead_chars: Option<usize>,
    pub strip_verification: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReviewOutcome {
    pub lead: Option<String>,
    pub lead_paragraphs: Vec<Vec<OutcomeTextRun>>,
    pub bullets: Vec<String>,
    pub bullet_runs: Vec<Vec<OutcomeTextRun>>,
    pub tail_paragraphs: Vec<Vec<OutcomeTextRun>>,
    pub blocks: Vec<OutcomeBlock>,
    pub truncated: bool,
    pub raw: String,
}

fn ascii_words(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let words: Vec<&str> = lower.split(is_space).filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

fn is_file_list_title(words: &str) -> bool {
    matches!(words, "modified file" | "modified files")
        || words.split_once(' ').is_some_and(|(noun, verb)| {
            matches!(noun, "file" | "files")
                && matches!(verb, "changed" | "modified" | "updated" | "touched")
        })
}

fn is_file_list_section(line: &str) -> bool {
    line.split_once(':')
        .is_some_and(|(title, _)| is_file_list_title(&ascii_words(title)))
}

fn is_domains_section_title(words: &str) -> bool {
    matches!(
        words,
        "domains & subdomains"
            | "domains and subdomains"
            | "domains & subdomains touched"
            | "domains and subdomains touched"
            | "touched domains"
            | "domains touched"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionLine<'a> {
    HeadingOnly,
    Inline(&'a str),
}

fn match_section_line<'a>(
    line: &'a str,
    matches_title: fn(&str) -> bool,
) -> Option<SectionLine<'a>> {
    let plain = runs_to_plain_text(&parse_outcome_inline_runs(line));
    if let Some((title, rest)) = plain.split_once(':') {
        if matches_title(&ascii_words(title)) {
            if trim(rest).is_empty() {
                return Some(SectionLine::HeadingOnly);
            }
            let raw_rest = line
                .split_once(':')
                .map_or("", |(_, after)| trim(after));
            return Some(SectionLine::Inline(raw_rest));
        }
    }
    if matches_title(&filler_words(&plain)) {
        return Some(SectionLine::HeadingOnly);
    }
    None
}

fn match_domains_section_line(line: &str) -> Option<SectionLine<'_>> {
    match_section_line(line, is_domains_section_title)
}

fn is_verification_section_title(words: &str) -> bool {
    matches!(
        words,
        "verification"
            | "verification results"
            | "verification & checks"
            | "verification and checks"
            | "checks"
            | "checks & verification"
            | "checks and verification"
            | "tests"
            | "test"
            | "testing"
            | "test results"
            | "validation"
    )
}

fn match_verification_section_line(line: &str) -> Option<SectionLine<'_>> {
    match_section_line(line, is_verification_section_title)
}

fn has_verification_caveat(text: &str) -> bool {
    let mut cleaned = text.to_ascii_lowercase();
    for benign in [
        "-d warnings",
        "-dwarnings",
        "0 failed",
        "0 failures",
        "0 errors",
        "0 warnings",
        "0 skipped",
        "0 ignored",
        "no failed",
        "no failures",
        "no errors",
        "no warnings",
        "no skipped",
        "no issues",
        "without warnings",
        "without errors",
        "without failures",
        "warning-free",
        "error-free",
    ] {
        cleaned = cleaned.replace(benign, " ");
    }
    let phrases = [
        "could not",
        "couldn't",
        "cannot",
        "can't",
        "not verified",
        "not run",
        "not tested",
        "did not run",
        "didn't run",
        "timed out",
        "manual verification",
        "requires manual",
    ];
    if phrases.iter().any(|phrase| cleaned.contains(phrase)) {
        return true;
    }
    cleaned
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '\'')
        .any(|word| {
            matches!(
                word,
                "fail"
                    | "failed"
                    | "failing"
                    | "failure"
                    | "failures"
                    | "error"
                    | "errors"
                    | "broken"
                    | "crash"
                    | "crashed"
                    | "panic"
                    | "panicked"
                    | "timeout"
                    | "blocked"
                    | "caveat"
                    | "caveats"
                    | "warning"
                    | "warnings"
                    | "skip"
                    | "skipped"
                    | "skipping"
                    | "ignored"
                    | "flaky"
                    | "unverified"
                    | "unable"
                    | "partial"
                    | "partially"
                    | "pending"
                    | "remaining"
                    | "limitation"
                    | "limitations"
                    | "todo"
                    | "pre-existing"
                    | "preexisting"
            )
        })
}

fn filler_words(text: &str) -> String {
    ascii_words(text.trim_end_matches(|c| is_space(c) || c == ':' || c == '-'))
}

fn is_filler_heading(text: &str) -> bool {
    let words = filler_words(text);
    matches!(
        words.as_str(),
        "summary"
            | "overview"
            | "outcome"
            | "outcomes"
            | "result"
            | "results"
            | "changes"
            | "what changed"
            | "key changes"
            | "implementation"
            | "details"
            | "technical details"
            | "notes"
            | "verification"
            | "test"
            | "tests"
    ) || (words.starts_with("file") && is_file_list_title(&words))
}

fn is_filler_intro(text: &str) -> bool {
    let words = filler_words(text);
    let recap = words
        .strip_prefix("here's ")
        .or_else(|| words.strip_prefix("here is "));
    if let Some(recap) = recap {
        let noun = recap.strip_prefix("a ").unwrap_or(recap);
        return matches!(noun, "summary" | "overview" | "recap");
    }
    matches!(
        words.as_str(),
        "summary"
            | "overview"
            | "changes made"
            | "what changed"
            | "completed"
            | "done"
            | "update"
            | "updates"
    )
}

fn strip_spaces(text: &str) -> Option<&str> {
    let rest = trim_start(text);
    (rest.len() < text.len()).then_some(rest)
}

fn strip_bullet_marker(line: &str) -> Option<&str> {
    line.strip_prefix(['-', '*', '•', '–', '—'])
        .and_then(strip_spaces)
}

fn strip_bullet(line: &str) -> Option<&str> {
    strip_bullet_marker(line).or_else(|| {
        let after_digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
        if after_digits.len() == line.len() {
            return None;
        }
        strip_spaces(after_digits.strip_prefix(['.', ')'])?)
    })
}

fn is_bare_path(text: &str) -> bool {
    let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let path = match text.split_once(':') {
        Some((path, lines)) => {
            let (from, to) = lines.split_once('-').unwrap_or((lines, "0"));
            if !is_digits(from) || !is_digits(to) {
                return false;
            }
            path
        }
        None => text,
    };
    path.contains('/')
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        })
}

fn is_pure_path_line(line: &str) -> bool {
    let unquoted = strip_bullet_marker(line).unwrap_or(line).replace('`', "");
    let cleaned = trim(&unquoted);
    if is_bare_path(cleaned) {
        return true;
    }
    let mut parts = cleaned
        .split(',')
        .map(trim)
        .filter(|p| !p.is_empty())
        .peekable();
    parts.next().is_some_and(is_bare_path) && parts.peek().is_some() && parts.all(is_bare_path)
}

fn is_known_dunder(name: &str) -> bool {
    const KNOWN: [&str; 32] = [
        "init",
        "main",
        "name",
        "file",
        "dirname",
        "filename",
        "tests",
        "mocks",
        "fixtures",
        "snapshots",
        "proto",
        "typename",
        "dict",
        "all",
        "call",
        "str",
        "repr",
        "len",
        "eq",
        "hash",
        "iter",
        "next",
        "enter",
        "exit",
        "new",
        "del",
        "doc",
        "class",
        "version",
        "pycache",
        "getattr",
        "setattr",
    ];
    KNOWN.contains(&name) || matches!(name, "getitem" | "setitem")
}

fn dunder_len(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let alnum = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_alphanumeric);
    let start = at + 2;
    if !bytes[at..].starts_with(b"__") || !bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
        return 0;
    }
    let mut end = start;
    while alnum(end) || (bytes.get(end) == Some(&b'_') && alnum(end + 1)) {
        end += 1;
    }
    if !bytes[end..].starts_with(b"__") {
        return 0;
    }
    let after = &bytes[end + 2..];
    let word_after_dot = after.first() == Some(&b'.')
        && after
            .get(1)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let in_path = (at > 0 && matches!(bytes[at - 1], b'.' | b'/'))
        || word_after_dot
        || matches!(after.first(), Some(b'(' | b'/'));
    if in_path || is_known_dunder(&text[start..end]) {
        end + 2 - at
    } else {
        0
    }
}

fn find_emphasis_markers(text: &str, marker: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let alnum = |i: Option<usize>| {
        i.and_then(|i| bytes.get(i))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    let mut positions = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if !bytes[i..].starts_with(marker.as_bytes()) {
            i += 1;
            continue;
        }
        if marker == "__" {
            let identifier = dunder_len(text, i);
            if identifier > 0 {
                i += identifier;
                continue;
            }
            if alnum(i.checked_sub(1)) && alnum(Some(i + 2)) {
                i += 2;
                continue;
            }
        }
        positions.push(i);
        i += 2;
    }
    positions
}

fn split_by_bold_marker(pieces: Vec<OutcomeTextRun>, marker: &str) -> Vec<OutcomeTextRun> {
    let positions: Vec<Vec<usize>> = pieces
        .iter()
        .map(|piece| match piece.code {
            true => Vec::new(),
            false => find_emphasis_markers(&piece.text, marker),
        })
        .collect();
    let total: usize = positions.iter().map(Vec::len).sum();
    if total == 0 {
        return pieces;
    }
    let paired = total / 2 * 2;
    let mut seen = 0;
    let mut in_bold = false;
    let mut out = Vec::new();
    for (piece, positions) in pieces.into_iter().zip(positions) {
        if piece.code {
            out.push(piece);
            continue;
        }
        let mut push = |text: &str, in_bold: bool| {
            if !text.is_empty() {
                out.push(OutcomeTextRun {
                    bold: piece.bold || in_bold,
                    ..OutcomeTextRun::plain(text)
                });
            }
        };
        let mut cursor = 0;
        for at in positions {
            push(&piece.text[cursor..at], in_bold);
            if seen < paired {
                in_bold = !in_bold;
            }
            seen += 1;
            cursor = at + marker.len();
        }
        push(&piece.text[cursor..], in_bold);
    }
    out
}

fn strip_italic(text: &str, marker: char, tight: bool) -> String {
    let content_len = |rest: &str| -> Option<usize> {
        let body = rest.strip_prefix(marker)?;
        let len = body.find([marker, '\n'])?;
        let content = &body[..len];
        let loose = tight && content.trim_matches(is_space).len() != len;
        let after = body[len..].strip_prefix(marker)?;
        let closes = after
            .chars()
            .next()
            .is_none_or(|c| is_space(c) || matches!(c, ')' | '.' | ',' | ';' | ':' | '!' | '?'));
        (len > 0 && !loose && closes).then_some(len)
    };
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    if let Some(len) = content_len(text) {
        out.push_str(&text[1..1 + len]);
        at = len + 2;
    }
    while let Some(c) = text[at..].chars().next() {
        out.push(c);
        at += c.len_utf8();
        if is_space(c) || c == '(' {
            if let Some(len) = content_len(&text[at..]) {
                out.push_str(&text[at + 1..at + 1 + len]);
                at += len + 2;
            }
        }
    }
    out
}

fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.next_if(|next| c == '\\' && next.is_ascii_punctuation()) {
            Some(escaped) => out.push(escaped),
            None => out.push(c),
        }
    }
    out
}

fn clean_plain_segment(text: &str) -> String {
    let upright = strip_italic(&strip_italic(text, '*', false), '_', true);
    collapse_spaces(&strip_escapes(&upright))
}

fn match_markdown_link(text: &str) -> Option<(usize, &str)> {
    let body = text.strip_prefix('[')?;
    let label = &body[..body.find(']').filter(|len| *len > 0)?];
    let target = body[label.len()..].strip_prefix("](")?;
    let mut rest = target;
    loop {
        rest = rest.trim_start_matches(|c| !is_space(c) && c != '(' && c != ')');
        match rest.strip_prefix('(') {
            Some(nested) => rest = &nested[nested.find(')')? + 1..],
            None => break,
        }
    }
    if rest.len() == target.len() {
        return None;
    }
    let rest = rest.strip_prefix(')')?;
    Some((text.len() - rest.len(), label))
}

fn unwrap_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match match_markdown_link(rest) {
            Some((len, label)) => {
                out.push_str(label);
                rest = &rest[len..];
            }
            None => {
                out.push('[');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn unwrap_bold_code(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let code_len = rest[marker.len()..].strip_prefix('`').and_then(|code| {
            let len = code.find('`').filter(|len| *len > 0)?;
            code[len + 1..].starts_with(marker).then_some(len + 2)
        });
        match code_len {
            Some(len) => {
                out.push_str(&rest[marker.len()..marker.len() + len]);
                rest = &rest[len + 2 * marker.len()..];
            }
            None => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn hold_status_refs(text: &str) -> (String, Vec<&str>) {
    let mut held = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for found in find_status_refs(text) {
        out.push_str(&text[cursor..found.range.start]);
        out.push_str(&format!("{SLOT_OPEN}{}{SLOT_CLOSE}", held.len()));
        cursor = found.range.end;
        held.push(&text[found.range]);
    }
    out.push_str(&text[cursor..]);
    (out, held)
}

fn restore_status_refs(text: &str, held: &[&str]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, slot)) = rest.split_once(SLOT_OPEN) {
        out.push_str(before);
        let restored = slot.split_once(SLOT_CLOSE).and_then(|(index, after)| {
            let index: usize = index.parse().ok()?;
            Some((*held.get(index)?, after))
        });
        match restored {
            Some((original, after)) => {
                out.push_str(original);
                rest = after;
            }
            None => rest = slot,
        }
    }
    out + rest
}

fn split_inline_code(text: &str) -> Vec<OutcomeTextRun> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut search = 0;
    while let Some(open) = text[search..].find('`').map(|at| search + at) {
        let Some(len) = text[open + 1..].find('`') else {
            break;
        };
        if len == 0 {
            search = open + 1;
            continue;
        }
        let close = open + 1 + len;
        if open > start {
            runs.push(OutcomeTextRun::plain(&text[start..open]));
        }
        let code = trim(&text[open + 1..close]);
        if !code.is_empty() {
            runs.push(OutcomeTextRun::code(code));
        }
        start = close + 1;
        search = start;
    }
    if start < text.len() {
        runs.push(OutcomeTextRun::plain(&text[start..]));
    }
    runs
}

fn trim_outer_runs(runs: &mut Vec<OutcomeTextRun>) {
    while let Some(first) = runs.first_mut().filter(|run| !run.code) {
        first.text = trim_start(&first.text).to_string();
        if !first.text.is_empty() {
            break;
        }
        runs.remove(0);
    }
    while let Some(last) = runs.last_mut().filter(|run| !run.code) {
        last.text = trim_end(&last.text).to_string();
        if !last.text.is_empty() {
            break;
        }
        runs.pop();
    }
}

/// why: status links stay whole, so the card can show them as live chips.
pub fn parse_outcome_inline_runs(text: &str) -> Vec<OutcomeTextRun> {
    let unquoted = trim_start(text).strip_prefix('>').map_or(text, trim_start);
    // why: unwrapping a status link would lose what it points at.
    let (held_text, held) = hold_status_refs(unquoted);
    let unlinked = unwrap_links(&held_text);
    let prepared = unwrap_bold_code(&unwrap_bold_code(&unlinked, "**"), "__");

    let stars = split_by_bold_marker(split_inline_code(&prepared), "**");
    let mut runs: Vec<OutcomeTextRun> = Vec::new();
    for run in split_by_bold_marker(stars, "__") {
        if run.code {
            runs.push(run);
            continue;
        }
        let cleaned = clean_plain_segment(&run.text);
        if cleaned.is_empty() {
            continue;
        }
        match runs.last_mut() {
            Some(prev) if !prev.code && prev.bold == run.bold => {
                prev.text = collapse_spaces(&(prev.text.clone() + &cleaned));
            }
            _ => runs.push(OutcomeTextRun {
                text: cleaned,
                ..run
            }),
        }
    }
    trim_outer_runs(&mut runs);
    for run in &mut runs {
        run.text = restore_status_refs(&run.text, &held);
    }
    runs
}

fn runs_to_plain_text(runs: &[OutcomeTextRun]) -> String {
    let joined: String = runs.iter().map(|run| run.text.as_str()).collect();
    trim(&strip_status_refs(&joined)).to_string()
}

/// why: a status ref is kept whole or not at all.
fn slice_visible(text: &str, max: usize) -> (String, usize) {
    let mut out = String::new();
    let mut used = 0;
    let mut cursor = 0;
    for found in find_status_refs(text) {
        let plain = utf16_prefix(&text[cursor..found.range.start], max - used);
        out.push_str(plain);
        used += utf16_len(plain);
        if used >= max {
            return (out, used);
        }
        let token = &text[found.range.clone()];
        let visible = utf16_len(&strip_status_refs(token));
        if used + visible > max {
            return (out, max);
        }
        out.push_str(token);
        used += visible;
        cursor = found.range.end;
    }
    let tail = utf16_prefix(&text[cursor..], max - used);
    out.push_str(tail);
    (out, used + utf16_len(tail))
}

struct TrimmedRuns {
    runs: Vec<OutcomeTextRun>,
    text: String,
    trimmed: bool,
}

fn trim_runs(runs: Vec<OutcomeTextRun>, max: Option<usize>) -> TrimmedRuns {
    let plain = runs_to_plain_text(&runs);
    let Some(text) = max.and_then(|max| trim_at_word_boundary(&plain, max)) else {
        return TrimmedRuns {
            runs,
            text: plain,
            trimmed: false,
        };
    };
    let mut remaining = utf16_len(&text) - 1;
    let mut out: Vec<OutcomeTextRun> = Vec::new();
    for run in runs {
        if remaining == 0 {
            break;
        }
        let (sliced, used) = slice_visible(&run.text, remaining);
        remaining -= used;
        out.push(OutcomeTextRun {
            text: sliced,
            ..run
        });
    }
    match out.last_mut().filter(|last| !last.code) {
        Some(last) => last.text.push('…'),
        None => out.push(OutcomeTextRun::plain("…")),
    }
    TrimmedRuns {
        runs: out,
        text,
        trimmed: true,
    }
}

fn ends_with_abbreviation(text: &str) -> bool {
    let word = text
        .rsplit(is_space)
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        word.as_str(),
        "e.g" | "i.e" | "etc" | "vs" | "dr" | "mr" | "ms" | "fig" | "no"
    ) || word
        .strip_prefix('v')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn split_sentences(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let links = find_status_links(text);
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut in_code = false;
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'`' {
            in_code = !in_code;
            continue;
        }
        if in_code
            || !matches!(byte, b'.' | b'!' | b'?')
            || !matches!(bytes.get(i + 1), Some(b' ' | b'\t'))
            || links.iter().any(|link| link.range.contains(&i))
        {
            continue;
        }
        let after = trim_start(&text[i + 1..]);
        if *byte == b'.' {
            let before = &text[start..i];
            let splits_number = before.ends_with(|c: char| c.is_ascii_digit())
                && after.starts_with(|c: char| c.is_ascii_digit());
            if ends_with_abbreviation(before) || splits_number {
                continue;
            }
        }
        let starts_sentence = strip_status_refs(after).starts_with(|c: char| {
            c.is_ascii_uppercase()
                || c.is_ascii_digit()
                || matches!(c, '"' | '\'' | '“' | '`' | '(' | '•')
        });
        if starts_sentence {
            sentences.push(trim(&text[start..=i]));
            start = i + 1;
        }
    }
    sentences.push(trim(&text[start..]));
    sentences.retain(|sentence| !sentence.is_empty());
    sentences
}

fn is_table_separator(line: &str) -> bool {
    let line = trim(line);
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').all(|cell| {
        let cell = trim(cell);
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.bytes().all(|b| b == b'-')
    })
}

/// why: GFM needs a pipe in the delimiter row too, unless the table has a single column.
fn is_table_start(header: &str, separator: Option<&&str>) -> bool {
    let Some(separator) = separator.filter(|line| is_table_separator(line)) else {
        return false;
    };
    let cells = header.strip_prefix('|').unwrap_or(header);
    let cells = cells.strip_suffix('|').unwrap_or(cells);
    header.contains('|') && (separator.contains('|') || !cells.contains('|'))
}

fn match_heading(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    if !(1..=6).contains(&(line.len() - rest.len())) {
        return None;
    }
    strip_spaces(rest).filter(|title| !title.is_empty())
}

fn match_callout(line: &str) -> Option<(String, &str)> {
    let rest = trim_start(line.strip_prefix('>')?).strip_prefix("[!")?;
    let (kind, title) = rest.split_once(']')?;
    let kind = kind.to_ascii_uppercase();
    let known = matches!(
        kind.as_str(),
        "NOTE" | "TIP" | "IMPORTANT" | "WARNING" | "CAUTION"
    );
    let title = match title {
        "" => "",
        title => strip_spaces(title)?,
    };
    known.then_some((kind, title))
}

enum RawBlock {
    Heading(String),
    Paragraph(String),
    List(Vec<String>),
    Table(String),
    Callout(String),
    Code(String),
}

struct RawOutcome {
    blocks: Vec<RawBlock>,
    truncated: bool,
    stripped_section: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SectionSkip {
    #[default]
    None,
    AfterHeading,
    InList,
}

#[derive(Default)]
struct BlockReader<'a> {
    blocks: Vec<RawBlock>,
    paragraph: Vec<&'a str>,
    in_file_list: bool,
    domains_skip: SectionSkip,
    strip_verification: bool,
    verification_skip: SectionSkip,
    verification_kept_last: bool,
    stripped_section: bool,
    truncated: bool,
}

impl<'a> BlockReader<'a> {
    fn flush_paragraph(&mut self) {
        if !self.paragraph.is_empty() {
            self.blocks
                .push(RawBlock::Paragraph(self.paragraph.join(" ")));
            self.paragraph.clear();
        }
    }

    fn push_bullet(&mut self, item: &str) {
        match self.blocks.last_mut() {
            Some(RawBlock::List(items)) => items.push(item.to_string()),
            _ => self.blocks.push(RawBlock::List(vec![item.to_string()])),
        }
    }

    fn read_fence(&mut self, fence: &str, lines: &[&str]) -> usize {
        self.flush_paragraph();
        let close = lines[1..].iter().position(|line| {
            trim(line)
                .strip_prefix(fence)
                .is_some_and(|rest| trim(rest).is_empty())
        });
        let Some(content_len) = close else {
            self.truncated = true;
            return lines.len();
        };
        let content = &lines[1..=content_len];
        let filled: Vec<&str> = content
            .iter()
            .map(|line| trim(line))
            .filter(|line| !line.is_empty())
            .collect();
        let keep = !self.in_file_list
            && (1..=MAX_REVIEW_CODE_LINES).contains(&filled.len())
            && utf16_len(&content.join("\n")) <= MAX_REVIEW_CODE_CHARS
            && !filled.iter().all(|line| is_pure_path_line(line));
        if keep {
            self.blocks
                .push(RawBlock::Code(lines[..content_len + 2].join("\n")));
        } else {
            self.truncated = true;
        }
        content_len + 2
    }

    fn read_heading(&mut self, title: &str) {
        self.flush_paragraph();
        let plain = runs_to_plain_text(&parse_outcome_inline_runs(title));
        let words = filler_words(&plain);
        self.in_file_list = is_file_list_section(&format!("{plain}:"));
        self.domains_skip = if is_domains_section_title(&words) {
            self.stripped_section = true;
            SectionSkip::AfterHeading
        } else {
            SectionSkip::None
        };
        self.verification_skip =
            if self.strip_verification && is_verification_section_title(&words) {
                self.stripped_section = true;
                SectionSkip::AfterHeading
            } else {
                SectionSkip::None
            };
        self.verification_kept_last = false;
        if self.in_file_list {
            self.truncated = true;
        } else if self.domains_skip == SectionSkip::None
            && self.verification_skip == SectionSkip::None
            && !plain.is_empty()
            && !is_filler_heading(&plain)
        {
            self.blocks.push(RawBlock::Heading(title.to_string()));
        }
    }

    fn read_callout(&mut self, kind: &str, title: &str, lines: &[&str]) -> usize {
        self.flush_paragraph();
        let body: Vec<&str> = lines[1..]
            .iter()
            .map(|line| trim_start(line))
            .take_while(|line| line.starts_with('>'))
            .collect();
        if !body.is_empty() || !title.is_empty() {
            let mut out = vec![format!("> [!{kind}]")];
            let is_bold = title.starts_with("**") && title.ends_with("**");
            if !title.is_empty() {
                out.push(match body.is_empty() || is_bold {
                    true => format!("> {title}"),
                    false => format!("> **{title}**"),
                });
            }
            out.extend(body.iter().map(|line| line.to_string()));
            self.blocks.push(RawBlock::Callout(out.join("\n")));
        }
        1 + body.len()
    }

    fn read_table(&mut self, lines: &[&str]) -> usize {
        self.flush_paragraph();
        let rows = lines[2..].iter().take_while(|l| l.contains('|')).count();
        let table: Vec<&str> = lines[..2 + rows].iter().map(|line| trim(line)).collect();
        self.blocks.push(RawBlock::Table(table.join("\n")));
        2 + rows
    }

    fn read_prose(&mut self, raw_line: &str, line: &'a str) {
        let plain = runs_to_plain_text(&parse_outcome_inline_runs(line));
        if plain.is_empty() {
            return;
        }
        if is_filler_heading(&plain) || is_filler_intro(&plain) {
            self.flush_paragraph();
            return;
        }
        if is_pure_path_line(&plain) {
            self.truncated = true;
            return;
        }
        let indented = raw_line.chars().take_while(|c| is_space(*c)).count() >= 2;
        if let Some(RawBlock::List(items)) = self.blocks.last_mut() {
            if let Some(last) = items
                .last_mut()
                .filter(|_| indented && self.paragraph.is_empty())
            {
                last.push(' ');
                last.push_str(line);
                return;
            }
        }
        self.paragraph.push(line);
    }

    fn read_next(&mut self, lines: &[&'a str]) -> usize {
        let line = trim(lines[0]);
        if line.is_empty() {
            self.flush_paragraph();
            self.in_file_list = false;
            if self.domains_skip == SectionSkip::InList {
                self.domains_skip = SectionSkip::None;
            }
            if self.verification_skip == SectionSkip::InList {
                self.verification_skip = SectionSkip::None;
                self.verification_kept_last = false;
            }
            return 1;
        }
        let fence = &line[..line.len() - line.trim_start_matches('`').len()];
        if fence.len() >= 3 {
            self.domains_skip = SectionSkip::None;
            self.verification_skip = SectionSkip::None;
            self.verification_kept_last = false;
            return self.read_fence(fence, lines);
        }
        if let Some(title) = match_heading(line) {
            self.read_heading(title);
            return 1;
        }
        if is_file_list_section(line) {
            self.flush_paragraph();
            self.in_file_list = true;
            self.domains_skip = SectionSkip::None;
            self.verification_skip = SectionSkip::None;
            self.verification_kept_last = false;
            self.truncated = true;
            return 1;
        }
        if let Some(kind) = match_domains_section_line(line) {
            self.flush_paragraph();
            self.in_file_list = false;
            self.verification_skip = SectionSkip::None;
            self.verification_kept_last = false;
            self.stripped_section = true;
            self.domains_skip = match kind {
                SectionLine::HeadingOnly => SectionSkip::AfterHeading,
                SectionLine::Inline(_) => SectionSkip::None,
            };
            return 1;
        }
        if self.strip_verification {
            if let Some(kind) = match_verification_section_line(line) {
                self.flush_paragraph();
                self.in_file_list = false;
                self.domains_skip = SectionSkip::None;
                self.verification_kept_last = false;
                match kind {
                    SectionLine::HeadingOnly => {
                        self.stripped_section = true;
                        self.verification_skip = SectionSkip::AfterHeading;
                        return 1;
                    }
                    SectionLine::Inline(rest) => {
                        let plain_rest = runs_to_plain_text(&parse_outcome_inline_runs(rest));
                        if !has_verification_caveat(&plain_rest) {
                            self.stripped_section = true;
                            self.verification_skip = SectionSkip::None;
                            return 1;
                        }
                        self.verification_skip = SectionSkip::None;
                    }
                }
            }
        }
        let bullet = strip_bullet(line);
        if self.domains_skip != SectionSkip::None {
            let indented = lines[0].chars().take_while(|c| is_space(*c)).count() >= 2;
            if bullet.is_some() || (self.domains_skip == SectionSkip::InList && indented) {
                self.domains_skip = SectionSkip::InList;
                return 1;
            }
            self.domains_skip = SectionSkip::None;
        }
        if self.verification_skip != SectionSkip::None {
            let indented = lines[0].chars().take_while(|c| is_space(*c)).count() >= 2;
            if let Some(item) = bullet {
                self.verification_skip = SectionSkip::InList;
                let plain = runs_to_plain_text(&parse_outcome_inline_runs(item));
                if has_verification_caveat(&plain) {
                    self.flush_paragraph();
                    self.verification_kept_last = true;
                    if !plain.is_empty() {
                        self.push_bullet(item);
                    }
                } else {
                    self.verification_kept_last = false;
                    self.stripped_section = true;
                }
                return 1;
            }
            if self.verification_skip == SectionSkip::InList && indented {
                if !self.verification_kept_last {
                    return 1;
                }
                self.read_prose(lines[0], line);
                return 1;
            }
            self.verification_skip = SectionSkip::None;
            self.verification_kept_last = false;
        }
        if self.in_file_list {
            if bullet.is_some() || is_pure_path_line(line) {
                self.truncated = true;
                return 1;
            }
            self.in_file_list = false;
        }
        if let Some((kind, title)) = match_callout(line) {
            return self.read_callout(&kind, title, lines);
        }
        if let Some(item) = bullet {
            self.flush_paragraph();
            let plain = runs_to_plain_text(&parse_outcome_inline_runs(item));
            if is_pure_path_line(&plain) {
                self.truncated = true;
            } else if !plain.is_empty() {
                self.push_bullet(item);
            }
            return 1;
        }
        if is_table_start(line, lines.get(1)) {
            return self.read_table(lines);
        }
        self.read_prose(lines[0], line);
        1
    }
}

fn read_blocks(raw: &str, strip_verification: bool) -> RawOutcome {
    let lines: Vec<&str> = raw
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut reader = BlockReader {
        strip_verification,
        ..BlockReader::default()
    };
    let mut at = 0;
    while at < lines.len() {
        at += reader.read_next(&lines[at..]);
    }
    reader.flush_paragraph();
    RawOutcome {
        blocks: reader.blocks,
        truncated: reader.truncated,
        stripped_section: reader.stripped_section,
    }
}

struct OutcomeWriter {
    limits: OutcomeLimits,
    out: ReviewOutcome,
    lead: Vec<String>,
}

impl OutcomeWriter {
    fn write_text(&mut self, raw: &str, wrap: fn(Vec<OutcomeTextRun>) -> OutcomeBlock) {
        let result = trim_runs(parse_outcome_inline_runs(raw), self.limits.max_lead_chars);
        self.out.truncated |= result.trimmed;
        if result.text.is_empty() {
            return;
        }
        self.out.blocks.push(wrap(result.runs.clone()));
        if self.out.bullets.is_empty() {
            self.out.lead_paragraphs.push(result.runs);
            self.lead.push(result.text);
        } else {
            self.out.tail_paragraphs.push(result.runs);
        }
    }

    fn write_list<S: AsRef<str>>(&mut self, items: &[S]) {
        let mut list = Vec::new();
        for item in items {
            if self
                .limits
                .max_bullets
                .is_some_and(|max| self.out.bullets.len() >= max)
            {
                self.out.truncated = true;
                break;
            }
            let result = trim_runs(
                parse_outcome_inline_runs(item.as_ref()),
                self.limits.max_bullet_chars,
            );
            self.out.truncated |= result.trimmed;
            if !result.text.is_empty() {
                list.push(result.runs.clone());
                self.out.bullet_runs.push(result.runs);
                self.out.bullets.push(result.text);
            }
        }
        if !list.is_empty() {
            self.out.blocks.push(OutcomeBlock::List(list));
        }
    }

    fn write_block(&mut self, block: RawBlock) {
        match block {
            RawBlock::Heading(raw) => self.write_text(&raw, OutcomeBlock::Heading),
            RawBlock::Paragraph(raw) => self.write_text(&raw, OutcomeBlock::Paragraph),
            RawBlock::List(items) => self.write_list(&items),
            RawBlock::Table(source) => self.out.blocks.push(OutcomeBlock::Table(source)),
            RawBlock::Callout(source) => self.out.blocks.push(OutcomeBlock::Callout(source)),
            RawBlock::Code(source) => self.out.blocks.push(OutcomeBlock::Code(source)),
        }
    }

    fn finish(mut self) -> ReviewOutcome {
        self.out.lead = (!self.lead.is_empty()).then(|| self.lead.join("\n\n"));
        self.out
    }
}

pub fn format_review_outcome(
    summary: &str,
    fallback_goal: Option<&str>,
    limits: OutcomeLimits,
) -> ReviewOutcome {
    let raw = match trim(summary) {
        "" => trim(fallback_goal.unwrap_or("")),
        summary => summary,
    };
    if raw.is_empty() {
        return ReviewOutcome::default();
    }
    let RawOutcome {
        blocks,
        truncated,
        stripped_section,
    } = read_blocks(raw, limits.strip_verification);
    let mut writer = OutcomeWriter {
        limits: OutcomeLimits {
            max_bullets: limits.max_bullets.map(|n| n.max(1)),
            max_bullet_chars: limits.max_bullet_chars.map(|n| n.max(40)),
            max_lead_chars: limits.max_lead_chars.map(|n| n.max(60)),
            strip_verification: limits.strip_verification,
        },
        out: ReviewOutcome {
            truncated,
            raw: raw.to_string(),
            ..ReviewOutcome::default()
        },
        lead: Vec::new(),
    };
    match blocks.as_slice() {
        [] if !stripped_section => writer.write_text(raw, OutcomeBlock::Paragraph),
        [] => {}
        [RawBlock::Paragraph(only)] => {
            let sentences = split_sentences(only);
            let fits = || {
                let plain = runs_to_plain_text(&parse_outcome_inline_runs(only));
                writer
                    .limits
                    .max_lead_chars
                    .is_none_or(|max| utf16_len(&plain) <= max)
            };
            // why: a wall of sentences scans better as bullets; one or two read fine as prose.
            if sentences.len() > 2 || (sentences.len() == 2 && !fits()) {
                writer.write_list(&sentences);
            } else {
                writer.write_text(only, OutcomeBlock::Paragraph);
            }
        }
        _ => blocks
            .into_iter()
            .for_each(|block| writer.write_block(block)),
    }
    writer.finish()
}
