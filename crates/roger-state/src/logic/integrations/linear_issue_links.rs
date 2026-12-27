use crate::logic::threads::status_ref_text::{
    is_artifact_target, is_status_ref, strip_status_refs,
};
use roger_protocol::LinearWorkspace;
use std::ops::Range;

fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn team_of(key: &str) -> &str {
    key.rsplit_once('-').map_or("", |(team, _)| team)
}

/// why: only keys of a known team link, so `UTF-8` or `SHA-256` stay text.
pub fn issue_url(key: &str, workspace: Option<&LinearWorkspace>) -> Option<String> {
    let workspace = workspace?;
    let team = team_of(key);
    workspace
        .team_keys
        .iter()
        .any(|known| known == team)
        .then(|| {
            format!(
                "https://linear.app/{}/issue/{key}",
                url_encode(&workspace.url_key)
            )
        })
}

fn can_precede_key(before: &str) -> bool {
    let mut previous = before.chars().rev();
    match previous.next() {
        None => true,
        Some('/') => previous.next().is_some_and(|c| c.is_ascii_digit()),
        Some(c) => !c.is_alphanumeric() && !matches!(c, '_' | '#' | '\\' | '.' | '=' | '-'),
    }
}

fn can_follow_key(after: &str) -> bool {
    let mut next = after.chars();
    match next.next() {
        None => true,
        Some('-' | '.') => !next.next().is_some_and(char::is_alphanumeric),
        Some('/') => !next.next().is_some_and(char::is_lowercase),
        Some(c) => !c.is_alphanumeric() && !matches!(c, '_' | '='),
    }
}

fn key_len(text: &str) -> Option<usize> {
    let team = text
        .bytes()
        .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        .count();
    let number = text.get(team..)?.strip_prefix('-')?;
    let digits = number.bytes().take_while(u8::is_ascii_digit).count();
    (text.starts_with(|c: char| c.is_ascii_uppercase())
        && (2..=10).contains(&team)
        && digits > 0
        && can_follow_key(&number[digits..]))
    .then_some(team + 1 + digits)
}

fn find_issue_keys(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = text[at..].find(|c: char| c.is_ascii_uppercase()) {
        let start = at + offset;
        let len = key_len(&text[start..]).filter(|_| can_precede_key(&text[..start]));
        if let Some(len) = len {
            found.push(start..start + len);
        }
        at = start + len.unwrap_or(1);
    }
    found
}

/// why: `text` must already have code, links and URLs taken out, as Markdown rendering does.
pub fn replace_issue_keys(
    text: &str,
    workspace: Option<&LinearWorkspace>,
    mut to_link: impl FnMut(&str, &str) -> String,
) -> String {
    split_keys(text, workspace)
        .iter()
        .map(|segment| match &segment.href {
            Some(href) => to_link(&segment.text, href),
            None => segment.text.clone(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSegment {
    pub text: String,
    pub href: Option<String>,
}

fn split_keys(text: &str, workspace: Option<&LinearWorkspace>) -> Vec<TextSegment> {
    let mut segments = Vec::new();
    let mut cursor = 0;
    let plain = |range: Range<usize>| TextSegment {
        text: text[range].to_string(),
        href: None,
    };
    for range in find_issue_keys(text) {
        let Some(href) = issue_url(&text[range.clone()], workspace) else {
            continue;
        };
        if range.start > cursor {
            segments.push(plain(cursor..range.start));
        }
        cursor = range.end;
        segments.push(TextSegment {
            text: text[range].to_string(),
            href: Some(href),
        });
    }
    if cursor < text.len() {
        segments.push(plain(cursor..text.len()));
    }
    segments
}

pub fn split_issue_keys(text: &str, workspace: Option<&LinearWorkspace>) -> Vec<TextSegment> {
    split_keys(&strip_status_refs(text), workspace)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusSegment {
    pub text: String,
    pub status_ref: Option<String>,
    pub artifact: Option<String>,
}

fn link_name_len(text: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        match text[at..].chars().next()? {
            ']' => return Some(at),
            '\n' => return None,
            '\\' => {
                let escaped = text[at + 1..].chars().next().filter(|c| *c != '\n')?;
                at += 1 + escaped.len_utf8();
            }
            '[' => {
                let inner = &text[at + 1..];
                let end = inner.find(['[', ']', '\n'])?;
                inner[end..].strip_prefix(']')?;
                at += end + 2;
            }
            c => at += c.len_utf8(),
        }
    }
}

/// why: `status_get` escapes link names, because titles may contain brackets.
fn unescape_link_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        let escaped = if c == '\\' {
            chars.next_if(|next| matches!(next, '\\' | '[' | ']'))
        } else {
            None
        };
        out.push(escaped.unwrap_or(c));
    }
    out
}

fn status_link(text: &str) -> Option<(usize, StatusSegment)> {
    let body = text.strip_prefix('[')?;
    let (name, rest) = body.split_at(link_name_len(body)?);
    let destination = rest.strip_prefix("](")?.trim_start();
    let (is_artifact, target) = match destination.strip_prefix("artifact:") {
        Some(target) => (true, target),
        None => (false, destination.strip_prefix("status:")?),
    };
    let end = target.find(['(', ')', '\n'])?;
    let after = target[end..].strip_prefix(')')?;
    let target = target[..end].trim();
    let known = |is_known: fn(&str) -> bool| is_known(target).then(|| target.to_string());
    let segment = StatusSegment {
        text: unescape_link_name(name),
        status_ref: (!is_artifact).then(|| known(is_status_ref)).flatten(),
        artifact: is_artifact.then(|| known(is_artifact_target)).flatten(),
    };
    Some((text.len() - after.len(), segment))
}

const THREAD_ID_LEN: usize = "otask_00000000-0000-0000-0000-000000000000".len();

fn bare_thread_id<'a>(before: &str, text: &'a str) -> Option<&'a str> {
    let id = text.get(..THREAD_ID_LEN)?;
    let is_uuid = id
        .strip_prefix("otask_")?
        .bytes()
        .enumerate()
        .all(|(at, b)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                matches!(b, b'0'..=b'9' | b'a'..=b'f')
            }
        });
    let is_joined = before
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || "_#\\.=/:@`-".contains(c));
    let mut next = text[THREAD_ID_LEN..].chars();
    let continues = match next.next() {
        None => false,
        Some('-' | '.') => next.next().is_some_and(char::is_alphanumeric),
        Some(c) => c.is_alphanumeric() || "_=/`".contains(c),
    };
    (is_uuid && !is_joined && !continues).then_some(id)
}

pub fn split_status_refs(text: &str, workspace: Option<&LinearWorkspace>) -> Vec<StatusSegment> {
    let mut segments = Vec::new();
    let push_plain = |segments: &mut Vec<StatusSegment>, plain: &str| {
        segments.extend(
            split_keys(plain, workspace)
                .into_iter()
                .map(|part| StatusSegment {
                    status_ref: part.href.map(|_| part.text.clone()),
                    text: part.text,
                    artifact: None,
                }),
        );
    };
    let mut cursor = 0;
    let mut at = 0;
    while let Some(offset) = text[at..].find(['[', 'o']) {
        at += offset;
        let rest = &text[at..];
        let token = status_link(rest).or_else(|| {
            let id = bare_thread_id(&text[..at], rest)?;
            let segment = StatusSegment {
                text: id.to_string(),
                status_ref: Some(id.to_string()),
                artifact: None,
            };
            Some((id.len(), segment))
        });
        let Some((len, segment)) = token else {
            at += 1;
            continue;
        };
        push_plain(&mut segments, &text[cursor..at]);
        segments.push(segment);
        at += len;
        cursor = at;
    }
    push_plain(&mut segments, &text[cursor..]);
    segments
}
