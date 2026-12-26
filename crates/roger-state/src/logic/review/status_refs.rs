use super::text::is_space;
use std::borrow::Cow;
use std::ops::Range;

pub(super) struct StatusRef {
    pub range: Range<usize>,
    /// Link text between the brackets, or `None` for a bare thread id.
    pub name: Option<Range<usize>>,
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Length of link text that may hold escapes and one level of nested brackets.
fn link_name_len(text: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        at += match c {
            ']' => return Some(at),
            '\n' => return None,
            '\\' => {
                let escaped = text[at + 1..]
                    .chars()
                    .next()
                    .filter(|c| !is_line_break(*c))?;
                1 + escaped.len_utf8()
            }
            '[' => {
                let inner = text[at + 1..].find(['[', ']', '\n'])?;
                if !text[at + 1 + inner..].starts_with(']') {
                    return None;
                }
                inner + 2
            }
            c => c.len_utf8(),
        };
    }
    None
}

/// Matches `[name](status:target)` or `[name](artifact:target)` at the start of `text`.
fn match_link(text: &str) -> Option<(usize, usize)> {
    let name = link_name_len(text.strip_prefix('[')?)?;
    let target = text[1 + name..].strip_prefix("](")?;
    let target = target.trim_start_matches(is_space);
    let target = target
        .strip_prefix("status:")
        .or_else(|| target.strip_prefix("artifact:"))?;
    let end = target.find(['(', ')', '\n'])?;
    let rest = target[end..].strip_prefix(')')?;
    Some((text.len() - rest.len(), name))
}

const THREAD_ID_PREFIX: &str = "otask_";
const THREAD_ID_GROUPS: [usize; 5] = [8, 4, 4, 4, 12];

fn match_bare_thread_id(text: &str, at: usize) -> Option<usize> {
    let mut rest = text[at..].strip_prefix(THREAD_ID_PREFIX)?;
    for (group, len) in THREAD_ID_GROUPS.into_iter().enumerate() {
        if group > 0 {
            rest = rest.strip_prefix('-')?;
        }
        let hex = rest.get(..len)?;
        if !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        rest = &rest[len..];
    }
    let glued_before = text[..at].chars().next_back().is_some_and(|c| {
        c.is_alphanumeric()
            || matches!(
                c,
                '_' | '#' | '\\' | '.' | '=' | '/' | ':' | '@' | '`' | '-'
            )
    });
    let mut after = rest.chars();
    let glued_after = match after.next() {
        Some('-' | '.') => after.next().is_some_and(char::is_alphanumeric),
        Some(c) => c.is_alphanumeric() || matches!(c, '_' | '=' | '/' | '`'),
        None => false,
    };
    (!glued_before && !glued_after).then_some(text.len() - rest.len() - at)
}

fn scan(text: &str, with_bare_ids: bool) -> Vec<StatusRef> {
    let mut refs = Vec::new();
    let mut at = 0;
    while let Some(step) = text[at..].find(['[', 'o']) {
        at += step;
        if let Some((len, name)) = match_link(&text[at..]) {
            refs.push(StatusRef {
                range: at..at + len,
                name: Some(at + 1..at + 1 + name),
            });
            at += len;
        } else if let Some(len) = match_bare_thread_id(text, at).filter(|_| with_bare_ids) {
            refs.push(StatusRef {
                range: at..at + len,
                name: None,
            });
            at += len;
        } else {
            at += 1;
        }
    }
    refs
}

/// Status and artifact links plus bare thread ids, in order.
pub(super) fn find_status_refs(text: &str) -> Vec<StatusRef> {
    scan(text, true)
}

pub(super) fn find_status_links(text: &str) -> Vec<StatusRef> {
    scan(text, false)
}

fn unescape_link_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next @ ('\\' | '[' | ']')) if c == '\\' => {
                out.push(*next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// Replaces each status or artifact link with its name.
pub(super) fn strip_status_refs(text: &str) -> Cow<'_, str> {
    let links = find_status_links(text);
    if links.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for link in links {
        out.push_str(&text[cursor..link.range.start]);
        if let Some(name) = link.name {
            out.push_str(&unescape_link_name(&text[name]));
        }
        cursor = link.range.end;
    }
    out.push_str(&text[cursor..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "otask_0f8a1c2e-1234-4abc-9def-0123456789ab";

    #[test]
    fn plain_text_shows_the_words_of_a_link() {
        assert_eq!(
            strip_status_refs("See [Orbit mock. Second pass](artifact:orbit)."),
            "See Orbit mock. Second pass."
        );
        assert_eq!(
            strip_status_refs("[a \\[b\\] [c]](status:ENG-1)"),
            "a [b] [c]"
        );
        assert_eq!(
            strip_status_refs("[docs](https://x.test)"),
            "[docs](https://x.test)"
        );
    }

    #[test]
    fn bare_ids_count_only_when_they_stand_alone() {
        assert_eq!(find_status_refs(&format!("({ID}), {ID}.")).len(), 2);
        for glued in [
            format!("src/{ID}"),
            format!("{ID}.json"),
            format!("{ID}-x"),
            format!("`{ID}`"),
        ] {
            assert!(find_status_refs(&glued).is_empty(), "{glued}");
        }
    }
}
