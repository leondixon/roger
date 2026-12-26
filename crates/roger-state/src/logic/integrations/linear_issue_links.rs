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

/// Only keys of a known team link, so `UTF-8` or `SHA-256` stay text; without a workspace nothing does.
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

/// Rejects keys that are part of a path, branch name, file name, anchor or query string.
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

/// `text` must already have code, links and URLs taken out, as Markdown rendering does.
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

/// For plain-text titles, which are not Markdown.
pub fn split_issue_keys(text: &str, workspace: Option<&LinearWorkspace>) -> Vec<TextSegment> {
    split_keys(&strip_status_refs(text), workspace)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusSegment {
    pub text: String,
    /// The thread or issue whose live status shows beside the text.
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

/// `status_get` escapes these in the links it hands out, because titles may contain brackets.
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

/// A full thread id in prose, not one that is part of a path, URL, file name or code.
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

/// Like `split_issue_keys`, for text that shows a live status beside what it names.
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

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "otask_0f8a1c2e-1234-4abc-9def-0123456789ab";

    fn workspace() -> LinearWorkspace {
        LinearWorkspace {
            url_key: "acme".to_string(),
            team_keys: vec!["ENG".to_string(), "ABC".to_string()],
        }
    }

    fn linked_keys(text: &str) -> Vec<String> {
        split_issue_keys(text, Some(&workspace()))
            .into_iter()
            .filter(|segment| segment.href.is_some())
            .map(|segment| segment.text)
            .collect()
    }

    fn plain(text: &str) -> StatusSegment {
        StatusSegment {
            text: text.to_string(),
            ..StatusSegment::default()
        }
    }

    fn with_status(text: &str, status_ref: &str) -> StatusSegment {
        StatusSegment {
            status_ref: Some(status_ref.to_string()),
            ..plain(text)
        }
    }

    #[test]
    fn nothing_links_until_the_workspace_is_known() {
        assert_eq!(issue_url("ENG-123", None), None);
        assert_eq!(
            issue_url("ENG-123", Some(&workspace())).as_deref(),
            Some("https://linear.app/acme/issue/ENG-123")
        );
        assert_eq!(issue_url("SHA-256", Some(&workspace())), None);
    }

    #[test]
    fn links_keys_in_prose() {
        assert_eq!(
            linked_keys("ENG-178 (ENG-125), **ABC-700** and ENG-178/ENG-149. @ENG-65's notes"),
            ["ENG-178", "ENG-125", "ABC-700", "ENG-178", "ENG-149", "ENG-65"]
        );
    }

    #[test]
    fn leaves_paths_branches_files_and_other_codes_alone() {
        for text in [
            "https://linear.app/acme/issue/ENG-1/title",
            "feature/ENG-1",
            "ENG-1-add-thing",
            "docs/ENG-1.md",
            "[jump](#ENG-1)",
            "colour #ENG-1",
            "UTF-8 and SHA-256",
            "eng-1",
            "éENG-1 ENG-1é",
        ] {
            assert!(linked_keys(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn splits_a_title_into_text_and_links() {
        let segment = |text: &str, href: Option<&str>| TextSegment {
            text: text.to_string(),
            href: href.map(str::to_string),
        };
        assert_eq!(
            split_issue_keys("Plan ENG-178: after UTF-8", Some(&workspace())),
            [
                segment("Plan ", None),
                segment("ENG-178", Some("https://linear.app/acme/issue/ENG-178")),
                segment(": after UTF-8", None)
            ]
        );
    }

    #[test]
    fn replaces_known_keys_only() {
        let mut encoded = workspace();
        encoded.url_key = "a b/é".to_string();
        assert_eq!(
            replace_issue_keys("ENG-1, UTF-8", Some(&encoded), |key, href| format!(
                "<{key}|{href}>"
            )),
            "<ENG-1|https://linear.app/a%20b%2F%C3%A9/issue/ENG-1>, UTF-8"
        );
    }

    #[test]
    fn separates_what_gets_a_status_chip() {
        let text = format!("Wait for [Orbit](status:{ID}), ENG-2 and {ID} [x](status:bad)");
        assert_eq!(
            split_status_refs(&text, Some(&workspace())),
            [
                plain("Wait for "),
                with_status("Orbit", ID),
                plain(", "),
                with_status("ENG-2", "ENG-2"),
                plain(" and "),
                with_status(ID, ID),
                plain(" "),
                plain("x")
            ]
        );
    }

    #[test]
    fn bracketed_names_are_unescaped() {
        let text = format!("[Fix \\[é\\] [ENG-1] now](status:{ID})");
        assert_eq!(
            split_status_refs(&text, Some(&workspace())),
            [with_status("Fix [é] [ENG-1] now", ID)]
        );
    }

    #[test]
    fn ids_inside_paths_urls_and_files_stay_text() {
        for text in [
            format!("/tmp/{ID}"),
            format!("https://x.test/{ID}"),
            format!("{ID}.json"),
            format!("{ID}-old"),
            format!("`{ID}`"),
            format!("{ID}0"),
        ] {
            assert_eq!(split_status_refs(&text, None), [plain(&text)]);
        }
        assert_eq!(
            split_status_refs(&format!("{ID}."), None),
            [with_status(ID, ID), plain(".")]
        );
    }

    #[test]
    fn artifact_links_keep_their_target() {
        let link = "[Orbit mock. Second pass](artifact:orbit)";
        let shown: String = split_issue_keys(link, None)
            .into_iter()
            .map(|segment| segment.text)
            .collect();
        assert_eq!(shown, "Orbit mock. Second pass");
        assert_eq!(
            split_status_refs(&format!("In {link}"), None),
            [
                plain("In "),
                StatusSegment {
                    artifact: Some("orbit".to_string()),
                    ..plain("Orbit mock. Second pass")
                }
            ]
        );
    }

    #[test]
    fn a_malformed_target_leaves_only_the_name() {
        let long = "x".repeat(41);
        for target in [
            "",
            "Board",
            "-board",
            "a b",
            "src/app.ts",
            "notes.md",
            &long,
            "oart_",
        ] {
            let link = format!("[the board](artifact:{target})");
            assert_eq!(split_status_refs(&link, None), [plain("the board")]);
        }
        for target in ["nope", "", "otask_a b"] {
            let link = format!("[Orbit](status:{target})");
            assert_eq!(split_status_refs(&link, None), [plain("Orbit")]);
        }
    }
}
