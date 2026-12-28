use serde_json::Value;
use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

const MIN_SECRET_CHARS: usize = 8;

#[derive(Clone)]
struct Pattern {
    needle: String,
    name: String,
}

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
    rank: usize,
}

#[derive(Clone, Default)]
pub struct SecretRedactor {
    patterns: Arc<Vec<Pattern>>,
}

impl fmt::Debug for SecretRedactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.patterns.iter().map(|p| p.name.as_str()).collect();
        f.debug_struct("SecretRedactor")
            .field("names", &names)
            .finish_non_exhaustive()
    }
}

impl SecretRedactor {
    pub fn new<I, N, V>(secrets: I) -> Self
    where
        I: IntoIterator<Item = (N, V)>,
        N: AsRef<str>,
        V: AsRef<str>,
    {
        Self::default().with(secrets)
    }

    pub fn with<I, N, V>(&self, secrets: I) -> Self
    where
        I: IntoIterator<Item = (N, V)>,
        N: AsRef<str>,
        V: AsRef<str>,
    {
        let mut added: Vec<Pattern> = Vec::new();
        for (name, value) in secrets {
            let value = value.as_ref();
            // why: shells drop the trailing newline of a key file when they substitute it.
            for form in [value, value.trim()] {
                if form.chars().count() < MIN_SECRET_CHARS {
                    continue;
                }
                let quoted = Value::from(form).to_string();
                for needle in [form, &quoted[1..quoted.len() - 1]] {
                    let known = self.patterns.iter().chain(&added).any(|p| p.needle == needle);
                    if !known {
                        added.push(Pattern {
                            needle: needle.to_string(),
                            name: name.as_ref().to_string(),
                        });
                    }
                }
            }
        }
        if added.is_empty() {
            return self.clone();
        }
        added.extend(self.patterns.iter().cloned());
        added.sort_by_key(|p| std::cmp::Reverse(p.needle.len()));
        Self {
            patterns: Arc::new(added),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let spans = self.spans(text);
        if spans.is_empty() {
            return Cow::Borrowed(text);
        }
        Cow::Owned(self.replace(text, &spans))
    }

    pub fn redact_string(&self, text: &mut String) -> bool {
        let Cow::Owned(redacted) = self.redact(text) else {
            return false;
        };
        *text = redacted;
        true
    }

    pub fn redact_json(&self, value: &mut Value) -> bool {
        if self.is_empty() {
            return false;
        }
        match value {
            Value::String(text) => self.redact_string(text),
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |changed, item| self.redact_json(item) | changed),
            Value::Object(map) => {
                let mut changed = false;
                for item in map.values_mut() {
                    changed |= self.redact_json(item);
                }
                if map.keys().any(|key| !self.spans(key).is_empty()) {
                    *map = std::mem::take(map)
                        .into_iter()
                        .map(|(mut key, item)| {
                            self.redact_string(&mut key);
                            (key, item)
                        })
                        .collect();
                    changed = true;
                }
                changed
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        }
    }

    pub fn redact_body(&self, body: &str) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        match serde_json::from_str::<Value>(body) {
            Ok(mut parsed) => self.redact_json(&mut parsed).then(|| parsed.to_string()),
            Err(_) => match self.redact(body) {
                Cow::Owned(redacted) => Some(redacted),
                Cow::Borrowed(_) => None,
            },
        }
    }

    fn spans(&self, text: &str) -> Vec<Span> {
        let mut found = Vec::new();
        for (rank, pattern) in self.patterns.iter().enumerate() {
            let mut from = 0;
            while let Some(at) = text[from..].find(&pattern.needle) {
                let start = from + at;
                found.push(Span {
                    start,
                    end: start + pattern.needle.len(),
                    rank,
                });
                from = start + text[start..].chars().next().map_or(1, char::len_utf8);
            }
        }
        found.sort_by_key(|span| (span.start, span.rank));
        let mut merged: Vec<Span> = Vec::with_capacity(found.len());
        for span in found {
            match merged.last_mut() {
                Some(last) if span.start < last.end => {
                    last.end = last.end.max(span.end);
                    last.rank = last.rank.min(span.rank);
                }
                _ => merged.push(span),
            }
        }
        merged
    }

    fn replace(&self, text: &str, spans: &[Span]) -> String {
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        for span in spans {
            out.push_str(&text[copied..span.start]);
            out.push_str("[secret:");
            out.push_str(&self.patterns[span.rank].name);
            out.push(']');
            copied = span.end;
        }
        out.push_str(&text[copied..]);
        out
    }

    fn partial_tail_start(&self, text: &str) -> usize {
        let bytes = text.as_bytes();
        self.patterns
            .iter()
            .filter_map(|pattern| {
                let needle = pattern.needle.as_bytes();
                let from = bytes.len().saturating_sub(needle.len() - 1);
                (from..bytes.len()).find(|&at| needle.starts_with(&bytes[at..]))
            })
            .min()
            .unwrap_or(bytes.len())
    }
}

#[derive(Default)]
pub struct StreamRedactor {
    held: String,
}

impl StreamRedactor {
    pub fn push(&mut self, redactor: &SecretRedactor, chunk: String) -> String {
        if redactor.is_empty() && self.held.is_empty() {
            return chunk;
        }
        self.held.push_str(&chunk);
        let mut spans = redactor.spans(&self.held);
        let mut cut = redactor.partial_tail_start(&self.held);
        if let Some(span) = spans.iter().find(|s| s.start < cut && cut < s.end) {
            cut = span.start;
        }
        spans.retain(|s| s.end <= cut);
        let ready = redactor.replace(&self.held[..cut], &spans);
        self.held.drain(..cut);
        ready
    }

    pub fn flush(&mut self, redactor: &SecretRedactor) -> String {
        let held = std::mem::take(&mut self.held);
        redactor.redact(&held).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FAKE: &str = "fake-tök€n-0123456789";

    fn stream(redactor: &SecretRedactor, chunks: &[&str]) -> (Vec<String>, String) {
        let mut stream = StreamRedactor::default();
        let mut parts: Vec<String> = chunks
            .iter()
            .map(|chunk| stream.push(redactor, (*chunk).to_string()))
            .collect();
        parts.push(stream.flush(redactor));
        let joined = parts.concat();
        (parts, joined)
    }

    fn boundaries(text: &str) -> Vec<usize> {
        (0..=text.len()).filter(|&i| text.is_char_boundary(i)).collect()
    }

    #[test]
    fn a_value_split_anywhere_is_redacted() {
        let redactor = SecretRedactor::new([("FAKE_KEY", FAKE)]);
        let text = format!("é before {FAKE} after ✓ fake-");
        let expected = "é before [secret:FAKE_KEY] after ✓ fake-";
        for &first in &boundaries(&text) {
            let (_, two) = stream(&redactor, &[&text[..first], &text[first..]]);
            assert_eq!(two, expected, "split at {first}");
            for &second in boundaries(&text).iter().filter(|&&s| s >= first) {
                let chunks = [&text[..first], &text[first..second], &text[second..]];
                let (parts, three) = stream(&redactor, &chunks);
                assert_eq!(three, expected, "split at {first} and {second}");
                assert!(parts.iter().all(|part| !part.contains("tök€n")));
            }
        }
    }

    #[test]
    fn overlapping_secrets_leave_no_part_of_either() {
        let redactor = SecretRedactor::new([
            ("SHORT", "abcdefgh"),
            ("LONG", "abcdefghijkl"),
            ("CROSS", "ghijklmnop"),
        ]);
        assert_eq!(redactor.redact("<abcdefghijkl>"), "<[secret:LONG]>");
        assert_eq!(redactor.redact("<abcdefgh>"), "<[secret:SHORT]>");
        assert_eq!(redactor.redact("<abcdefghijklmnop>"), "<[secret:LONG]>");
        let text = "<abcdefghijklmnop> abcdefgh";
        for split in boundaries(text) {
            let (_, joined) = stream(&redactor, &[&text[..split], &text[split..]]);
            assert_eq!(joined, "<[secret:LONG]> [secret:SHORT]", "split at {split}");
        }

        let repeating = SecretRedactor::new([("LOOP", "abcabcab")]);
        let (_, joined) = stream(&repeating, &["x abcabcab", "cabcab y"]);
        assert_eq!(joined, "x [secret:LOOP] y");
    }

    #[test]
    fn text_that_cannot_start_a_secret_is_not_delayed() {
        let none = SecretRedactor::default();
        let (parts, _) = stream(&none, &["fake-", "tök€n", "✓"]);
        assert_eq!(parts, ["fake-", "tök€n", "✓", ""]);

        let redactor = SecretRedactor::new([("FAKE_KEY", FAKE)]);
        let (parts, _) = stream(&redactor, &["hello ", "wörld", " fak", "ir"]);
        assert_eq!(parts, ["hello ", "wörld", " ", "fakir", ""]);
    }

    #[test]
    fn short_values_are_skipped() {
        let redactor = SecretRedactor::new([("PIN", "1234567"), ("WIDE", "€€€€€€€"), ("PAD", "  ab    ")]);
        assert_eq!(redactor.redact("1234567 €€€€€€€"), "1234567 €€€€€€€");
        assert_eq!(redactor.redact("ab    cd"), "ab    cd");
    }

    #[test]
    fn json_escaped_and_nested_values_are_redacted() {
        let pem = "-----BEGIN FAKE-----\nnot\"a\\key\n-----END FAKE-----\n";
        let redactor = SecretRedactor::new([("FAKE_PEM", pem)]);
        let encoded = serde_json::to_string(&json!({ "key": pem })).unwrap();
        assert_eq!(redactor.redact(&encoded), r#"{"key":"[secret:FAKE_PEM]"}"#);
        assert_eq!(redactor.redact(pem.trim()), "[secret:FAKE_PEM]");

        let redactor = redactor.with([("FAKE_KEY", FAKE)]);
        let mut value = json!({ FAKE: [1, { "out": format!("got {FAKE}") }], "pem": pem });
        assert!(redactor.redact_json(&mut value));
        assert_eq!(
            value,
            json!({ "[secret:FAKE_KEY]": [1, { "out": "got [secret:FAKE_KEY]" }], "pem": "[secret:FAKE_PEM]" })
        );
        assert!(!redactor.redact_json(&mut value));
        assert_eq!(redactor.redact_body(r#"{ "a": "b" }"#), None);
    }

    #[test]
    fn debug_lists_names_only() {
        let redactor = SecretRedactor::new([("FAKE_KEY", FAKE)]);
        let shown = format!("{redactor:?}");
        assert!(shown.contains("FAKE_KEY") && !shown.contains(FAKE));
    }
}
