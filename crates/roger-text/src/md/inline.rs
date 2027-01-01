//! why: slot markers are noncharacters, stripped from the input first so content cannot forge one.

use super::links::{
    external_domain, has_control_chars, is_artifact_target, is_citation_label, is_http,
    is_status_ref, parse_file_link_href, parse_markdown_path_ref, parse_relative_file_href,
    replace_bare_file_urls, replace_bare_md_paths, replace_bare_urls, sanitize_image_src,
    starts_with_ci,
};
use super::{char_at, char_before, regex, replace_all, Block, FileLink, Inline, LinkTarget, MdOptions, ThreadTicket};
use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

pub(super) const SLOT_OPEN: char = '\u{FDD0}';
pub(super) const SLOT_CLOSE: char = '\u{FDD1}';

pub(super) enum SlotNode {
    Block(Block),
    Inline(Inline),
}

struct Slot {
    node: SlotNode,
    text: String,
}

#[derive(Default)]
pub(super) struct Slots(Vec<Slot>);

impl Slots {
    fn hold(&mut self, kind: char, node: SlotNode, text: impl Into<String>) -> String {
        self.0.push(Slot {
            node,
            text: text.into(),
        });
        format!("{SLOT_OPEN}{kind}{}{SLOT_CLOSE}", self.0.len() - 1)
    }

    pub fn hold_block(&mut self, block: Block) -> String {
        self.hold('B', SlotNode::Block(block), "")
    }

    fn hold_literal(&mut self, ch: char) -> String {
        self.hold('E', SlotNode::Inline(Inline::Text(ch.into())), ch)
    }

    fn hold_code(&mut self, code: String) -> String {
        self.hold('C', SlotNode::Inline(Inline::Code(code.clone())), code)
    }

    fn take<'s, 't>(&'s self, text: &'t str) -> Option<(&'s Slot, &'t str)> {
        let body = text.strip_prefix(SLOT_OPEN)?;
        let (marker, rest) = body.split_once(SLOT_CLOSE)?;
        let index: usize = marker.get(1..)?.parse().ok()?;
        Some((self.0.get(index)?, rest))
    }

    pub fn block(&self, line: &str) -> Option<&Block> {
        match self.take(line.trim())? {
            (
                Slot {
                    node: SlotNode::Block(block),
                    ..
                },
                "",
            ) => Some(block),
            _ => None,
        }
    }

    pub fn restore_text(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(SLOT_OPEN) {
            out.push_str(&rest[..at]);
            rest = match self.take(&rest[at..]) {
                Some((slot, after)) => {
                    out.push_str(&slot.text);
                    after
                }
                None => &rest[at + SLOT_OPEN.len_utf8()..],
            };
        }
        out.push_str(rest);
        out
    }

    fn resolve(&self, text: &str, breaks: bool, out: &mut Vec<Inline>) {
        let mut rest = text;
        while let Some(at) = rest.find([SLOT_OPEN, '\n']) {
            push_text(out, &rest[..at]);
            if rest[at..].starts_with('\n') {
                if breaks {
                    out.push(Inline::Break);
                } else {
                    push_text(out, " ");
                }
                rest = &rest[at + 1..];
                continue;
            }
            rest = match self.take(&rest[at..]) {
                Some((slot, after)) => {
                    match &slot.node {
                        SlotNode::Inline(Inline::Text(text)) => push_text(out, text),
                        SlotNode::Inline(node) => out.push(node.clone()),
                        SlotNode::Block(Block::Code { code, .. }) => {
                            out.push(Inline::Code(code.clone()));
                        }
                        SlotNode::Block(_) => {}
                    }
                    after
                }
                None => &rest[at + SLOT_OPEN.len_utf8()..],
            };
        }
        push_text(out, rest);
    }

    fn emphasis(&self, text: &str) -> Vec<Inline> {
        render_emphasis(text, self, false)
    }
}

fn push_text(out: &mut Vec<Inline>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Inline::Text(last)) => last.push_str(text),
        _ => out.push(Inline::Text(text.to_string())),
    }
}

pub(super) fn strip_slot_markers(input: &str) -> String {
    input.replace([SLOT_OPEN, SLOT_CLOSE], "")
}

const NAMED_ENTITIES: [(&str, char); 29] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("ndash", '–'),
    ("mdash", '—'),
    ("hellip", '…'),
    ("bull", '•'),
    ("middot", '·'),
    ("times", '×'),
    ("larr", '←'),
    ("rarr", '→'),
    ("uarr", '↑'),
    ("darr", '↓'),
    ("harr", '↔'),
    ("le", '≤'),
    ("ge", '≥'),
    ("ne", '≠'),
    ("lsquo", '‘'),
    ("rsquo", '’'),
    ("ldquo", '“'),
    ("rdquo", '”'),
    ("copy", '©'),
    ("reg", '®'),
    ("trade", '™'),
    ("deg", '°'),
    ("check", '✓'),
];

fn decode_entity(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(11).position(|b| b == b';')?;
    let name = text.get(1..end)?;
    let ch = match name.strip_prefix('#') {
        Some(num) => {
            let (digits, radix, max) = match num.strip_prefix(['x', 'X']) {
                Some(hex) => (hex, 16, 6),
                None => (num, 10, 7),
            };
            if digits.is_empty()
                || digits.len() > max
                || !digits.chars().all(|c| c.is_digit(radix))
            {
                return None;
            }
            let ch = char::from_u32(u32::from_str_radix(digits, radix).ok()?)?;
            (ch >= ' ').then_some(ch)?
        }
        None => NAMED_ENTITIES.iter().find(|(n, _)| *n == name)?.1,
    };
    Some((ch, end + 1))
}

fn crosses_block(body: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"\n[ \t]*(?:\n|$|[-*+][ \t]|[0-9]{1,9}[.)][ \t]|>|#{1,6}[ \t]|\||\x{FDD0}B)")
    });
    body.contains('\n') && RE.is_match(body).unwrap_or(true)
}

fn in_single_line_block(input: &str, at: usize) -> bool {
    let line = input[..at].rsplit('\n').next().unwrap_or_default();
    let trimmed = line.trim_start_matches([' ', '\t']);
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    trimmed.starts_with('|')
        || ((1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t']))
}

#[derive(Clone, Copy)]
struct Run {
    at: usize,
    len: usize,
}

fn backtick_runs(input: &str) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (at, _) in input.match_indices('`') {
        match runs.last_mut() {
            Some(run) if run.at + run.len == at => run.len += 1,
            _ => runs.push(Run { at, len: 1 }),
        }
    }
    runs
}

fn is_escaped(input: &str, at: usize) -> bool {
    input[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

fn likely_opens(input: &str, at: usize) -> bool {
    char_before(input, at).is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c))
        && char_at(input, at + 1).is_some_and(|c| !c.is_whitespace() && !")]}\"'.,;:!?".contains(c))
}

fn likely_closes(input: &str, at: usize) -> bool {
    char_before(input, at).is_some_and(|c| !c.is_whitespace() && !"([{\"'".contains(c))
        && char_at(input, at + 1).is_none_or(|c| c.is_whitespace() || ")]}\"'.,;:!?*_~".contains(c))
}

fn gap_ends_span(gap: &str, single_line: bool) -> bool {
    gap.contains('\n') && (single_line || crosses_block(gap))
}

struct CodeScan<'t> {
    input: &'t str,
    runs: Vec<Run>,
    unmatched: HashMap<usize, bool>,
}

impl CodeScan<'_> {
    fn has_unmatched_backtick(&mut self, from: usize, single_line: bool) -> bool {
        let mut in_span = false;
        let mut prev_end = from.checked_sub(1).map_or(0, |i| self.runs[i].at + self.runs[i].len);
        let mut visited = Vec::new();
        let mut k = from;
        while k < self.runs.len() {
            let run = self.runs[k];
            if gap_ends_span(&self.input[prev_end..run.at], single_line) {
                break;
            }
            if !in_span {
                if let Some(&cached) = self.unmatched.get(&k) {
                    in_span = cached;
                    break;
                }
                visited.push(k);
                let len = run.len - usize::from(is_escaped(self.input, run.at));
                if len == 1 {
                    in_span = true;
                } else if len >= 2 {
                    if let Some(close) = self.find_close(k, len, single_line) {
                        prev_end = self.runs[close].at + self.runs[close].len;
                        k = close + 1;
                        continue;
                    }
                }
            } else if run.len == 1 {
                in_span = false;
            }
            prev_end = run.at + run.len;
            k += 1;
        }
        self.unmatched.extend(visited.into_iter().map(|v| (v, in_span)));
        in_span
    }

    fn find_close(&self, open: usize, len: usize, single_line: bool) -> Option<usize> {
        let mut prev_end = self.runs[open].at + self.runs[open].len;
        for (m, run) in self.runs.iter().enumerate().skip(open + 1) {
            if gap_ends_span(&self.input[prev_end..run.at], single_line) {
                return None;
            }
            if run.len == len {
                return Some(m);
            }
            prev_end = run.at + run.len;
        }
        None
    }

    // why: models often escape inner backticks inside single-backtick code spans, which would
    // otherwise close early and invert every later code span in the paragraph.
    fn escaped_span(&mut self, open: usize, first_run: usize) -> Option<(String, usize)> {
        let start = open + 1;
        let single_line = in_single_line_block(self.input, open);
        let mut escaped: Vec<usize> = Vec::new();
        let mut first_escaped = None;
        for k in first_run..self.runs.len() {
            let run = self.runs[k];
            if gap_ends_span(&self.input[start..run.at], single_line) {
                return None;
            }
            let odd = is_escaped(self.input, run.at);
            if run.len == 2 && odd {
                escaped.push(run.at);
                return Some((self.unescape(start, run.at + 1, &escaped), run.at + 2));
            }
            if run.len != 1 {
                continue;
            }
            if odd {
                first_escaped.get_or_insert(k);
                escaped.push(run.at);
                continue;
            }
            let first = first_escaped?;
            if likely_opens(self.input, run.at) {
                return None;
            }
            let closes = self.has_unmatched_backtick(first + 1, single_line)
                || (escaped.len() >= 2 && likely_closes(self.input, run.at));
            return closes.then(|| (self.unescape(start, run.at, &escaped), run.at + 1));
        }
        None
    }

    fn unescape(&self, start: usize, end: usize, escaped: &[usize]) -> String {
        let mut out = String::new();
        let mut cursor = start;
        for &at in escaped {
            out.push_str(&self.input[cursor..at - 1]);
            cursor = at;
        }
        out.push_str(&self.input[cursor..end]);
        out
    }
}

fn normalize_code(body: &str) -> String {
    let mut lines = body.split('\n');
    let mut flat = lines.next().unwrap_or_default().to_string();
    for line in lines {
        flat.push(' ');
        flat.push_str(line.trim_start_matches([' ', '\t']));
    }
    let padded = flat.len() >= 2 && flat.starts_with(' ') && flat.ends_with(' ');
    if padded && !flat.trim().is_empty() {
        flat[1..flat.len() - 1].to_string()
    } else {
        flat
    }
}

pub(super) fn protect_literals(input: &str, slots: &mut Slots) -> String {
    let runs = backtick_runs(input);
    let mut by_len: HashMap<usize, (Vec<usize>, usize)> = HashMap::new();
    for run in &runs {
        by_len.entry(run.len).or_default().0.push(run.at);
    }
    let mut scan = CodeScan {
        input,
        runs,
        unmatched: HashMap::new(),
    };
    let mut run_cursor = 0;
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while let Some(special) = input[i..].find(['\\', '&', '`']).map(|at| i + at) {
        out.push_str(&input[i..special]);
        i = special;
        match input.as_bytes()[i] {
            b'\\' => match char_at(input, i + 1).filter(char::is_ascii_punctuation) {
                Some(next) => {
                    out.push_str(&slots.hold_literal(next));
                    i += 2;
                }
                None => {
                    out.push('\\');
                    i += 1;
                }
            },
            b'&' => match decode_entity(&input[i..]) {
                Some((ch, len)) => {
                    out.push_str(&slots.hold_literal(ch));
                    i += len;
                }
                None => {
                    out.push('&');
                    i += 1;
                }
            },
            _ => {
                let len = input[i..].bytes().take_while(|&b| b == b'`').count();
                let start = i + len;
                if len == 1 {
                    while scan.runs.get(run_cursor).is_some_and(|r| r.at < start) {
                        run_cursor += 1;
                    }
                    if let Some((body, next)) = scan.escaped_span(i, run_cursor) {
                        out.push_str(&slots.hold_code(normalize_code(&body)));
                        i = next;
                        continue;
                    }
                }
                let end = by_len.get_mut(&len).and_then(|(positions, cursor)| {
                    while positions.get(*cursor).is_some_and(|&p| p < start) {
                        *cursor += 1;
                    }
                    positions.get(*cursor).copied()
                });
                let body = end.map_or("", |end| &input[start..end]);
                let crosses = body.contains('\n')
                    && (in_single_line_block(input, i) || crosses_block(body));
                match end {
                    Some(end) if !body.is_empty() && !crosses => {
                        out.push_str(&slots.hold_code(normalize_code(body)));
                        i = end + len;
                    }
                    _ => {
                        out.push_str(&input[i..start]);
                        i = start;
                    }
                }
            }
        }
    }
    out.push_str(&input[i..]);
    out
}

fn match_pairs(text: &str, open: u8, close: u8, single_line: bool) -> HashMap<usize, usize> {
    let mut pairs = HashMap::new();
    let mut stack = Vec::new();
    for (i, b) in text.bytes().enumerate() {
        if b == open {
            stack.push(i);
        } else if b == close {
            if let Some(start) = stack.pop() {
                pairs.insert(start, i);
            }
        } else if single_line && b == b'\n' {
            stack.clear();
        }
    }
    pairs
}

fn replace_links(
    text: &str,
    images: bool,
    mut render: impl FnMut(&str, &str) -> Option<String>,
) -> String {
    static TITLE_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"^([^\n]*?\S)\s+(?:"[^\n]*"|'[^\n]*')$"#));
    static ANGLE_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r#"^[ \t]*<([^<>\n]+)>(?:\s+(?:"[^\n]*?"|'[^\n]*?'))?\s*\)"#)
    });
    if !text.contains("](") {
        return text.to_string();
    }
    let brackets = match_pairs(text, b'[', b']', false);
    let parens = match_pairs(text, b'(', b')', true);
    let opener = if images { "![" } else { "[" };
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(at) = text[cursor..].find(opener).map(|i| cursor + i) {
        let label_start = at + opener.len();
        let mut replaced = None;
        if let Some(&label_end) = brackets.get(&(label_start - 1)) {
            if text[label_end + 1..].starts_with('(') {
                let label = &text[label_start..label_end];
                let dest_start = label_end + 2;
                let angle = ANGLE_RE.captures(&text[dest_start..]).ok().flatten();
                let target = if let Some(angle) = &angle {
                    let end = angle.get(0).map_or(0, |m| m.end());
                    angle.get(1).map(|m| (m.as_str().trim(), dest_start + end))
                } else {
                    parens.get(&(label_end + 1)).map(|&end| {
                        let inner = text[dest_start..end].trim();
                        let title = TITLE_RE.captures(inner).ok().flatten();
                        let dest = title.and_then(|c| c.get(1)).map_or(inner, |m| m.as_str());
                        (dest, end + 1)
                    })
                };
                // why: links cannot nest, so brackets around another link stay literal.
                let usable = images || (!label.trim().is_empty() && !label.contains("]("));
                replaced = target
                    .filter(|(dest, _)| usable && !dest.is_empty())
                    .and_then(|(dest, end)| render(label, dest).map(|r| (r, end)));
            }
        }
        match replaced {
            Some((replacement, end)) => {
                out.push_str(&text[cursor..at]);
                out.push_str(&replacement);
                cursor = end;
            }
            None => {
                out.push_str(&text[cursor..label_start]);
                cursor = label_start;
            }
        }
    }
    out.push_str(&text[cursor..]);
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Tag {
    Strong,
    Emphasis,
    Strike,
}

impl Tag {
    fn wrap(self, content: Vec<Inline>) -> Inline {
        match self {
            Self::Strong => Inline::Strong(content),
            Self::Emphasis => Inline::Emphasis(content),
            Self::Strike => Inline::Strike(content),
        }
    }
}

struct Delimiter {
    ch: char,
    length: usize,
    count: usize,
    can_open: bool,
    can_close: bool,
    space_before: bool,
    space_after: bool,
    closes: Vec<Tag>,
    opens: Vec<Tag>,
}

enum Token<'t> {
    Text(&'t str),
    Delimiter(Delimiter),
}

impl Token<'_> {
    fn delimiter(&mut self) -> &mut Delimiter {
        match self {
            Self::Delimiter(d) => d,
            Self::Text(_) => unreachable!("opener and closer indexes point at delimiters"),
        }
    }
}

fn dunder_length(text: &str, at: usize) -> usize {
    static DUNDER_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^__[A-Za-z][A-Za-z0-9]*(?:_[A-Za-z0-9]+)*__"));
    static KNOWN_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^__(?:init|main|name|file|dirname|filename|tests|mocks|fixtures|snapshots|proto|typename|dict|all|call|str|repr|len|eq|hash|iter|next|enter|exit|new|del|doc|class|version|pycache|getattr|setattr|getitem|setitem)__$")
    });
    let Some(m) = DUNDER_RE.find(&text[at..]).ok().flatten() else {
        return 0;
    };
    let after = &text[at + m.end()..];
    let in_path = matches!(char_before(text, at), Some('.' | '/'))
        || after.starts_with(['(', '/'])
        || after
            .strip_prefix('.')
            .is_some_and(|rest| rest.starts_with(is_word_char));
    if in_path || KNOWN_RE.is_match(m.as_str()).unwrap_or(false) {
        m.end()
    } else {
        0
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_literal_asterisk(text: &str, at: usize, length: usize) -> bool {
    let before = char_before(text, at).unwrap_or(' ');
    let rest = &text[at + length..];
    let after = char_at(rest, 0).unwrap_or(' ');
    if before.is_ascii_digit() && after.is_ascii_digit() {
        return true;
    }
    if before == '/' && "./{".contains(after) {
        return true;
    }
    if length == 2 && starts_globstar_path(rest) {
        return true;
    }
    if length != 1 {
        return false;
    }
    let file_glob = !before.is_whitespace()
        && rest.strip_prefix('.').is_some_and(|r| r.starts_with(is_word_char));
    (before == '/' && "-_".contains(after))
        || file_glob
        || ("([{|".contains(before) && ")]}|".contains(after))
        || (before == '\'' && after == '\'')
        || (before == '"' && after == '"')
}

fn starts_globstar_path(rest: &str) -> bool {
    let Some(path) = rest.strip_prefix('/') else {
        return false;
    };
    let segment = path
        .char_indices()
        .take(256)
        .find(|&(_, c)| c.is_whitespace() || c == '*')
        .filter(|&(_, c)| c == '*');
    segment.is_some_and(|(i, _)| i == 0 || path[..i].ends_with('/'))
}

fn read_delimiter(text: &str, at: usize, ch: char, length: usize) -> Option<Delimiter> {
    let before = char_before(text, at).unwrap_or(' ');
    let after = char_at(text, at + length).unwrap_or(' ');
    let space_before = before.is_whitespace();
    let space_after = after.is_whitespace();
    let mut can_open = !space_after;
    let mut can_close = !space_before;
    match ch {
        '~' if length != 2 => return None,
        '~' => {}
        '_' => {
            can_open &= !before.is_alphanumeric();
            can_close &= !after.is_alphanumeric();
        }
        _ if is_literal_asterisk(text, at, length) => return None,
        // why: looser than CommonMark for `**` (`**Note:**text`), stricter for `*` (`a*b*c`).
        _ if length == 1 => {
            can_open &= !is_word_char(before) && !",;:!?)]}|".contains(after);
            can_close &= !is_word_char(after) && !"([{".contains(before);
        }
        _ => {}
    }
    Some(Delimiter {
        ch,
        length,
        count: length,
        can_open,
        can_close,
        space_before,
        space_after,
        closes: Vec::new(),
        opens: Vec::new(),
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
    !(ambiguous
        && (opener.length + closer.length).is_multiple_of(3)
        && !(opener.length.is_multiple_of(3) && closer.length.is_multiple_of(3)))
}

const MAX_LOOSE_BOLD: usize = 64;

/// why: a loose `**Note: **text` is paired only where it cannot overlap emphasis already paired.
fn pair_loose_bold(tokens: &mut [Token], spans: &[(usize, usize)]) {
    let loose: Vec<usize> = tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            matches!(t, Token::Delimiter(d) if d.ch == '*' && d.length == 2 && d.count == 2)
        })
        .map(|(i, _)| i)
        .collect();
    if loose.len() > MAX_LOOSE_BOLD {
        return;
    }
    let mut k = 0;
    while k + 1 < loose.len() {
        let (from, to) = (loose[k], loose[k + 1]);
        k += 1;
        let (space_before, space_after) = {
            let d = tokens[from].delimiter();
            (d.space_before, d.space_after)
        };
        let closer = tokens[to].delimiter();
        let misplaced = if space_after {
            !space_before
        } else {
            closer.space_after
        };
        if space_after == closer.space_before || misplaced {
            continue;
        }
        let wraps = tokens[from + 1..to]
            .iter()
            .any(|t| matches!(t, Token::Text(s) if s.contains('\n')));
        let overlaps = spans
            .iter()
            .any(|&(s, e)| (s < from && e > from && e < to) || (s > from && s < to && e > to));
        if wraps || overlaps {
            continue;
        }
        let opener = tokens[from].delimiter();
        opener.count = 0;
        opener.opens.push(Tag::Strong);
        let closer = tokens[to].delimiter();
        closer.count = 0;
        closer.closes.push(Tag::Strong);
        k += 1;
    }
}

fn pair_delimiters(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut cursor = 0;
    let mut from = 0;
    while let Some(at) = text[from..].find(['*', '_', '~']).map(|i| from + i) {
        let ch = text.as_bytes()[at];
        let length = text[at..].bytes().take_while(|&b| b == ch).count();
        from = at + length;
        if ch == b'_' && length == 2 {
            let skip = dunder_length(text, at);
            if skip > 0 {
                from = at + skip;
                continue;
            }
        }
        if let Some(delimiter) = read_delimiter(text, at, char::from(ch), length) {
            if at > cursor {
                tokens.push(Token::Text(&text[cursor..at]));
            }
            tokens.push(Token::Delimiter(delimiter));
            cursor = from;
        }
    }
    tokens.push(Token::Text(&text[cursor..]));

    let mut openers: Vec<usize> = Vec::new();
    let mut spans = Vec::new();
    // why: below this a closer shape is known to have no opener, which keeps the pass linear.
    let mut search_floor: HashMap<(char, bool, usize), usize> = HashMap::new();
    for idx in 0..tokens.len() {
        let (before, rest) = tokens.split_at_mut(idx);
        let Token::Delimiter(closer) = &mut rest[0] else {
            continue;
        };
        if closer.can_close {
            let shape = (closer.ch, closer.can_open, closer.length % 3);
            while closer.count > 0 {
                let floor = search_floor.get(&shape).copied().unwrap_or(0);
                let found = openers
                    .iter()
                    .rposition(|&o| o < floor || can_pair(before[o].delimiter(), closer))
                    .filter(|&k| openers[k] >= floor);
                let Some(k) = found else {
                    search_floor.insert(shape, idx);
                    break;
                };
                let opener = before[openers[k]].delimiter();
                let size = if opener.count >= 2 && closer.count >= 2 { 2 } else { 1 };
                let tag = match (closer.ch, size) {
                    ('~', _) => Tag::Strike,
                    (_, 2) => Tag::Strong,
                    _ => Tag::Emphasis,
                };
                opener.count -= size;
                closer.count -= size;
                opener.opens.push(tag);
                closer.closes.push(tag);
                spans.push((openers[k], idx));
                openers.truncate(if opener.count > 0 { k + 1 } else { k });
            }
        }
        if closer.count > 0 && closer.can_open {
            openers.push(idx);
        }
    }
    pair_loose_bold(&mut tokens, &spans);
    tokens
}

fn render_emphasis(text: &str, slots: &Slots, breaks: bool) -> Vec<Inline> {
    let mut stack: Vec<(Tag, Vec<Inline>)> = Vec::new();
    let mut out: Vec<Inline> = Vec::new();
    for token in pair_delimiters(text) {
        match token {
            Token::Text(text) => slots.resolve(text, breaks, &mut out),
            Token::Delimiter(d) => {
                for _ in &d.closes {
                    if let Some((tag, parent)) = stack.pop() {
                        let content = std::mem::replace(&mut out, parent);
                        out.push(tag.wrap(content));
                    }
                }
                push_text(&mut out, &d.ch.to_string().repeat(d.count));
                for &tag in d.opens.iter().rev() {
                    stack.push((tag, std::mem::take(&mut out)));
                }
            }
        }
    }
    out
}

fn drop_emphasis(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in pair_delimiters(text) {
        match token {
            Token::Text(text) => out.push_str(text),
            Token::Delimiter(d) => out.extend(std::iter::repeat_n(d.ch, d.count)),
        }
    }
    out
}

pub(super) fn plain_inline_text(text: &str, slots: &Slots) -> String {
    let keep_label = |label: &str, _: &str| Some(label.to_string());
    let text = replace_links(text, true, keep_label);
    let text = replace_links(&text, false, keep_label);
    slots.restore_text(&drop_emphasis(&text))
}

pub(super) fn replace_mentions(text: &str, bot_names: &[String], slots: &mut Slots) -> String {
    static WORD_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r#"(^|[\s(\[{"'])(@[A-Za-z0-9][A-Za-z0-9_-]{0,31})(?=$|[\s.,!?:;)\]}"'])"#)
    });
    let mut names: Vec<&str> = bot_names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()).collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let mut hold = |prefix: &str, mention: &str| {
        let everyone = ["@all", "@everyone", "@channel"]
            .iter()
            .any(|m| mention.eq_ignore_ascii_case(m));
        let node = Inline::Mention {
            text: mention.to_string(),
            everyone,
        };
        format!("{prefix}{}", slots.hold('R', SlotNode::Inline(node), mention))
    };
    let mut text = text.to_string();
    if !names.is_empty() {
        let names: Vec<_> = names.iter().map(|n| fancy_regex::escape(n)).collect();
        let named = Regex::new(&format!(
            r#"(?i)(^|[\s(\[{{"'])(@(?:{}))(?=$|[\s.,!?:;)\]}}"'])"#,
            names.join("|")
        ));
        if let Ok(named) = named {
            text = replace_all(&named, &text, |c| hold(&c[1], &c[2]));
        }
    }
    replace_all(&WORD_RE, &text, |c| hold(&c[1], &c[2]))
}

const ISSUE_KEY: &str = r"(?<![\p{L}\p{N}_#\\.=-]|(?<![0-9])/)([A-Z][A-Z0-9]{1,9})-[0-9]+(?![\p{L}\p{N}_=]|-[\p{L}\p{N}]|\.[\p{L}\p{N}]|/\p{Ll})";

struct LinkBuilder<'s, 'o> {
    slots: &'s mut Slots,
    opts: &'o MdOptions<'o>,
}

impl LinkBuilder<'_, '_> {
    fn hold(&mut self, target: LinkTarget, content: Vec<Inline>, label: &str) -> String {
        let text = plain_inline_text(label, self.slots);
        self.slots
            .hold('L', SlotNode::Inline(Inline::Link { target, content }), text)
    }

    fn thread(&mut self, id: &str, written: &str) -> String {
        let content = vec![Inline::Text(written.to_string())];
        self.hold(LinkTarget::Status(id.to_string()), content, written)
    }

    fn code_mentions(
        &mut self,
        code: &str,
        tickets: &[ThreadTicket],
        thread_id: &Regex,
    ) -> Option<String> {
        if let Some(ticket) = tickets.iter().find(|ticket| ticket.key == code.trim()) {
            return Some(self.thread(&ticket.thread_id, &ticket.key));
        }
        let mut out = String::new();
        let mut cursor = 0;
        for id in thread_id.find_iter(code).map_while(Result::ok) {
            out.push_str(&self.code_piece(&code[cursor..id.start()]));
            out.push_str(&self.thread(id.as_str(), id.as_str()));
            cursor = id.end();
        }
        if cursor == 0 {
            return None;
        }
        out.push_str(&self.code_piece(&code[cursor..]));
        Some(out)
    }

    fn code_piece(&mut self, code: &str) -> String {
        if code.trim().is_empty() {
            code.to_string()
        } else {
            self.slots.hold_code(code.to_string())
        }
    }

    fn external(&mut self, href: String, label: &str, content: Vec<Inline>) -> String {
        if self.opts.domain_chips {
            if let Some(domain) = external_domain(&href) {
                if is_citation_label(&self.slots.restore_text(label), &href, &domain) {
                    return self.chip(href, domain, label);
                }
            }
        }
        self.hold(LinkTarget::Url(href), content, label)
    }

    fn chip(&mut self, href: String, domain: String, label: &str) -> String {
        self.hold(LinkTarget::DomainChip(href), vec![Inline::Text(domain)], label)
    }

    fn file(&mut self, link: FileLink, content: Vec<Inline>, label: &str) -> String {
        self.hold(LinkTarget::File(link), content, label)
    }

    fn file_by_name(&mut self, link: FileLink, label: &str) -> String {
        let name = vec![Inline::Text(link.basename().to_string())];
        self.file(link, name, label)
    }

    fn markdown_link(&mut self, label: &str, dest: &str) -> Option<String> {
        static REF_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)(status|artifact):(.*)$"));
        // why: transcripts saved before the rename still carry clankers-action: links.
        static ACTION_RE: LazyLock<Regex> =
            LazyLock::new(|| regex(r"^(?:roger|clankers)-action:([a-z-]+):(.+)$"));

        // why: restored before validation so an escaped scheme cannot slip through.
        let href = self.slots.restore_text(dest);
        let href = href.trim();
        if href.is_empty() {
            return None;
        }
        let content = self.slots.emphasis(label);
        if let Some(c) = REF_RE.captures(href).ok().flatten() {
            let target = c[2].trim().to_string();
            let target = if c[1].eq_ignore_ascii_case("artifact") {
                is_artifact_target(&target).then_some(LinkTarget::Artifact(target))
            } else {
                is_status_ref(&target).then_some(LinkTarget::Status(target))
            };
            return Some(match target {
                Some(target) => self.hold(target, content, label),
                None => label.to_string(),
            });
        }
        if let Some(id) = href.strip_prefix('#') {
            if !id.is_empty() && !id.contains(char::is_whitespace) {
                return Some(self.hold(LinkTarget::Anchor(id.to_string()), content, label));
            }
        }
        if let Some(c) = ACTION_RE.captures(href).ok().flatten() {
            let target = LinkTarget::Action {
                name: c[1].to_string(),
                arg: c[2].to_string(),
            };
            return Some(self.hold(target, content, label));
        }
        if is_http(href) || starts_with_ci(href, "mailto:") {
            return (!href.contains(char::is_whitespace))
                .then(|| self.external(href.to_string(), label, content));
        }
        let link = if starts_with_ci(href, "file://") {
            parse_file_link_href(href)?
        } else {
            parse_relative_file_href(href)?
        };
        let shown = self.slots.restore_text(label);
        let shown = shown.trim();
        let mut chars = shown.chars();
        let drive_path = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.next() == Some(':')
            && matches!(chars.next(), Some('/' | '\\'));
        let is_path = shown.is_empty()
            || starts_with_ci(shown, "file://")
            || shown.starts_with('/')
            || shown.starts_with("~/")
            || drive_path;
        Some(if is_path {
            self.file_by_name(link, label)
        } else {
            self.file(link, content, label)
        })
    }
}

pub(super) fn format_inline(text: &str, slots: &mut Slots, opts: &MdOptions) -> Vec<Inline> {
    static ANGLE_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"<((?:https?://|mailto:)[^\s<>]+|file:///[^<>\n]+|[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)>")
    });
    static CODE_SLOT_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"\x{FDD0}C[0-9]+\x{FDD1}"));
    static THREAD_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"(?<![\p{L}\p{N}_#\\.=/:@`-])otask_[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![\p{L}\p{N}_=/`]|-[\p{L}\p{N}]|\.[\p{L}\p{N}])")
    });
    static ISSUE_KEY_RE: LazyLock<Regex> = LazyLock::new(|| regex(ISSUE_KEY));
    static BR_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)<br\s*/?>[ \t]*\n?"));

    let mut links = LinkBuilder { slots, opts };
    let mut out = replace_links(text, true, |label, dest| {
        let src = links.slots.restore_text(dest);
        let src = sanitize_image_src(&src, opts.image_base_url, opts.resolve_image)?;
        let alt = plain_inline_text(label, links.slots);
        let node = Inline::Image {
            src,
            alt: alt.clone(),
        };
        Some(links.slots.hold('L', SlotNode::Inline(node), alt))
    });
    out = replace_links(&out, false, |label, dest| links.markdown_link(label, dest));
    if out.contains('<') {
        out = replace_all(&ANGLE_RE, &out, |c| {
            let target = &c[1];
            let href = links.slots.restore_text(target);
            if starts_with_ci(&href, "file:") {
                return match parse_file_link_href(&href) {
                    Some(link) => links.file_by_name(link, target),
                    None => c[0].to_string(),
                };
            }
            if has_control_chars(&href) {
                return c[0].to_string();
            }
            let has_scheme = is_http(&href) || starts_with_ci(&href, "mailto:");
            let href = if has_scheme { href } else { format!("mailto:{href}") };
            let mut content = Vec::new();
            links.slots.resolve(target, false, &mut content);
            links.external(href, target, content)
        });
    }
    out = replace_bare_file_urls(&out, |url| {
        parse_file_link_href(url).map(|link| links.file_by_name(link, url))
    });
    out = replace_bare_urls(&out, |url| {
        let href = links.slots.restore_text(url);
        if opts.domain_chips {
            if let Some(domain) = external_domain(&href) {
                return links.chip(href, domain, url);
            }
        }
        let mut content = Vec::new();
        links.slots.resolve(url, false, &mut content);
        links.hold(LinkTarget::Url(href), content, url)
    });
    // why: URLs are already slots by now.
    out = replace_bare_md_paths(&out, |path| {
        parse_markdown_path_ref(path)
            .map(|link| links.file(link, vec![Inline::Text(path.to_string())], path))
    });
    if out.contains(SLOT_OPEN) {
        out = replace_all(&CODE_SLOT_RE, &out, |c| {
            let code = links.slots.restore_text(&c[0]);
            match parse_markdown_path_ref(&code) {
                Some(link) => links.file(link, vec![Inline::Code(code)], &c[0]),
                None => opts
                    .thread_mentions
                    .and_then(|tickets| links.code_mentions(&code, tickets, &THREAD_ID_RE))
                    .unwrap_or_else(|| c[0].to_string()),
            }
        });
    }
    if out.contains("otask_") {
        out = replace_all(&THREAD_ID_RE, &out, |c| {
            links.thread(&c[0], &c[0])
        });
    }
    if let Some(tickets) = opts.thread_mentions.filter(|tickets| !tickets.is_empty()) {
        out = replace_all(&ISSUE_KEY_RE, &out, |c| {
            match tickets.iter().find(|ticket| ticket.key == c[0]) {
                Some(ticket) => links.thread(&ticket.thread_id, &ticket.key),
                None => c[0].to_string(),
            }
        });
    }
    if let Some(issues) = opts.issues {
        out = replace_all(&ISSUE_KEY_RE, &out, |c| {
            if !issues.team_keys.contains(&c[1].to_string()) {
                return c[0].to_string();
            }
            let key = c[0].to_string();
            let target = LinkTarget::Issue {
                href: format!("https://linear.app/{}/issue/{key}", issues.url_key),
                key: key.clone(),
            };
            links.hold(target, vec![Inline::Text(key)], &c[0])
        });
    }
    if out.contains('<') {
        out = replace_all(&BR_RE, &out, |_| "\n".to_string());
    }
    render_emphasis(&out, slots, true)
}

/// why: `\|` is how a table cell spells a literal pipe, even inside inline code.
pub(super) fn format_table_cell(cell: &str, slots: &mut Slots, opts: &MdOptions) -> Vec<Inline> {
    static CODE_SLOT_RE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"\x{FDD0}C[0-9]+\x{FDD1}"));
    let cell = replace_all(&CODE_SLOT_RE, cell, |c| {
        let code = slots.restore_text(&c[0]);
        if code.contains("\\|") {
            slots.hold_code(code.replace("\\|", "|"))
        } else {
            c[0].to_string()
        }
    });
    format_inline(&cell, slots, opts)
}
