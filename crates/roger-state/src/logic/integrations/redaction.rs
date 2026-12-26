use super::text::{is_word_byte, starts_with_ignore_case};

const REDACTED: &str = "[redacted]";

fn redact_assignments(
    text: &str,
    is_secret_name: impl Fn(&str) -> bool,
    ends_value: impl Fn(char) -> bool,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(offset) = text[at..].find('=') {
        let equals = at + offset;
        at = equals + 1;
        let name = text[copied..equals]
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .next()
            .unwrap_or_default();
        let value = text[at..].find(&ends_value).unwrap_or(text.len() - at);
        if value > 0 && is_secret_name(name) {
            out.push_str(&text[copied..at]);
            out.push_str(REDACTED);
            at += value;
            copied = at;
        }
    }
    out.push_str(&text[copied..]);
    out
}

fn redact_bearer(text: &str, ignore_case: bool, in_value: impl Fn(char) -> bool) -> String {
    const WORD: &str = "Bearer";
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(offset) = text[at..].find(['B', 'b']) {
        let start = at + offset;
        at = start + 1;
        let is_word = if ignore_case {
            starts_with_ignore_case(&text[start..], WORD)
        } else {
            text[start..].starts_with(WORD)
        };
        if !is_word || (start > 0 && is_word_byte(text.as_bytes()[start - 1])) {
            continue;
        }
        let after = &text[start + WORD.len()..];
        let value = after.trim_start();
        let len = value.find(|c| !in_value(c)).unwrap_or(value.len());
        if value.len() < after.len() && len > 0 {
            out.push_str(&text[copied..start]);
            out.push_str("Bearer ");
            out.push_str(REDACTED);
            at = text.len() - value.len() + len;
            copied = at;
        }
    }
    out.push_str(&text[copied..]);
    out
}

fn ends_url(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')')
}

/// Length of the `:line:column` that ends a stack frame's URL.
fn position_len(text: &str) -> usize {
    let mut rest = text;
    for _ in 0..2 {
        let digits = rest.trim_end_matches(|c: char| c.is_ascii_digit());
        match digits.strip_suffix(':') {
            Some(before) if digits.len() < rest.len() => rest = before,
            _ => break,
        }
    }
    text.len() - rest.len()
}

fn drop_query_strings(text: &str) -> String {
    const STARTS: [&str; 6] = ["http://", "https://", "ws://", "wss://", "file://", "/api/"];
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(offset) = text[at..].find('?') {
        let question = at + offset;
        at = question + 1;
        let path = text[copied..question]
            .rsplit(|c| ends_url(c) || c == '?')
            .next()
            .unwrap_or_default();
        if !STARTS.iter().any(|start| path.contains(start)) {
            continue;
        }
        let end = text[at..].find(ends_url).map_or(text.len(), |len| at + len);
        let next = text[end..].chars().next();
        let position = if next.is_none_or(|c| c.is_whitespace() || c == ')') {
            position_len(&text[at..end])
        } else {
            0
        };
        out.push_str(&text[copied..question]);
        copied = end - position;
        at = end;
    }
    out.push_str(&text[copied..]);
    out
}

/// Removes query strings, tokens and bearer values from text the app itself produced.
pub fn redact(text: &str) -> String {
    let text = drop_query_strings(text);
    let text = redact_assignments(
        &text,
        |name| matches!(name.rsplit('-').next(), Some("token" | "pt")),
        |c| c == '&' || ends_url(c),
    );
    redact_bearer(&text, false, |c| {
        !c.is_whitespace() && !matches!(c, '"' | '\'' | ',' | '}')
    })
}

fn drop_web_queries(text: &str) -> String {
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'');
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(offset) = text[at..].find('?') {
        let question = at + offset;
        at = question + 1;
        let path = text[copied..question]
            .rsplit(|c| ends(c) || c == '?')
            .next()
            .unwrap_or_default();
        let is_url = ["http://", "https://"].iter().any(|scheme| {
            path.find(scheme)
                .is_some_and(|start| start + scheme.len() < path.len())
        });
        if is_url {
            out.push_str(&text[copied..question]);
            at = text[at..].find(ends).map_or(text.len(), |len| at + len);
            copied = at;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Stricter than `redact`, for backend output: also removes the given secrets and any `…token=`.
pub fn redact_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        out = out.replace(secret.as_str(), REDACTED);
    }
    let out = drop_web_queries(&out);
    let out = redact_assignments(
        &out,
        |name| {
            let name = name.to_ascii_lowercase();
            name.ends_with("token") || name.rsplit('-').next() == Some("pt")
        },
        |c| c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ';' | ')'),
    );
    redact_bearer(&out, true, |c| {
        c.is_ascii_alphanumeric() || "_.~+/=-".contains(c)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_query_strings_and_tokens() {
        assert_eq!(
            redact("GET http://127.0.0.1:47821/api/ws?token=abc failed"),
            "GET http://127.0.0.1:47821/api/ws failed"
        );
        assert_eq!(
            redact("at load (http://localhost:4000/src/a.ts?t=171:12:5)"),
            "at load (http://localhost:4000/src/a.ts:12:5)"
        );
        assert_eq!(
            redact("token=abc&pt=def Authorization: Bearer ghi.jkl"),
            "token=[redacted]&pt=[redacted] Authorization: Bearer [redacted]"
        );
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "really? yes",
            "auth_token=x is another name",
            "a Bearer",
            "é=1 Forbearer x",
        ] {
            assert_eq!(redact(text), text);
        }
        assert_eq!(redact("/api/x?a?b=1\" and"), "/api/x\" and");
    }

    #[test]
    fn backend_output_also_loses_known_secrets() {
        let out = redact_secrets(
            "token=abc123 ?auth_token=zzz&pt=p9&x=1 Authorization: Bearer ey.J-_x raw=deadbeef http://127.0.0.1:47821/api/x?secret=1 script=ok",
            &["deadbeef".to_string(), String::new()],
        );
        assert_eq!(
            out,
            "token=[redacted] ?auth_token=[redacted]&pt=[redacted]&x=1 Authorization: Bearer [redacted] raw=[redacted] http://127.0.0.1:47821/api/x script=ok"
        );
    }
}
