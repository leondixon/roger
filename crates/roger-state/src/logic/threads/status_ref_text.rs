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

pub fn is_artifact_target(text: &str) -> bool {
    let is_short_name = (1..=40).contains(&text.len())
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    is_short_name || text.strip_prefix("oart_").is_some_and(is_ref_name)
}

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
