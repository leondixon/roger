use std::borrow::Cow;

fn is_ref_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn is_thread_ref(text: &str) -> bool {
    text.strip_prefix("otask_").is_some_and(is_ref_name)
}

fn is_linear_ref(text: &str) -> bool {
    let Some((team, number)) = text.split_once('-') else {
        return false;
    };
    // why: the backend rejects a whole batch over one number it cannot parse.
    (2..=10).contains(&team.len())
        && team.starts_with(|c: char| c.is_ascii_uppercase())
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && (1..=9).contains(&number.len())
        && number.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_status_ref(text: &str) -> bool {
    is_thread_ref(text) || is_linear_ref(text)
}

/// A full artifact id, or the short name an agent gave the artifact.
pub fn is_artifact_target(text: &str) -> bool {
    let is_short_name = (1..=40).contains(&text.len())
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    is_short_name || text.strip_prefix("oart_").is_some_and(is_ref_name)
}

/// Length of the name at the start of `text`, up to the bracket that closes it.
fn link_name_len(text: &str) -> Option<usize> {
    let mut index = 0;
    loop {
        let c = text[index..].chars().next()?;
        match c {
            ']' => return Some(index),
            '\n' => return None,
            '\\' => {
                let escaped = text[index + 1..].chars().next().filter(|c| *c != '\n')?;
                index += 1 + escaped.len_utf8();
            }
            '[' => {
                let inner = &text[index + 1..];
                let end = inner.find(['[', ']', '\n'])?;
                if !inner[end..].starts_with(']') {
                    return None;
                }
                index += end + 2;
            }
            _ => index += c.len_utf8(),
        }
    }
}

fn status_link(text: &str) -> Option<(&str, usize)> {
    let name_start = text.strip_prefix('[')?;
    let name = &name_start[..link_name_len(name_start)?];
    let dest = name_start[name.len()..].strip_prefix("](")?.trim_start();
    let target = dest
        .strip_prefix("status:")
        .or_else(|| dest.strip_prefix("artifact:"))?;
    let end = target.find(['(', ')', '\n'])?;
    let rest = target[end..].strip_prefix(')')?;
    Some((name, text.len() - rest.len()))
}

fn push_unescaped(out: &mut String, name: &str) {
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        let escaped = (c == '\\')
            .then(|| chars.next_if(|next| matches!(next, '\\' | '[' | ']')))
            .flatten();
        out.push(escaped.unwrap_or(c));
    }
}

/// Text with each `[name](status:…)` and `[name](artifact:…)` link reduced to its name.
pub fn strip_status_refs(text: &str) -> Cow<'_, str> {
    if !text.contains("](") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let skipped = match status_link(rest) {
            Some((name, len)) => {
                push_unescaped(&mut out, name);
                len
            }
            None => {
                out.push('[');
                1
            }
        };
        rest = &rest[skipped..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "otask_0f8a1c2e-1234-4abc-9def-0123456789ab";

    #[test]
    fn stripping_keeps_only_the_names() {
        let text = format!("[A](status:{ID}), [b [c]](status:ENG-1) [d](https://x.test)");
        assert_eq!(strip_status_refs(&text), "A, b [c] [d](https://x.test)");
        assert_eq!(
            strip_status_refs("Déjà [vu 😀](status:ENG-1) é"),
            "Déjà vu 😀 é"
        );
    }

    #[test]
    fn names_escaped_by_status_get_read_as_the_real_title() {
        let link = format!(r"[Fix \[mock\] a\] in C:\\tmp](status:{ID})");
        let text = format!("See {link}.");
        assert_eq!(strip_status_refs(&text), r"See Fix [mock] a] in C:\tmp.");
    }

    #[test]
    fn an_invalid_target_leaves_only_the_name() {
        for target in ["nope", "", "javascript:alert"] {
            let text = format!("See [Orbit](status:{target}) now.");
            assert_eq!(strip_status_refs(&text), "See Orbit now.");
        }
    }

    #[test]
    fn an_unfinished_link_stays_as_written() {
        for text in [
            "[a](status:ENG-1",
            "[a\nb](status:ENG-1)",
            "[a",
            "](",
            "[a [b](status:x",
        ] {
            assert_eq!(strip_status_refs(text), text);
        }
        assert_eq!(strip_status_refs("[x [a](status:ENG-1)"), "[x a");
    }

    #[test]
    fn artifact_links_show_their_words() {
        let link = "[Orbit mock. Second pass](artifact:orbit)";
        assert_eq!(
            strip_status_refs(&format!("See {link}.")),
            "See Orbit mock. Second pass."
        );
    }

    #[test]
    fn recognises_status_refs() {
        for good in [ID, "ENG-12", "A1-1", "ENG-123456789"] {
            assert!(is_status_ref(good), "{good}");
        }
        for bad in [
            "nope",
            "",
            "otask_",
            "otask_a b",
            "eng-1",
            "E-1",
            "ENG-1234567890",
            "ENG-",
        ] {
            assert!(!is_status_ref(bad), "{bad}");
        }
    }

    #[test]
    fn recognises_artifact_targets() {
        for good in ["events-board", "oart_1a-B", "notes", "7"] {
            assert!(is_artifact_target(good), "{good}");
        }
        let long = "x".repeat(41);
        for bad in [
            "",
            "Board",
            "-board",
            "a b",
            "src/app.ts",
            "notes.md",
            &long,
            "oart_",
        ] {
            assert!(!is_artifact_target(bad), "{bad}");
        }
    }

    #[test]
    fn titles_from_agents_show_only_the_name() {
        let link = "[Orbit mock](status:otask_orbit)";
        for (text, shown) in [
            (format!("Review {link}"), "Review Orbit mock"),
            (link.to_owned(), "Orbit mock"),
            (format!("Ship {link}?"), "Ship Orbit mock?"),
            (
                format!("Decision sent: Wait for {link}"),
                "Decision sent: Wait for Orbit mock",
            ),
        ] {
            assert_eq!(strip_status_refs(&text), shown);
        }
    }
}
