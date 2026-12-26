//! Slack's mrkdwn as a typed tree, and back.
//!
//! Parsing keeps each block's source, so blocks that were not edited serialize byte for byte.

use super::slack::SlackPerson;
use super::text::{non_empty, starts_with_ignore_case};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlackBlockKind {
    Line,
    Quote,
    List,
    Code,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlackMark {
    Bold,
    Italic,
    Strike,
}

impl SlackMark {
    fn from_char(c: char) -> Option<Self> {
        match c {
            '*' => Some(Self::Bold),
            '_' => Some(Self::Italic),
            '~' => Some(Self::Strike),
            _ => None,
        }
    }

    fn as_char(self) -> char {
        match self {
            Self::Bold => '*',
            Self::Italic => '_',
            Self::Strike => '~',
        }
    }
}

/// Text in these is what the reader sees, with Slack's entities decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlackInline {
    Text(String),
    Code(String),
    Styled {
        mark: SlackMark,
        children: Vec<SlackInline>,
    },
    /// Edited as one unit: `source` is written back as it is.
    Link {
        href: String,
        shown: String,
        source: String,
    },
    /// Edited as one unit: `source` is written back as it is.
    Mention {
        shown: String,
        source: String,
    },
}

impl SlackInline {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    fn push_shown(&self, out: &mut String) {
        match self {
            Self::Text(shown) | Self::Code(shown) => out.push_str(shown),
            Self::Link { shown, .. } | Self::Mention { shown, .. } => out.push_str(shown),
            Self::Styled { children, .. } => children.iter().for_each(|c| c.push_shown(out)),
        }
    }
}

fn shown_text(inlines: &[SlackInline]) -> String {
    let mut out = String::new();
    inlines
        .iter()
        .for_each(|inline| inline.push_shown(&mut out));
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    index: usize,
    source: String,
    joiner: &'static str,
    kind: SlackBlockKind,
    inlines: Vec<SlackInline>,
}

/// One line, or one whole code fence. A quote's `>` is not part of `inlines`; a list's bullet is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlackBlock {
    pub kind: SlackBlockKind,
    pub inlines: Vec<SlackInline>,
    origin: Option<Origin>,
}

impl SlackBlock {
    pub fn new(kind: SlackBlockKind, inlines: Vec<SlackInline>) -> Self {
        Self {
            kind,
            inlines,
            origin: None,
        }
    }

    pub fn shown_text(&self) -> String {
        shown_text(&self.inlines)
    }

    fn unedited_source(&self) -> Option<&str> {
        self.origin
            .as_ref()
            .filter(|origin| origin.kind == self.kind && origin.inlines == self.inlines)
            .map(|origin| origin.source.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char(char),
    Slot(usize),
}

impl Unit {
    fn char(self) -> Option<char> {
        match self {
            Self::Char(c) => Some(c),
            Self::Slot(_) => None,
        }
    }

    fn is_word(self) -> bool {
        self.char().is_some_and(|c| c.is_alphanumeric() || c == '_')
    }

    fn is_space(self) -> bool {
        self.char().is_some_and(char::is_whitespace)
    }
}

struct Slot {
    node: SlackInline,
    source: String,
}

fn units(text: &str) -> Vec<Unit> {
    text.chars().map(Unit::Char).collect()
}

fn starts_with(units: &[Unit], text: &str) -> bool {
    let mut rest = units.iter();
    text.chars().all(|c| rest.next() == Some(&Unit::Char(c)))
}

const ENTITIES: [(&str, char); 3] = [("&amp;", '&'), ("&lt;", '<'), ("&gt;", '>')];

fn entity_at(text: &str) -> Option<(usize, char)> {
    ENTITIES
        .iter()
        .find(|(entity, _)| text.starts_with(entity))
        .map(|(entity, c)| (entity.len(), *c))
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (len, c) = entity_at(rest).unwrap_or((1, '&'));
        out.push(c);
        rest = &rest[len..];
    }
    out + rest
}

fn source_of(units: &[Unit], slots: &[Slot]) -> String {
    let mut out = String::new();
    for unit in units {
        match unit {
            Unit::Char(c) => out.push(*c),
            Unit::Slot(index) => out.push_str(&slots[*index].source),
        }
    }
    out
}

fn hold(slots: &mut Vec<Slot>, node: SlackInline, source: String) -> Unit {
    slots.push(Slot { node, source });
    Unit::Slot(slots.len() - 1)
}

fn hold_code_spans(line: &str, slots: &mut Vec<Slot>) -> Vec<Unit> {
    let mut out = Vec::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('`') {
        out.extend(units(&rest[..open]));
        rest = &rest[open..];
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        let body = &rest[ticks..];
        let close = body
            .find('`')
            .filter(|at| ticks == 1 && *at > 0 && !body[at + 1..].starts_with('`'));
        let consumed = match close {
            Some(at) => {
                let node = SlackInline::Code(decode(&body[..at]));
                let source = rest[..at + 2].to_string();
                out.push(hold(slots, node, source));
                at + 2
            }
            None => {
                out.extend(units(&rest[..ticks]));
                ticks
            }
        };
        rest = &rest[consumed..];
    }
    out.extend(units(rest));
    out
}

fn is_id(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_link_target(text: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| starts_with_ignore_case(text, scheme) && text.len() > scheme.len())
        && !text.contains(char::is_whitespace)
}

/// Reads the inside of `<...>`. `label_source` is the label with code spans already shown as text.
fn read_token(
    head: &str,
    label: &str,
    source: &str,
    people: &[SlackPerson],
) -> Option<SlackInline> {
    let mention = |shown: String| {
        Some(SlackInline::Mention {
            shown: decode(&shown),
            source: source.to_string(),
        })
    };
    let named = |sigil: char, fallback: &str| {
        let name = label.strip_prefix(sigil).unwrap_or(label);
        mention(format!("{sigil}{}", non_empty(name).unwrap_or(fallback)))
    };
    if matches!(head, "!here" | "!channel" | "!everyone") {
        return mention(format!("@{}", &head[1..]));
    }
    if let Some(id) = head.strip_prefix('@').filter(|id| is_id(id)) {
        let known = people.iter().find(|p| p.id == id);
        return named('@', known.map_or(id, |p| &p.name));
    }
    if let Some(id) = head.strip_prefix('#').filter(|id| is_id(id)) {
        return named('#', id);
    }
    // why: editing a line escapes literal `<`, so a group ping left as text would stop notifying.
    if let Some(id) = head.strip_prefix("!subteam^") {
        return named('@', id);
    }
    if let Some(command) = head.strip_prefix('!') {
        let is_command = command.split_once('^').is_some_and(|(name, _)| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase())
        });
        if is_command {
            return mention(non_empty(label).unwrap_or(command).to_string());
        }
    }
    if !is_link_target(head) {
        return None;
    }
    let address = if starts_with_ignore_case(head, "mailto:") {
        &head["mailto:".len()..]
    } else {
        head
    };
    Some(SlackInline::Link {
        href: decode(head),
        shown: decode(non_empty(label).unwrap_or(address)),
        source: source.to_string(),
    })
}

fn hold_tokens(input: Vec<Unit>, slots: &mut Vec<Slot>, people: &[SlackPerson]) -> Vec<Unit> {
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        let is_open = input[at] == Unit::Char('<');
        let end = is_open
            .then(|| {
                input[at + 1..]
                    .iter()
                    .position(|u| matches!(u, Unit::Char('<' | '>')))
            })
            .flatten()
            .map(|offset| at + 1 + offset)
            .filter(|end| input[*end] == Unit::Char('>'));
        let Some(end) = end else {
            out.push(input[at]);
            at += 1;
            continue;
        };
        let token = &input[at..=end];
        let body = &input[at + 1..end];
        let bar = body.iter().position(|u| *u == Unit::Char('|'));
        let (head, label) = body.split_at(bar.unwrap_or(body.len()));
        let label = label.get(1..).unwrap_or_default();
        let node = if head.iter().any(|u| u.char().is_none()) {
            None
        } else {
            let source = source_of(token, slots);
            let shown_label: String = label
                .iter()
                .map(|unit| match unit {
                    Unit::Char(c) => c.to_string(),
                    Unit::Slot(index) => shown_text(std::slice::from_ref(&slots[*index].node)),
                })
                .collect();
            read_token(&source_of(head, slots), &shown_label, &source, people)
                .map(|node| (node, source))
        };
        match node {
            Some((node, source)) => out.push(hold(slots, node, source)),
            None => out.extend_from_slice(token),
        }
        at = end + 1;
    }
    out
}

// why: mirrors `restore_mentions` in the Slack backend, so the card shows exactly who gets pinged.
fn hold_names(input: Vec<Unit>, slots: &mut Vec<Slot>, people: &[SlackPerson]) -> Vec<Unit> {
    if people.is_empty() {
        return input;
    }
    let mut names: Vec<Vec<Unit>> = people.iter().map(|p| units(&p.name)).collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        let can_start = input[at] == Unit::Char('@') && (at == 0 || !input[at - 1].is_word());
        let rest = &input[at + 1..];
        let found = can_start
            .then(|| {
                names.iter().find(|name| {
                    rest.starts_with(name) && !rest.get(name.len()).is_some_and(|u| u.is_word())
                })
            })
            .flatten();
        match found {
            Some(name) => {
                let source = source_of(&input[at..at + 1 + name.len()], slots);
                let node = SlackInline::Mention {
                    shown: decode(&source),
                    source: source.clone(),
                };
                out.push(hold(slots, node, source));
                at += 1 + name.len();
            }
            None => {
                out.push(input[at]);
                at += 1;
            }
        }
    }
    out
}

fn trimmed_url_len(url: &[Unit], before: &[Unit]) -> usize {
    let mut len = url.len();
    while len > 0 {
        let Unit::Char(last) = url[len - 1] else {
            break;
        };
        let count = |c: char| url[..len].iter().filter(|u| **u == Unit::Char(c)).count();
        let trims = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '’' | '”' => true,
            ')' => count('(') < count(')'),
            ']' => count('[') < count(']'),
            '}' => count('{') < count('}'),
            '*' | '_' | '~' => before.contains(&url[len - 1]),
            _ => false,
        };
        if !trims {
            break;
        }
        len -= 1;
    }
    len
}

fn url_scheme_len(input: &[Unit]) -> Option<usize> {
    let head: String = input.iter().take(8).map_while(|u| u.char()).collect();
    ["https://", "http://"]
        .into_iter()
        .find(|scheme| starts_with_ignore_case(&head, scheme))
        .map(str::len)
}

fn hold_bare_urls(input: Vec<Unit>, slots: &mut Vec<Slot>) -> Vec<Unit> {
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        let is_inside_word = at > 0 && input[at - 1].is_word() && input[at - 1] != Unit::Char('_');
        let scheme = if is_inside_word {
            None
        } else {
            url_scheme_len(&input[at..])
        };
        let Some(scheme) = scheme else {
            out.push(input[at]);
            at += 1;
            continue;
        };
        let mut end = at + scheme;
        while end < input.len()
            && input[end]
                .char()
                .is_some_and(|c| !c.is_whitespace() && !matches!(c, '<' | '>' | '"' | '`'))
            && !starts_with(&input[end..], "&lt;")
            && !starts_with(&input[end..], "&gt;")
        {
            end += 1;
        }
        let url_end = at + trimmed_url_len(&input[at..end], &input[..at]);
        let has_host = input[at..url_end]
            .iter()
            .skip(scheme - 2)
            .any(|u| *u != Unit::Char('/'));
        if end == at + scheme || !has_host {
            out.extend_from_slice(&input[at..end]);
        } else {
            let source = source_of(&input[at..url_end], slots);
            let shown = decode(&source);
            let node = SlackInline::Link {
                href: shown.clone(),
                shown,
                source: source.clone(),
            };
            out.push(hold(slots, node, source));
            out.extend_from_slice(&input[url_end..end]);
        }
        at = end;
    }
    out
}

fn decode_units(input: Vec<Unit>) -> Vec<Unit> {
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        let entity = ENTITIES
            .iter()
            .find(|(entity, _)| starts_with(&input[at..], entity));
        match entity {
            Some((entity, c)) => {
                out.push(Unit::Char(*c));
                at += entity.len();
            }
            None => {
                out.push(input[at]);
                at += 1;
            }
        }
    }
    out
}

fn push_units(units: &[Unit], slots: &[Slot], out: &mut Vec<SlackInline>) {
    for unit in units {
        match (unit, out.last_mut()) {
            (Unit::Char(c), Some(SlackInline::Text(text))) => text.push(*c),
            (Unit::Char(c), _) => out.push(SlackInline::Text(c.to_string())),
            (Unit::Slot(index), _) => out.push(slots[*index].node.clone()),
        }
    }
}

fn can_open(text: &[Unit], at: usize) -> bool {
    let before = at.checked_sub(1).map(|i| text[i]);
    let Some(after) = text.get(at + 1) else {
        return false;
    };
    !before.is_some_and(|u| u.is_word() || u == text[at]) && *after != text[at] && !after.is_space()
}

fn can_close(text: &[Unit], at: usize) -> bool {
    let before = text[at - 1];
    !before.is_space()
        && before != text[at]
        && !text
            .get(at + 1)
            .is_some_and(|u| u.is_word() || *u == text[at])
}

fn emphasize(text: &[Unit], slots: &[Slot]) -> Vec<SlackInline> {
    let mut unclosed: Vec<SlackMark> = Vec::new();
    let mut out = Vec::new();
    let mut done = 0;
    let mut at = 0;
    while at < text.len() {
        let mark = text[at].char().and_then(SlackMark::from_char);
        let Some(mark) = mark.filter(|m| !unclosed.contains(m) && can_open(text, at)) else {
            at += 1;
            continue;
        };
        let close = (at + 2..text.len()).find(|&end| text[end] == text[at] && can_close(text, end));
        let Some(end) = close else {
            unclosed.push(mark);
            at += 1;
            continue;
        };
        push_units(&text[done..at], slots, &mut out);
        out.push(SlackInline::Styled {
            mark,
            children: emphasize(&text[at + 1..end], slots),
        });
        done = end + 1;
        at = done;
    }
    push_units(&text[done..], slots, &mut out);
    out
}

fn read_inlines(line: &str, people: &[SlackPerson]) -> Vec<SlackInline> {
    let mut slots = Vec::new();
    let text = hold_code_spans(line, &mut slots);
    let text = hold_tokens(text, &mut slots, people);
    let text = hold_names(text, &mut slots, people);
    let text = hold_bare_urls(text, &mut slots);
    emphasize(&decode_units(text), &slots)
}

fn quote_prefix_len(line: &str) -> Option<usize> {
    let marker = [">", "&gt;"].into_iter().find(|m| line.starts_with(m))?;
    Some(marker.len() + usize::from(line[marker.len()..].starts_with(' ')))
}

fn is_list_item(line: &str) -> bool {
    let item = line.trim_start_matches(' ');
    let after_number = item.trim_start_matches(|c: char| c.is_ascii_digit());
    let after_bullet = item.strip_prefix(['-', '*', '•']).or_else(|| {
        after_number
            .strip_prefix('.')
            .filter(|_| after_number.len() < item.len())
    });
    after_bullet.is_some_and(|rest| rest.starts_with(' '))
}

fn read_line(
    line: &str,
    starts_line: bool,
    people: &[SlackPerson],
) -> (SlackBlockKind, Vec<SlackInline>) {
    match quote_prefix_len(line).filter(|_| starts_line) {
        Some(prefix) => (SlackBlockKind::Quote, read_inlines(&line[prefix..], people)),
        None => {
            let kind = if starts_line && is_list_item(line) {
                SlackBlockKind::List
            } else {
                SlackBlockKind::Line
            };
            (kind, read_inlines(line, people))
        }
    }
}

const FENCE: &str = "```";

fn next_fence(text: &str, from: usize) -> Option<(usize, usize)> {
    let start = from + text[from..].find(FENCE)?;
    let first = text[start + FENCE.len()..].chars().next()?;
    let mut search = start + FENCE.len() + first.len_utf8();
    while let Some(offset) = text[search..].find(FENCE) {
        let end = search + offset + FENCE.len();
        if !text[end..].starts_with('`') {
            return Some((start, end));
        }
        search += offset + 1;
    }
    None
}

struct BlockReader<'a> {
    people: &'a [SlackPerson],
    blocks: Vec<SlackBlock>,
}

impl BlockReader<'_> {
    fn push(
        &mut self,
        kind: SlackBlockKind,
        source: &str,
        joiner: &'static str,
        inlines: Vec<SlackInline>,
    ) {
        self.blocks.push(SlackBlock {
            kind,
            inlines: inlines.clone(),
            origin: Some(Origin {
                index: self.blocks.len(),
                source: source.to_string(),
                joiner,
                kind,
                inlines,
            }),
        });
    }

    /// Adds the lines between fences and returns the joiner for the fence that follows.
    fn push_lines(&mut self, segment: &str, after_fence: bool, before_fence: bool) -> &'static str {
        if after_fence && !before_fence && segment.is_empty() {
            return "";
        }
        if before_fence && (segment.is_empty() || (after_fence && segment == "\n")) {
            return if segment.is_empty() { "" } else { "\n" };
        }
        let has_lead = after_fence && segment.starts_with('\n');
        let has_tail = before_fence && segment.ends_with('\n');
        let lines = &segment[usize::from(has_lead)..segment.len() - usize::from(has_tail)];
        for (index, line) in lines.split('\n').enumerate() {
            let joiner = if index > 0 || has_lead { "\n" } else { "" };
            let starts_line = !after_fence || joiner == "\n";
            let (kind, inlines) = read_line(line, starts_line, self.people);
            self.push(kind, line, joiner, inlines);
        }
        if has_tail {
            "\n"
        } else {
            ""
        }
    }

    fn push_fence(&mut self, source: &str, joiner: &'static str) {
        let body = &source[FENCE.len()..source.len() - FENCE.len()];
        let body = body.strip_prefix('\n').unwrap_or(body);
        let body = body.strip_suffix('\n').unwrap_or(body);
        let shown = vec![SlackInline::Text(decode(body))];
        self.push(SlackBlockKind::Code, source, joiner, shown);
    }
}

/// `people` are those the draft may mention; their `@Name` becomes a mention.
pub fn parse_slack_mrkdwn(text: &str, people: &[SlackPerson]) -> Vec<SlackBlock> {
    let mut reader = BlockReader {
        people,
        blocks: Vec::new(),
    };
    let mut cursor = 0;
    while let Some((start, end)) = next_fence(text, cursor) {
        let joiner = reader.push_lines(&text[cursor..start], cursor > 0, true);
        reader.push_fence(&text[start..end], joiner);
        cursor = end;
    }
    reader.push_lines(&text[cursor..], cursor > 0, false);
    reader.blocks
}

enum Piece<'a> {
    Char(char),
    Atom(&'a str),
}

type Line<'a> = Vec<Piece<'a>>;

fn append<'a>(lines: &mut Vec<Line<'a>>, added: Vec<Line<'a>>) {
    let mut added = added.into_iter();
    if let (Some(last), Some(first)) = (lines.last_mut(), added.next()) {
        last.extend(first);
    }
    lines.extend(added);
}

fn text_lines<'a>(text: &str) -> Vec<Line<'a>> {
    text.split('\n')
        .map(|line| line.chars().map(Piece::Char).collect())
        .collect()
}

fn wrap(line: &mut Line, mark: char, trims: bool) {
    let is_body = |piece: &Piece| !trims || !matches!(piece, Piece::Char(c) if c.is_whitespace());
    let (Some(start), Some(end)) = (
        line.iter().position(is_body),
        line.iter().rposition(is_body),
    ) else {
        return;
    };
    line.insert(end + 1, Piece::Char(mark));
    line.insert(start, Piece::Char(mark));
}

fn inline_lines<'a>(inlines: &[&'a SlackInline], active: &[SlackMark]) -> Vec<Line<'a>> {
    let mut lines: Vec<Line<'a>> = vec![Vec::new()];
    let mut at = 0;
    while at < inlines.len() {
        match inlines[at] {
            SlackInline::Text(text) => append(&mut lines, text_lines(text)),
            SlackInline::Code(text) => {
                let mut code = text_lines(text);
                code.iter_mut().for_each(|line| wrap(line, '`', false));
                append(&mut lines, code);
            }
            SlackInline::Link { source, .. } | SlackInline::Mention { source, .. } => {
                append(&mut lines, vec![vec![Piece::Atom(source)]]);
            }
            SlackInline::Styled { mark, children } => {
                let mut merged: Vec<&SlackInline> = children.iter().collect();
                // why: `*a**b*` is literal in Slack, so neighbours with the same style share one pair of markers.
                while let Some(SlackInline::Styled {
                    mark: next,
                    children,
                }) = inlines.get(at + 1)
                {
                    if next != mark {
                        break;
                    }
                    merged.extend(children);
                    at += 1;
                }
                let is_new = !active.contains(mark);
                let mut inner = active.to_vec();
                inner.push(*mark);
                let mut styled = inline_lines(&merged, &inner);
                if is_new {
                    styled
                        .iter_mut()
                        .for_each(|line| wrap(line, mark.as_char(), true));
                }
                append(&mut lines, styled);
            }
        }
        at += 1;
    }
    lines
}

// why: `<` and anything already spelled like an entity would otherwise change meaning in Slack.
fn write_escaped(line: &[Piece], out: &mut String) {
    for (at, piece) in line.iter().enumerate() {
        match piece {
            Piece::Atom(source) => out.push_str(source),
            Piece::Char('<') => out.push_str("&lt;"),
            Piece::Char('&') => {
                let next: String = line[at..]
                    .iter()
                    .take(5)
                    .map_while(|piece| match piece {
                        Piece::Char(c) => Some(*c),
                        Piece::Atom(_) => None,
                    })
                    .collect();
                out.push_str(if entity_at(&next).is_some() {
                    "&amp;"
                } else {
                    "&"
                });
            }
            Piece::Char(c) => out.push(*c),
        }
    }
}

fn write_lines(block: &SlackBlock, out: &mut String) {
    let inlines: Vec<&SlackInline> = block.inlines.iter().collect();
    for (index, line) in inline_lines(&inlines, &[]).iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if block.kind == SlackBlockKind::Quote {
            out.push_str("> ");
        }
        write_escaped(line, out);
    }
}

fn write_fence(block: &SlackBlock, out: &mut String) {
    let mut body = String::new();
    for (index, line) in text_lines(&block.shown_text()).iter().enumerate() {
        if index > 0 {
            body.push('\n');
        }
        write_escaped(line, &mut body);
    }
    let was_inline = block.origin.as_ref().is_some_and(|origin| {
        origin.kind == SlackBlockKind::Code && !origin.source.starts_with("```\n")
    });
    let edge = if was_inline && !body.is_empty() {
        ""
    } else {
        "\n"
    };
    for part in [FENCE, edge, &body, edge, FENCE] {
        out.push_str(part);
    }
}

/// Blocks that still follow the block they were parsed after keep how they were joined to it.
pub fn serialize_slack_mrkdwn(blocks: &[SlackBlock]) -> String {
    let mut out = String::new();
    for (at, block) in blocks.iter().enumerate() {
        if at > 0 {
            let previous = blocks[at - 1].origin.as_ref().map(|origin| origin.index);
            let joiner = block
                .origin
                .as_ref()
                .filter(|origin| origin.index.checked_sub(1) == previous && previous.is_some())
                .map_or("\n", |origin| origin.joiner);
            out.push_str(joiner);
        }
        match block.unedited_source() {
            Some(source) => out.push_str(source),
            None if block.kind == SlackBlockKind::Code => write_fence(block, &mut out),
            None => write_lines(block, &mut out),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use SlackBlockKind::{Code, Line, List, Quote};

    const CORPUS: [&str; 31] = [
        "",
        "\n",
        "\n\n\n",
        "plain",
        "a\n\n\nb\n",
        "*bold* _italic_ ~strike~ `code`",
        "*_both_* **not** snake_case_name 2 * 3 * 4",
        "> quoted\n>tight\n&gt; entity quote\n>\n> ",
        "- one\n* two\n• three\n12. four\n  - nested",
        "```\ncode\n```",
        "```code```",
        "```\n\ncode\n\n\n```",
        "a```x```b",
        "a ```x\ny``` b\nc",
        "```a``````b```",
        "```a```\n```b```",
        "```a```\n\n```b```\n",
        "\n```a```",
        "``` unclosed\n*bold*",
        "````a````",
        "<https://x.io|label> <https://x.io> <mailto:a@b.co|a@b.co>",
        "<!here> <!channel|channel> <!everyone> <@U1> <@U9|Bo> <#C1|general> <#C2>",
        "@Sam Smith and @Sam, @Samuel, a@Sam, @Zoë (ops)!",
        "see https://x.io/a_b?c=1&amp;d=2, (https://y.io/(z)).",
        "[label](https://x.io)",
        "&amp; &lt;b&gt; &amp;lt; & < > \"quotes\" 'single'",
        "<javascript:alert(1)> <script>alert(1)</script> <<https://x.io>>",
        "\u{a0}spaced  \t out ",
        "zero\u{200b}width",
        "`<https://x.io>` *<https://x.io|y>* `@Sam`",
        "```é```日本 ```語``` 😀 *é*",
    ];

    fn person(id: &str, name: &str) -> SlackPerson {
        SlackPerson {
            id: id.to_string(),
            name: name.to_string(),
        }
    }

    fn people() -> [SlackPerson; 3] {
        [
            person("U1", "Sam"),
            person("U2", "Sam Smith"),
            person("U3", "Zoë (ops)"),
        ]
    }

    fn parse(text: &str) -> Vec<SlackBlock> {
        parse_slack_mrkdwn(text, &people())
    }

    fn joiner(block: &SlackBlock) -> &'static str {
        block.origin.as_ref().unwrap().joiner
    }

    fn source(blocks: &[SlackBlock]) -> String {
        blocks
            .iter()
            .map(|b| format!("{}{}", joiner(b), b.origin.as_ref().unwrap().source))
            .collect()
    }

    /// Writes the tree as compact tags, so expectations stay readable.
    fn tags(inlines: &[SlackInline]) -> String {
        inlines
            .iter()
            .map(|inline| match inline {
                SlackInline::Text(text) => text.clone(),
                SlackInline::Code(text) => format!("[code {text}]"),
                SlackInline::Styled { mark, children } => {
                    let name = match mark {
                        SlackMark::Bold => "b",
                        SlackMark::Italic => "i",
                        SlackMark::Strike => "s",
                    };
                    format!("[{name} {}]", tags(children))
                }
                SlackInline::Link { href, shown, .. } => format!("[a {href} {shown}]"),
                SlackInline::Mention { shown, .. } => format!("[at {shown}]"),
            })
            .collect()
    }

    fn shown(text: &str) -> String {
        let blocks: Vec<String> = parse(text).iter().map(|b| tags(&b.inlines)).collect();
        blocks.join("|")
    }

    fn collect(
        inlines: &[SlackInline],
        pick: &dyn Fn(&SlackInline) -> Option<String>,
    ) -> Vec<String> {
        inlines
            .iter()
            .flat_map(|inline| match inline {
                SlackInline::Styled { children, .. } => collect(children, pick),
                other => pick(other).into_iter().collect(),
            })
            .collect()
    }

    fn hrefs(text: &str) -> Vec<String> {
        collect(&parse(text)[0].inlines, &|inline| match inline {
            SlackInline::Link { href, .. } => Some(href.clone()),
            _ => None,
        })
    }

    fn mentions(text: &str) -> Vec<String> {
        collect(&parse(text)[0].inlines, &|inline| match inline {
            SlackInline::Mention { shown, .. } => Some(shown.clone()),
            _ => None,
        })
    }

    fn plain(text: &str) -> Vec<SlackInline> {
        vec![SlackInline::text(text)]
    }

    fn styled(mark: SlackMark, children: Vec<SlackInline>) -> SlackInline {
        SlackInline::Styled { mark, children }
    }

    fn written(inlines: Vec<SlackInline>) -> String {
        serialize_slack_mrkdwn(&[SlackBlock::new(Line, inlines)])
    }

    #[test]
    fn keeps_every_byte_of_the_source() {
        for text in CORPUS {
            assert_eq!(source(&parse(text)), text);
        }
    }

    #[test]
    fn keeps_every_byte_of_randomly_assembled_drafts() {
        let atoms = [
            "a",
            " ",
            "\n",
            "```",
            "`",
            "*",
            "_",
            "~",
            ">",
            "<",
            "|",
            "- ",
            "&amp;",
            "@Sam",
            "https://x.io",
        ];
        let mut seed: u64 = 7;
        let mut next = || {
            seed = seed * 48271 % 2_147_483_647;
            seed as usize
        };
        for _ in 0..2000 {
            let len = next() % 16;
            let text: String = (0..len).map(|_| atoms[next() % atoms.len()]).collect();
            let blocks = parse(&text);
            assert_eq!(source(&blocks), text);
            assert_eq!(serialize_slack_mrkdwn(&blocks), text);
        }
    }

    #[test]
    fn splits_lines_quotes_lists_and_fences() {
        let blocks = parse("a\n> q\n- l\n```\nc\n```\n\nz");
        let kinds: Vec<_> = blocks.iter().map(|b| (b.kind, joiner(b))).collect();
        assert_eq!(
            kinds,
            [
                (Line, ""),
                (Quote, "\n"),
                (List, "\n"),
                (Code, "\n"),
                (Line, "\n"),
                (Line, "\n")
            ]
        );
        let texts: Vec<_> = blocks.iter().map(SlackBlock::shown_text).collect();
        assert_eq!(texts, ["a", "q", "- l", "c", "", "z"]);

        let entity = parse("&gt;q");
        assert_eq!(
            (entity[0].kind, tags(&entity[0].inlines)),
            (Quote, "q".into())
        );
        let inline: Vec<_> = parse("a```x```> b")
            .iter()
            .map(|b| (b.kind, joiner(b)))
            .collect();
        assert_eq!(inline, [(Line, ""), (Code, ""), (Line, "")]);
    }

    #[test]
    fn formats_emphasis_the_way_slack_does() {
        assert_eq!(shown("*b* _i_ ~s~"), "[b b] [i i] [s s]");
        assert_eq!(
            shown("*_x_* _*y*_ ~*z w*~"),
            "[b [i x]] [i [b y]] [s [b z w]]"
        );
        assert_eq!(shown("(*a*), \"_b_\"."), "([b a]), \"[i b]\".");
        for literal in [
            "**bold**",
            "__init__",
            "~~x~~",
            "snake_case_name",
            "2 * 3 * 4",
            "a*b*c",
            "* a *",
            "*open",
        ] {
            assert_eq!(shown(literal), literal);
        }
        assert_eq!(shown("*a\nb*"), "*a|b*");
        assert_eq!(shown("* item *bold*"), "* item [b bold]");
    }

    #[test]
    fn formats_nothing_inside_code() {
        assert_eq!(
            shown("`*a* <!here> @Sam https://x.io &lt;`"),
            "[code *a* <!here> @Sam https://x.io <]"
        );
        assert_eq!(shown("```*a* &amp; <b>```"), "*a* & <b>");
        assert_eq!(shown("``` `a`"), "``` [code a]");
    }

    #[test]
    fn a_fence_hides_one_newline_at_each_end() {
        assert_eq!(shown("```\n\na\n\n```"), "\na\n");
        assert_eq!(shown("```\n```"), "");
    }

    #[test]
    fn links_only_http_https_and_mailto() {
        let source = "<https://x.io/?a=1&amp;b=2|A &amp; B>";
        assert_eq!(
            parse(source)[0].inlines,
            [SlackInline::Link {
                href: "https://x.io/?a=1&b=2".to_string(),
                shown: "A & B".to_string(),
                source: source.to_string(),
            }]
        );
        assert_eq!(shown("<mailto:a@b.co>"), "[a mailto:a@b.co a@b.co]");
        for bad in [
            "<javascript:alert(1)>",
            "<data:text/html,x|y>",
            "<ftp://x.io>",
            "&lt;x&gt;",
        ] {
            assert!(hrefs(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn bare_urls_link_without_trailing_punctuation() {
        assert_eq!(
            hrefs("https://x.io/a. https://x.io/b, (https://x.io/c) https://x.io/(d)!"),
            [
                "https://x.io/a",
                "https://x.io/b",
                "https://x.io/c",
                "https://x.io/(d)"
            ]
        );
        assert_eq!(shown("_https://x.io_"), "[i [a https://x.io https://x.io]]");
        assert_eq!(
            hrefs("[l](https://x.io/e) https://x.io/f_"),
            ["https://x.io/e", "https://x.io/f_"]
        );
        assert!(hrefs("http://... foohttps://x.io").is_empty());
    }

    #[test]
    fn shows_mentions_and_names_the_backend_will_restore() {
        assert_eq!(
            mentions("<!here> <!channel|x> <!everyone> <@U1> <@U9|Bo> <@U9> <#C1|general>"),
            [
                "@here",
                "@channel",
                "@everyone",
                "@Sam",
                "@Bo",
                "@U9",
                "#general"
            ]
        );
        assert_eq!(
            mentions("@Sam Smith, @Sam! @Zoë (ops)"),
            ["@Sam Smith", "@Sam", "@Zoë (ops)"]
        );
        assert!(mentions("@Samuel x@Sam é@Sam _@Sam @Nobody").is_empty());
        assert_eq!(tags(&parse_slack_mrkdwn("@Sam", &[])[0].inlines), "@Sam");
        assert_eq!(shown("*@Sam*"), "[b [at @Sam]]");
    }

    #[test]
    fn hostile_text_stays_text() {
        for text in [
            "<script>alert(1)</script>",
            "<img src=x onerror=alert(1)>",
            "<https://x.io/\"onmouseover=\"alert(1)|<img>>",
            "https://x.io/\"onmouseover=\"alert(1)",
            "<https://x.io|\"><img src=x>",
            "<@U1|<img>>",
            "<#C1|\"onclick=\"x>",
            "```</pre><img src=x>```",
            "`</code><img>`",
            "\u{fdd0}L0\u{fdd1} <https://x.io> \u{fdd0}C9\u{fdd1}",
        ] {
            let blocks = parse(text);
            assert_eq!(source(&blocks), text);
            for href in hrefs(text) {
                assert_eq!(href.trim_end_matches('/'), "https://x.io", "{text}");
            }
        }
    }

    #[test]
    fn an_untouched_draft_is_written_back_byte_for_byte() {
        for text in CORPUS {
            assert_eq!(serialize_slack_mrkdwn(&parse(text)), text);
        }
    }

    #[test]
    fn a_touched_draft_displays_the_same() {
        let shape = |blocks: &[SlackBlock]| -> Vec<(SlackBlockKind, String)> {
            blocks.iter().map(|b| (b.kind, tags(&b.inlines))).collect()
        };
        for text in CORPUS {
            let original = parse(text);
            let mut touched = original.clone();
            for block in &mut touched {
                block.inlines.push(SlackInline::text(""));
                assert_eq!(block.unedited_source(), None);
            }
            let written = serialize_slack_mrkdwn(&touched);
            assert_eq!(shape(&parse(&written)), shape(&original), "{text}");
        }
    }

    #[test]
    fn other_blocks_stay_identical_when_one_changes() {
        let text = ">tight\n&gt; x &amp; y\n**lit**\na ```x``` b\n<https://x.io|l>\nlast";
        let mut blocks = parse(text);
        blocks[2].inlines = plain("changed");
        let once = text.replace("**lit**", "changed");
        assert_eq!(serialize_slack_mrkdwn(&blocks), once);
        blocks[5].inlines = plain(" b!");
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            once.replace("``` b", "``` b!")
        );
    }

    #[test]
    fn writes_formatting_added_in_the_editor() {
        use SlackMark::{Bold, Italic, Strike};
        assert_eq!(
            written(vec![
                styled(Bold, plain("hello ")),
                styled(Italic, plain(" wor")),
                styled(Strike, plain("ld")),
            ]),
            "*hello*  _wor_~ld~"
        );
        assert_eq!(
            written(vec![styled(Bold, vec![styled(Bold, plain("a"))])]),
            "*a*"
        );
        assert_eq!(
            written(vec![styled(Bold, plain("a")), styled(Bold, plain("b"))]),
            "*ab*"
        );
        assert_eq!(
            written(vec![
                SlackInline::text("x"),
                styled(Bold, Vec::new()),
                styled(Bold, plain(" ")),
                SlackInline::Code(String::new()),
                SlackInline::text("yz"),
            ]),
            "x yz"
        );
        assert_eq!(
            written(vec![styled(Bold, vec![styled(Italic, plain("a"))])]),
            "*_a_*"
        );
        assert_eq!(written(vec![styled(Bold, plain("a\nb"))]), "*a*\n*b*");
        assert_eq!(written(vec![SlackInline::Code("a*b".to_string())]), "`a*b`");
        assert_eq!(written(plain("typed *x* _y_")), "typed *x* _y_");
    }

    #[test]
    fn splitting_a_line_keeps_the_rest_joined() {
        let mut blocks = parse("- one two\n> quote\n```x```tail");
        blocks[0].inlines = plain("- one");
        blocks.insert(1, SlackBlock::new(List, plain("two")));
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            "- one\ntwo\n> quote\n```x```tail"
        );
        blocks.insert(3, blocks[2].clone());
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            "- one\ntwo\n> quote\n> quote\n```x```tail"
        );
        blocks.push(SlackBlock::new(Line, Vec::new()));
        blocks.push(SlackBlock::new(Line, plain("end")));
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            "- one\ntwo\n> quote\n> quote\n```x```tail\n\nend"
        );
    }

    #[test]
    fn mentions_and_links_are_removed_or_kept_whole() {
        let mut blocks = parse("hi @Sam Smith and <!here>\nnext @Sam");
        blocks[0].inlines.remove(1);
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            "hi  and <!here>\nnext @Sam"
        );
        blocks[0].inlines.push(SlackInline::text(" <3 &"));
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            "hi  and <!here> &lt;3 &\nnext @Sam"
        );
    }

    #[test]
    fn typed_text_is_escaped_so_it_displays_as_typed() {
        for (typed, expected) in [
            ("a < b > c & d", "a &lt; b > c & d"),
            ("&lt; &gt; &amp;", "&amp;lt; &amp;gt; &amp;amp;"),
            ("<!channel>", "&lt;!channel>"),
        ] {
            assert_eq!(written(plain(typed)), expected);
            assert_eq!(shown(expected), typed);
        }
        assert_eq!(
            written(vec![SlackInline::text("&"), SlackInline::text("lt;")]),
            "&amp;lt;"
        );
    }

    #[test]
    fn code_blocks_keep_their_fence_style() {
        for (text, body, expected) in [
            ("a ```x``` b", "y < z", "a ```y &lt; z``` b"),
            ("```\nx\n```", "y", "```\ny\n```"),
            ("```\nx\n```", "a\n", "```\na\n\n```"),
            ("```x```", "y\nz", "```y\nz```"),
            ("```x```", "", "```\n\n```"),
        ] {
            let mut blocks = parse(text);
            let code = blocks.iter_mut().find(|b| b.kind == Code).unwrap();
            code.inlines = plain(body);
            assert_eq!(serialize_slack_mrkdwn(&blocks), expected);
        }
        assert_eq!(
            serialize_slack_mrkdwn(&[SlackBlock::new(Code, plain("new"))]),
            "```\nnew\n```"
        );
    }

    #[test]
    fn blocks_come_and_go_around_a_mid_line_fence() {
        let without = |index: usize| {
            let mut blocks = parse("a```x```b");
            blocks.remove(index);
            serialize_slack_mrkdwn(&blocks)
        };
        assert_eq!(without(1), "a\nb");
        assert_eq!(without(0), "```x```b");
        let with_new = |index: usize| {
            let mut blocks = parse("a```x```b");
            blocks.insert(index, SlackBlock::new(Line, plain("new")));
            serialize_slack_mrkdwn(&blocks)
        };
        assert_eq!(with_new(1), "a\nnew\n```x```b");
        assert_eq!(with_new(0), "new\na```x```b");
        assert_eq!(serialize_slack_mrkdwn(&[]), "");
    }

    #[test]
    fn every_line_of_an_edited_quote_is_quoted() {
        let quote = SlackBlock::new(Quote, plain("a\nb\nc"));
        assert_eq!(serialize_slack_mrkdwn(&[quote]), "> a\n> b\n> c");
    }

    #[test]
    fn a_group_ping_survives_an_edit_to_its_line() {
        let mut blocks = parse("Hi <!subteam^S01|@ops> team");
        assert_eq!(blocks[0].shown_text(), "Hi @ops team");
        blocks[0].inlines.push(SlackInline::text("!"));
        assert_eq!(
            serialize_slack_mrkdwn(&blocks),
            "Hi <!subteam^S01|@ops> team!"
        );
    }
}
