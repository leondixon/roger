pub fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    find_ignore_case(haystack, needle, 0).is_some()
}

pub fn find_ignore_case(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let (hay, needle) = (haystack.as_bytes(), needle.as_bytes());
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len())
        .find(|&at| hay[at..at + needle.len()].eq_ignore_ascii_case(needle))
}

pub fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

pub fn ends_with_ignore_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.as_bytes()[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn contains_delimited(haystack: &str, word: &str, joins: impl Fn(u8) -> bool) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(at) = find_ignore_case(haystack, word, from) {
        let end = at + word.len();
        if (at == 0 || !joins(bytes[at - 1])) && (end == bytes.len() || !joins(bytes[end])) {
            return true;
        }
        from = at + 1;
    }
    false
}

pub fn contains_word(haystack: &str, word: &str) -> bool {
    contains_delimited(haystack, word, is_word_byte)
}

pub fn contains_any_word(haystack: &str, words: &[&str]) -> bool {
    words.iter().any(|word| contains_word(haystack, word))
}

pub fn contains_between_letters(haystack: &str, word: &str) -> bool {
    contains_delimited(haystack, word, |b| b.is_ascii_alphabetic())
}

pub fn slugify(label: &str) -> String {
    let mut slug = String::with_capacity(label.len());
    for ch in label.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The longest prefix of at most `max` UTF-16 units, the unit the old app's limits count in.
pub fn utf16_prefix(text: &str, max: usize) -> &str {
    let mut units = 0;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > max
        })
        .map_or(text.len(), |(at, _)| at);
    &text[..end]
}

pub fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

pub fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn non_empty(text: &str) -> Option<&str> {
    (!text.is_empty()).then_some(text)
}

pub fn trimmed(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).and_then(non_empty)
}
