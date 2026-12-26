use super::text::{is_blank, is_space, strip_prefix_ignore_ascii_case, trim, trim_end};
use std::collections::HashMap;

// why: noncharacters never occur in valid text, so message content cannot forge a slot.
const SLOT_OPEN: char = '\u{fdd0}';
const SLOT_CLOSE: char = '\u{fdd1}';

/// Replaces `[name](status:…)` and `[name](artifact:…)` links with their name.
pub(super) fn strip_status_refs(text: &str) -> String {
    if !text.contains("](") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some((name, end)) = match_status_ref(rest) {
            push_unescaped_name(&mut out, name);
            rest = &rest[end..];
        } else {
            out.push('[');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn match_status_ref(text: &str) -> Option<(&str, usize)> {
    let mut chars = text.char_indices().skip(1);
    let name_end = loop {
        match chars.next()? {
            (at, ']') => break at,
            (_, '\n') => return None,
            (_, '\\') => {
                if chars.next()?.1 == '\n' {
                    return None;
                }
            }
            (_, '[') => loop {
                match chars.next()?.1 {
                    ']' => break,
                    '[' | '\n' => return None,
                    _ => {}
                }
            },
            _ => {}
        }
    };
    let target = text[name_end + 1..]
        .strip_prefix('(')?
        .trim_start_matches(is_space);
    let target = target
        .strip_prefix("status:")
        .or_else(|| target.strip_prefix("artifact:"))?;
    let close = target.find(['(', ')', '\n'])?;
    if !target[close..].starts_with(')') {
        return None;
    }
    let end = text.len() - target.len() + close + 1;
    Some((&text[1..name_end], end))
}

fn push_unescaped_name(out: &mut String, name: &str) {
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(escaped) = chars.next_if(|next| matches!(next, '\\' | '[' | ']')) {
                out.push(escaped);
                continue;
            }
        }
        out.push(c);
    }
}

struct FenceOpen<'a> {
    quote_depth: usize,
    marker: &'a str,
}

fn parse_fence_open(line: &str) -> Option<FenceOpen<'_>> {
    let blank = |c: char| c == ' ' || c == '\t';
    let mut rest = line;
    let mut quote_depth = 0;
    while let Some(after) = rest.trim_start_matches(blank).strip_prefix('>') {
        rest = after;
        quote_depth += 1;
    }
    rest = rest.trim_start_matches(blank);
    while let Some(after) = strip_inline_list_marker(rest) {
        rest = after.trim_start_matches(blank);
    }
    let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let info = rest.trim_start_matches(mark);
    let marker = &rest[..rest.len() - info.len()];
    if marker.len() < 3 || (mark == '`' && info.contains('`')) {
        return None;
    }
    Some(FenceOpen {
        quote_depth,
        marker,
    })
}

fn strip_inline_list_marker(text: &str) -> Option<&str> {
    let after = match text.strip_prefix(['-', '*', '+']) {
        Some(after) => after,
        None => {
            let after = text.trim_start_matches(|c: char| c.is_ascii_digit());
            if !(1..=9).contains(&(text.len() - after.len())) {
                return None;
            }
            after.strip_prefix(['.', ')'])?
        }
    };
    after.starts_with([' ', '\t']).then_some(after)
}

/// Index just past the fenced block that opens at `open`.
fn fence_end(lines: &[&str], open: usize, fence: &FenceOpen<'_>) -> usize {
    for (i, line) in lines.iter().enumerate().skip(open + 1) {
        let mut content = *line;
        for _ in 0..fence.quote_depth {
            match content.trim_start_matches([' ', '\t']).strip_prefix('>') {
                Some(rest) => content = rest,
                None => return i,
            }
        }
        let run = content.trim_matches([' ', '\t']);
        let mark = &fence.marker[..1];
        if run.len() >= fence.marker.len() && run.trim_start_matches(mark).is_empty() {
            return i + 1;
        }
    }
    lines.len()
}

/// The text a reader would see: inline syntax removed, fenced code kept as it is.
pub(super) fn strip_markdown(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut parts: Vec<String> = Vec::new();
    let mut prose_start = 0;
    let mut i = 0;
    while i < lines.len() {
        let Some(fence) = parse_fence_open(lines[i]) else {
            i += 1;
            continue;
        };
        if prose_start < i {
            parts.push(strip_inline(&lines[prose_start..i].join("\n")));
        }
        let end = fence_end(&lines, i, &fence);
        parts.push(lines[i..end].join("\n"));
        i = end;
        prose_start = end;
    }
    if prose_start < lines.len() {
        parts.push(strip_inline(&lines[prose_start..].join("\n")));
    }
    trim(&parts.join("\n")).to_string()
}

fn strip_inline(raw: &str) -> String {
    let input: Vec<char> = raw
        .chars()
        .filter(|c| !matches!(*c, SLOT_OPEN | SLOT_CLOSE))
        .collect();
    let mut slots = Vec::new();
    let text = protect_literals(&input, &mut slots);

    let mut out = String::with_capacity(raw.len());
    let mut start = 0;
    for at in 0..text.len() {
        if text[at] == '\n' && starts_new_context(&text[at + 1..]) {
            push_plain_inline(&mut out, &text[start..at], &slots);
            out.push('\n');
            start = at + 1;
        }
    }
    push_plain_inline(&mut out, &text[start..], &slots);
    trim(&out).to_string()
}

fn skip_blanks(text: &[char]) -> &[char] {
    let blanks = text.iter().take_while(|c| matches!(c, ' ' | '\t')).count();
    &text[blanks..]
}

fn starts_list_item(text: &[char]) -> bool {
    let after = match text.first() {
        Some('-' | '*' | '+') => 1,
        _ => {
            let digits = text.iter().take_while(|c| c.is_ascii_digit()).count();
            if !(1..=9).contains(&digits) || !matches!(text.get(digits), Some('.' | ')')) {
                return false;
            }
            digits + 1
        }
    };
    matches!(text.get(after), Some(' ' | '\t'))
}

fn starts_heading(text: &[char]) -> bool {
    let hashes = text.iter().take_while(|c| **c == '#').count();
    (1..=6).contains(&hashes) && matches!(text.get(hashes), Some(' ' | '\t'))
}

fn starts_new_context(after_newline: &[char]) -> bool {
    let text = skip_blanks(after_newline);
    matches!(text.first(), Some('\n' | '#' | '|')) || starts_list_item(text)
}

fn push_plain_inline(out: &mut String, text: &[char], slots: &[String]) {
    let without_images = replace_links(text, true);
    let without_links = replace_links(&without_images, false);
    let plain = strip_emphasis(&without_links);
    let mut chars = plain.into_iter();
    while let Some(c) = chars.next() {
        if c != SLOT_OPEN {
            out.push(c);
            continue;
        }
        let index = chars
            .by_ref()
            .take_while(|c| *c != SLOT_CLOSE)
            .filter_map(|c| c.to_digit(10))
            .fold(0, |index, digit| index * 10 + digit as usize);
        out.push_str(&slots[index]);
    }
}

// --- Literals ------------------------------------------------------------------

fn hold_slot(out: &mut Vec<char>, slots: &mut Vec<String>, text: String) {
    out.push(SLOT_OPEN);
    out.extend(slots.len().to_string().chars());
    out.push(SLOT_CLOSE);
    slots.push(text);
}

const NAMED_ENTITIES: [(&str, &str); 29] = [
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{a0}"),
    ("ndash", "–"),
    ("mdash", "—"),
    ("hellip", "…"),
    ("bull", "•"),
    ("middot", "·"),
    ("times", "×"),
    ("larr", "←"),
    ("rarr", "→"),
    ("uarr", "↑"),
    ("darr", "↓"),
    ("harr", "↔"),
    ("le", "≤"),
    ("ge", "≥"),
    ("ne", "≠"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("deg", "°"),
    ("check", "✓"),
];

/// Decoded text and length of the HTML entity at the start of `text`.
fn decode_entity(text: &[char]) -> Option<(String, usize)> {
    let end = text.iter().take(10).position(|c| *c == ';')?;
    let body: String = text[1..end].iter().collect();
    let decoded = if let Some(number) = body.strip_prefix('#') {
        let (digits, radix, max) = match number.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16, 6),
            None => (number, 10, 7),
        };
        if digits.is_empty() || digits.len() > max || !digits.chars().all(|c| c.is_digit(radix)) {
            return None;
        }
        let code = u32::from_str_radix(digits, radix).ok()?;
        if code < 32 {
            return None;
        }
        char::from_u32(code)?.to_string()
    } else {
        let (_, text) = NAMED_ENTITIES.iter().find(|(name, _)| *name == body)?;
        (*text).to_string()
    };
    Some((decoded, end + 1))
}

#[derive(Clone, Copy)]
struct BacktickRun {
    index: usize,
    len: usize,
}

impl BacktickRun {
    fn end(self) -> usize {
        self.index + self.len
    }
}

fn odd_backslashes_before(input: &[char], pos: usize) -> bool {
    let count = input[..pos]
        .iter()
        .rev()
        .take_while(|c| **c == '\\')
        .count();
    count % 2 == 1
}

fn opens_word(c: char) -> bool {
    is_space(c) || matches!(c, '(' | '[' | '{' | '"' | '\'')
}

fn closes_word(c: char) -> bool {
    is_space(c)
        || matches!(
            c,
            ')' | ']' | '}' | '"' | '\'' | '.' | ',' | ';' | ':' | '!' | '?'
        )
}

fn char_before(input: &[char], pos: usize) -> Option<char> {
    pos.checked_sub(1).map(|at| input[at])
}

fn is_likely_opener(input: &[char], pos: usize) -> bool {
    char_before(input, pos).is_none_or(opens_word)
        && input.get(pos + 1).is_some_and(|c| !closes_word(*c))
}

fn is_likely_closer(input: &[char], pos: usize) -> bool {
    char_before(input, pos).is_some_and(|c| !opens_word(c))
        && input
            .get(pos + 1)
            .is_none_or(|c| closes_word(*c) || matches!(c, '*' | '_' | '~'))
}

// why: a code span may wrap onto the next line, but never past a blank line or into another block.
fn crosses_block(text: &[char], single_line: bool) -> bool {
    text.iter().enumerate().any(|(at, c)| {
        if *c != '\n' {
            return false;
        }
        let rest = skip_blanks(&text[at + 1..]);
        single_line
            || matches!(rest.first(), None | Some('\n' | '>' | '|'))
            || starts_list_item(rest)
            || starts_heading(rest)
    })
}

/// Headings and table rows end with their line.
fn on_single_line_block(input: &[char], pos: usize) -> bool {
    let start = input[..pos]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |at| at + 1);
    let line = skip_blanks(&input[start..pos]);
    line.first() == Some(&'|') || starts_heading(line)
}

fn has_unmatched_backtick(
    input: &[char],
    runs: &[BacktickRun],
    from: usize,
    single_line: bool,
    memo: &mut HashMap<usize, bool>,
) -> bool {
    let mut in_span = false;
    let mut prev_end = from.checked_sub(1).map_or(0, |at| runs[at].end());
    let mut visited = Vec::new();
    let mut k = from;
    while k < runs.len() {
        let run = runs[k];
        if crosses_block(&input[prev_end..run.index], single_line) {
            break;
        }
        if in_span {
            in_span = run.len != 1;
        } else {
            if let Some(&cached) = memo.get(&k) {
                memo.extend(visited.into_iter().map(|v| (v, cached)));
                return cached;
            }
            visited.push(k);
            let len = run.len - usize::from(odd_backslashes_before(input, run.index));
            if len == 1 {
                in_span = true;
            } else if len >= 2 {
                if let Some(close) = closing_run(input, runs, k, len, single_line) {
                    prev_end = runs[close].end();
                    k = close + 1;
                    continue;
                }
            }
        }
        prev_end = run.end();
        k += 1;
    }
    memo.extend(visited.into_iter().map(|v| (v, in_span)));
    in_span
}

fn closing_run(
    input: &[char],
    runs: &[BacktickRun],
    open: usize,
    len: usize,
    single_line: bool,
) -> Option<usize> {
    let mut prev_end = runs[open].end();
    for (at, run) in runs.iter().enumerate().skip(open + 1) {
        if crosses_block(&input[prev_end..run.index], single_line) {
            return None;
        }
        if run.len == len {
            return Some(at);
        }
        prev_end = run.end();
    }
    None
}

fn without_escapes(input: &[char], start: usize, end: usize, escaped: &[usize]) -> Vec<char> {
    let mut out = Vec::with_capacity(end - start);
    let mut cursor = start;
    for &pos in escaped {
        out.extend_from_slice(&input[cursor..pos - 1]);
        cursor = pos;
    }
    out.extend_from_slice(&input[cursor..end]);
    out
}

// why: models often escape the inner backticks of a single-backtick code span, which would
// otherwise close it early and invert every later code span in the paragraph.
fn escaped_backtick_span(
    input: &[char],
    open: usize,
    runs: &[BacktickRun],
    first_run: usize,
    memo: &mut HashMap<usize, bool>,
) -> Option<(Vec<char>, usize)> {
    let start = open + 1;
    let single_line = on_single_line_block(input, open);
    let mut escaped = Vec::new();
    let mut first_escaped = None;
    for (k, run) in runs.iter().enumerate().skip(first_run) {
        if crosses_block(&input[start..run.index], single_line) {
            return None;
        }
        let odd = odd_backslashes_before(input, run.index);
        match (run.len, odd) {
            (2, true) => {
                escaped.push(run.index);
                let body = without_escapes(input, start, run.index + 1, &escaped);
                return Some((body, run.index + 2));
            }
            (1, true) => {
                first_escaped.get_or_insert(k);
                escaped.push(run.index);
            }
            (1, false) => {
                let first_escaped = first_escaped?;
                if is_likely_opener(input, run.index) {
                    return None;
                }
                let closes =
                    has_unmatched_backtick(input, runs, first_escaped + 1, single_line, memo)
                        || (escaped.len() >= 2 && is_likely_closer(input, run.index));
                return closes.then(|| {
                    let body = without_escapes(input, start, run.index, &escaped);
                    (body, run.index + 1)
                });
            }
            _ => {}
        }
    }
    None
}

fn code_text(body: &[char]) -> String {
    let mut flat = String::with_capacity(body.len());
    let mut after_newline = false;
    for &c in body {
        if c == '\n' {
            flat.push(' ');
            after_newline = true;
        } else if !(after_newline && matches!(c, ' ' | '\t')) {
            flat.push(c);
            after_newline = false;
        }
    }
    if is_blank(&flat) {
        return flat;
    }
    match flat.strip_prefix(' ').and_then(|f| f.strip_suffix(' ')) {
        Some(inner) => inner.to_string(),
        None => flat,
    }
}

/// Swaps code spans, backslash escapes and HTML entities for slots that later passes skip.
fn protect_literals(input: &[char], slots: &mut Vec<String>) -> Vec<char> {
    let mut runs: Vec<BacktickRun> = Vec::new();
    for (index, _) in input.iter().enumerate().filter(|(_, c)| **c == '`') {
        match runs.last_mut() {
            Some(run) if run.end() == index => run.len += 1,
            _ => runs.push(BacktickRun { index, len: 1 }),
        }
    }
    let mut by_len: HashMap<usize, (Vec<usize>, usize)> = HashMap::new();
    for run in &runs {
        by_len.entry(run.len).or_default().0.push(run.index);
    }
    let mut memo = HashMap::new();
    let mut run_cursor = 0;
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            '\\' => {
                if let Some(next) = input.get(i + 1).filter(|c| c.is_ascii_punctuation()) {
                    hold_slot(&mut out, slots, next.to_string());
                    i += 2;
                    continue;
                }
            }
            '&' => {
                if let Some((decoded, len)) = decode_entity(&input[i..]) {
                    hold_slot(&mut out, slots, decoded);
                    i += len;
                    continue;
                }
            }
            '`' => {
                let len = input[i..].iter().take_while(|c| **c == '`').count();
                let start = i + len;
                if len == 1 {
                    while runs.get(run_cursor).is_some_and(|run| run.index < start) {
                        run_cursor += 1;
                    }
                    if let Some((body, next)) =
                        escaped_backtick_span(input, i, &runs, run_cursor, &mut memo)
                    {
                        hold_slot(&mut out, slots, code_text(&body));
                        i = next;
                        continue;
                    }
                }
                let close = by_len.get_mut(&len).and_then(|(positions, cursor)| {
                    while positions.get(*cursor).is_some_and(|at| *at < start) {
                        *cursor += 1;
                    }
                    positions.get(*cursor).copied()
                });
                if let Some(end) = close {
                    let body = &input[start..end];
                    if !crosses_block(body, on_single_line_block(input, i)) {
                        hold_slot(&mut out, slots, code_text(body));
                        i = end + len;
                        continue;
                    }
                }
                out.extend_from_slice(&input[i..start]);
                i = start;
                continue;
            }
            _ => {}
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

// --- Links ---------------------------------------------------------------------

fn match_pairs(text: &[char], open: char, close: char, single_line: bool) -> HashMap<usize, usize> {
    let mut pairs = HashMap::new();
    let mut stack = Vec::new();
    for (at, &c) in text.iter().enumerate() {
        if c == open {
            stack.push(at);
        } else if c == close {
            if let Some(start) = stack.pop() {
                pairs.insert(start, at);
            }
        } else if single_line && c == '\n' {
            stack.clear();
        }
    }
    pairs
}

fn skip_spaces(text: &[char], mut at: usize) -> usize {
    while text.get(at).is_some_and(|c| is_space(*c)) {
        at += 1;
    }
    at
}

/// Whether the destination is present, and the index past the closing parenthesis.
fn angle_destination(text: &[char], from: usize) -> Option<(bool, usize)> {
    let open = text.len() - skip_blanks(&text[from..]).len();
    if text.get(open) != Some(&'<') {
        return None;
    }
    let len = text[open + 1..]
        .iter()
        .position(|c| matches!(c, '<' | '>' | '\n'))?;
    let close = open + 1 + len;
    if len == 0 || text[close] != '>' {
        return None;
    }
    let has_dest = text[open + 1..close].iter().any(|c| !is_space(*c));
    let after = skip_spaces(text, close + 1);
    if text.get(after) == Some(&')') {
        return Some((has_dest, after + 1));
    }
    let quote = *text.get(after).filter(|c| matches!(c, '"' | '\''))?;
    if after == close + 1 {
        return None;
    }
    let mut at = after + 1;
    loop {
        match text.get(at)? {
            '\n' => return None,
            c if *c == quote => {
                let end = skip_spaces(text, at + 1);
                if text.get(end) == Some(&')') {
                    return Some((has_dest, end + 1));
                }
            }
            _ => {}
        }
        at += 1;
    }
}

/// Replaces `[label](dest)`, or `![alt](src)` when `images`, with its label.
fn replace_links(text: &[char], images: bool) -> Vec<char> {
    if !text.windows(2).any(|pair| pair == [']', '(']) {
        return text.to_vec();
    }
    let brackets = match_pairs(text, '[', ']', false);
    let parens = match_pairs(text, '(', ')', true);
    let opener: &[char] = if images { &['!', '['] } else { &['['] };
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if !text[at..].starts_with(opener) {
            out.push(text[at]);
            at += 1;
            continue;
        }
        let label_start = at + opener.len();
        match link_at(text, label_start, images, &brackets, &parens) {
            Some((label_end, end)) => {
                out.extend_from_slice(&text[label_start..label_end]);
                at = end;
            }
            None => {
                out.extend_from_slice(opener);
                at = label_start;
            }
        }
    }
    out
}

fn link_at(
    text: &[char],
    label_start: usize,
    images: bool,
    brackets: &HashMap<usize, usize>,
    parens: &HashMap<usize, usize>,
) -> Option<(usize, usize)> {
    let label_end = *brackets.get(&(label_start - 1))?;
    if text.get(label_end + 1) != Some(&'(') {
        return None;
    }
    let (has_dest, end) = match angle_destination(text, label_end + 2) {
        Some(found) => found,
        None => {
            let close = *parens.get(&(label_end + 1))?;
            let inner = &text[label_end + 2..close];
            (inner.iter().any(|c| !is_space(*c)), close + 1)
        }
    };
    let label = &text[label_start..label_end];
    // why: links cannot nest, so an outer bracket pair around another link stays literal.
    let label_ok = images
        || (label.iter().any(|c| !is_space(*c))
            && !label.windows(2).any(|pair| pair == [']', '(']));
    (has_dest && label_ok).then_some((label_end, end))
}

// --- Emphasis ------------------------------------------------------------------

struct Delimiter {
    ch: char,
    length: usize,
    count: usize,
    can_open: bool,
    can_close: bool,
    space_before: bool,
    space_after: bool,
}

enum Token {
    Text(std::ops::Range<usize>),
    Delimiter(Delimiter),
}

const KNOWN_DUNDERS: [&str; 34] = [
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
    "getitem",
    "setitem",
];

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

// why: `__init__.py` and `src/__tests__/a.ts` are identifiers, not bold.
fn dunder_len(text: &[char], at: usize) -> usize {
    let name = &text[at + 2..];
    if !name.first().is_some_and(char::is_ascii_alphabetic) {
        return 0;
    }
    let mut len = 0;
    loop {
        match name.get(len) {
            Some(c) if c.is_ascii_alphanumeric() => len += 1,
            Some('_') if name.get(len + 1) == Some(&'_') => break,
            Some('_') if name.get(len + 1).is_some_and(char::is_ascii_alphanumeric) => len += 1,
            _ => return 0,
        }
    }
    let end = at + 2 + len + 2;
    let after = text.get(end);
    let in_path = matches!(char_before(text, at), Some('.' | '/'))
        || matches!(after, Some('(' | '/'))
        || (after == Some(&'.') && text.get(end + 1).is_some_and(|c| is_word(*c)));
    let known = || {
        let name: String = name[..len].iter().collect();
        KNOWN_DUNDERS.contains(&name.as_str())
    };
    if in_path || known() {
        end - at
    } else {
        0
    }
}

/// Asterisks that belong to globs, wildcards and arithmetic rather than emphasis.
fn is_literal_asterisk(text: &[char], at: usize, length: usize) -> bool {
    let before = char_before(text, at).unwrap_or(' ');
    let rest = &text[at + length..];
    let after = rest.first().copied().unwrap_or(' ');
    if before.is_ascii_digit() && after.is_ascii_digit() {
        return true;
    }
    if before == '/' && matches!(after, '.' | '/' | '{') {
        return true;
    }
    if length == 2 && after == '/' && glob_path_continues(&rest[1..]) {
        return true;
    }
    if length != 1 {
        return false;
    }
    if before == '/' && matches!(after, '-' | '_') {
        return true;
    }
    if !is_space(before) && after == '.' && rest.get(1).is_some_and(|c| is_word(*c)) {
        return true;
    }
    if matches!(before, '(' | '[' | '{' | '|') && matches!(after, ')' | ']' | '}' | '|') {
        return true;
    }
    (before == '\'' && after == '\'') || (before == '"' && after == '"')
}

fn glob_path_continues(rest: &[char]) -> bool {
    let end = rest
        .iter()
        .position(|c| *c == '*' || is_space(*c))
        .unwrap_or(rest.len());
    rest.get(end) == Some(&'*') && (end == 0 || rest[end - 1] == '/')
}

fn read_delimiter(text: &[char], at: usize, length: usize) -> Option<Delimiter> {
    let ch = text[at];
    let before = char_before(text, at).unwrap_or(' ');
    let after = text.get(at + length).copied().unwrap_or(' ');
    let (space_before, space_after) = (is_space(before), is_space(after));
    let (mut can_open, mut can_close) = (!space_after, !space_before);
    if ch == '~' {
        if length != 2 {
            return None;
        }
    } else if ch == '_' {
        can_open &= !before.is_alphanumeric();
        can_close &= !after.is_alphanumeric();
    } else if is_literal_asterisk(text, at, length) {
        return None;
    } else if length == 1 {
        can_open &= !is_word(before)
            && !matches!(after, ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '|');
        can_close &= !is_word(after) && !matches!(before, '(' | '[' | '{');
    }
    Some(Delimiter {
        ch,
        length,
        count: length,
        can_open,
        can_close,
        space_before,
        space_after,
    })
}

fn can_pair(opener: &Delimiter, closer: &Delimiter) -> bool {
    if opener.ch != closer.ch {
        return false;
    }
    if opener.ch == '~' {
        return true;
    }
    // why: CommonMark's "multiple of 3" rule keeps `**a*b**` style runs from pairing wrongly.
    let ambiguous = opener.can_close || closer.can_open;
    let sum = opener.length + closer.length;
    !(ambiguous
        && sum.is_multiple_of(3)
        && !(opener.length.is_multiple_of(3) && closer.length.is_multiple_of(3)))
}

const MAX_LOOSE_BOLD: usize = 64;

/// Drops leftover `**` pairs with a stray inner space (`**Note: **text`).
fn pair_loose_bold(text: &[char], tokens: &mut [Token], spans: &[(usize, usize)]) {
    let loose: Vec<(usize, bool, bool)> = tokens
        .iter()
        .enumerate()
        .filter_map(|(at, token)| match token {
            Token::Delimiter(d) if d.ch == '*' && d.length == 2 && d.count == 2 => {
                Some((at, d.space_before, d.space_after))
            }
            _ => None,
        })
        .collect();
    if loose.len() > MAX_LOOSE_BOLD {
        return;
    }
    let mut k = 0;
    while k + 1 < loose.len() {
        let (from, open_space_before, open_space_after) = loose[k];
        let (to, close_space_before, close_space_after) = loose[k + 1];
        k += 1;
        if open_space_after == close_space_before {
            continue;
        }
        if (open_space_after && !open_space_before) || (!open_space_after && close_space_after) {
            continue;
        }
        let has_newline = tokens[from + 1..to].iter().any(
            |token| matches!(token, Token::Text(range) if text[range.clone()].contains(&'\n')),
        );
        let overlaps = spans.iter().any(|&(start, end)| {
            (start < from && end > from && end < to) || (start > from && start < to && end > to)
        });
        if has_newline || overlaps {
            continue;
        }
        for at in [from, to] {
            if let Token::Delimiter(d) = &mut tokens[at] {
                d.count = 0;
            }
        }
        k += 1;
    }
}

/// Removes paired `*`, `_` and `~~` runs using CommonMark's delimiter-stack algorithm.
fn strip_emphasis(text: &[char]) -> Vec<char> {
    let mut tokens = Vec::new();
    let mut cursor = 0;
    let mut at = 0;
    while at < text.len() {
        let ch = text[at];
        if !matches!(ch, '*' | '_' | '~') {
            at += 1;
            continue;
        }
        let length = text[at..].iter().take_while(|c| **c == ch).count();
        if ch == '_' && length == 2 {
            let skip = dunder_len(text, at);
            if skip > 0 {
                at += skip;
                continue;
            }
        }
        if let Some(delimiter) = read_delimiter(text, at, length) {
            tokens.push(Token::Text(cursor..at));
            tokens.push(Token::Delimiter(delimiter));
            cursor = at + length;
        }
        at += length;
    }
    if tokens.is_empty() {
        return text.to_vec();
    }
    tokens.push(Token::Text(cursor..text.len()));

    let spans = pair_delimiters(&mut tokens);
    pair_loose_bold(text, &mut tokens, &spans);

    let mut out = Vec::with_capacity(text.len());
    for token in tokens {
        match token {
            Token::Text(range) => out.extend_from_slice(&text[range]),
            Token::Delimiter(d) => out.extend(std::iter::repeat_n(d.ch, d.count)),
        }
    }
    out
}

fn pair_delimiters(tokens: &mut [Token]) -> Vec<(usize, usize)> {
    let mut openers: Vec<usize> = Vec::new();
    let mut spans = Vec::new();
    // why: remembers where a closer shape is known to have no opener, which keeps this linear.
    let mut search_floor: HashMap<(char, bool, usize), usize> = HashMap::new();
    for at in 0..tokens.len() {
        let (before, rest) = tokens.split_at_mut(at);
        let Token::Delimiter(closer) = &mut rest[0] else {
            continue;
        };
        if closer.can_close {
            let shape = (closer.ch, closer.can_open, closer.length % 3);
            while closer.count > 0 {
                let floor = search_floor.get(&shape).copied().unwrap_or(0);
                let found = openers
                    .iter()
                    .enumerate()
                    .rev()
                    .take_while(|(_, opener)| **opener >= floor)
                    .find(|(_, opener)| {
                        matches!(&before[**opener], Token::Delimiter(d) if can_pair(d, closer))
                    })
                    .map(|(k, opener)| (k, *opener));
                let Some((k, opener_at)) = found else {
                    search_floor.insert(shape, at);
                    break;
                };
                if let Token::Delimiter(opener) = &mut before[opener_at] {
                    let size = if opener.count >= 2 && closer.count >= 2 {
                        2
                    } else {
                        1
                    };
                    opener.count -= size;
                    closer.count -= size;
                    openers.truncate(if opener.count > 0 { k + 1 } else { k });
                }
                spans.push((opener_at, at));
            }
        }
        if closer.count > 0 && closer.can_open {
            openers.push(at);
        }
    }
    spans
}

// --- Agent activity markers ------------------------------------------------------

/// Removes `_[Thinking...]_` and `_[Using tool: ...]_` markers left in agent replies.
pub(super) fn strip_activity_markers(raw: &str) -> String {
    let after_thinking = |text: &str| -> Option<usize> {
        let rest = strip_prefix_ignore_ascii_case(text, "thinking")?;
        let rest = rest
            .strip_prefix("...")
            .or_else(|| rest.strip_prefix('…'))
            .unwrap_or(rest);
        let rest = rest.trim_start_matches(is_space).strip_prefix("]_")?;
        let rest = rest.strip_prefix('_').unwrap_or(rest);
        Some(text.len() - rest.len())
    };
    let tool = |text: &str| strip_prefix_ignore_ascii_case(text, "using tool:").is_some();
    let after_closed_tool = |text: &str| -> Option<usize> {
        let end = tool(text).then(|| text.find("]_"))?? + 2;
        Some(end + usize::from(text[end..].starts_with('_')))
    };
    let after_unterminated_tool = |text: &str| -> Option<usize> {
        let end = tool(text).then(|| text.find([']', '\n']))??;
        text[end..].starts_with(']').then_some(end + 1)
    };
    let after_unclosed = |text: &str| -> Option<usize> {
        let starts = tool(text) || strip_prefix_ignore_ascii_case(text, "thinking").is_some();
        starts.then(|| text.find('\n').unwrap_or(text.len()))
    };
    let out = remove_markers(raw, after_thinking);
    let out = remove_markers(&out, after_closed_tool);
    let out = remove_markers(&out, after_unterminated_tool);
    let out = remove_markers(&out, after_unclosed);
    drop_marker_lines(&out)
}

/// Cuts each `_[` or `__[` whose content `match_len` accepts, with the length it returns.
fn remove_markers(text: &str, match_len: impl Fn(&str) -> Option<usize>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('_') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest
            .strip_prefix("__[")
            .or_else(|| rest.strip_prefix("_["))
            .map(|inner| inner.trim_start_matches(is_space))
            .and_then(|inner| Some(rest.len() - inner.len() + match_len(inner)?));
        match end {
            Some(end) => rest = &rest[end..],
            None => {
                out.push('_');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn drop_marker_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut in_blank_run = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(fence) = parse_fence_open(line) {
            let end = fence_end(&lines, i, &fence);
            kept.extend(&lines[i..end]);
            i = end;
            in_blank_run = false;
            continue;
        }
        i += 1;
        let trimmed = trim(line);
        let is_marker = trimmed.eq_ignore_ascii_case("[thinking…]")
            || strip_prefix_ignore_ascii_case(trimmed, "[thinking...").is_some()
            || (strip_prefix_ignore_ascii_case(trimmed, "[using tool:").is_some()
                && trimmed.ends_with(']'));
        if is_marker {
            continue;
        }
        if trimmed.is_empty() {
            if !in_blank_run && !kept.is_empty() {
                kept.push("");
            }
            in_blank_run = true;
        } else {
            in_blank_run = false;
            kept.push(trim_end(line));
        }
    }
    trim_end(&kept.join("\n")).to_string()
}

/// Replaces every ```` ``` ```` block with a space.
pub(super) fn drop_code_fences(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let Some(close) = rest[open + 3..].find("```").map(|at| open + 3 + at) else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push(' ');
        rest = &rest[close + 3..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_escaped_backticks_inside_one_code_span() {
        assert_eq!(
            strip_markdown("Switch `'Authorization': \\`Bearer ${tok}\\`` with `ok`"),
            "Switch 'Authorization': `Bearer ${tok}` with ok"
        );
    }

    #[test]
    fn strips_emphasis_links_and_code() {
        assert_eq!(
            strip_markdown("**a *b*** `c_d` foo_bar_baz __init__.py [e **f**](https://x.com)"),
            "a b c_d foo_bar_baz __init__.py e f"
        );
        assert_eq!(
            strip_markdown("**a**\n```py\n**kw = `x`\n```"),
            "a\n```py\n**kw = `x`\n```"
        );
        assert_eq!(
            strip_markdown("**Note: **text ~~old~~ 2*3*4"),
            "Note: text old 2*3*4"
        );
        assert_eq!(
            strip_markdown("![alt](a.png) \\*literal\\* &amp; &rarr; é **ü**"),
            "alt *literal* & → é ü"
        );
    }

    #[test]
    fn strips_status_and_artifact_links_only() {
        assert_eq!(
            strip_status_refs("See [Auth \\[v2\\] flow](status:otask_1), [Plan](artifact:plan)."),
            "See Auth [v2] flow, Plan."
        );
        assert_eq!(
            strip_status_refs("[site](https://x.com) [a [b] c](status: x)"),
            "[site](https://x.com) a [b] c"
        );
        assert_eq!(strip_status_refs("[open [x](status:y)"), "[open x");
    }

    #[test]
    fn strips_agent_activity_markers() {
        assert_eq!(
            strip_activity_markers(
                "_[Thinking...]_\n\n\nHi __[Using tool: Read\nfile]__ there\n[Thinking…]\n\n\nBye _[Using tool: x"
            ),
            "Hi  there\n\nBye"
        );
        assert_eq!(
            strip_activity_markers("```\n\n\n  x\n```\nsnake_case"),
            "```\n\n\n  x\n```\nsnake_case"
        );
    }
}
