use super::text::{collapse_and_trim, collapse_spaces, is_space, trim_end, trim_start};
use std::cmp::Reverse;
use std::ops::Range;

/// A quoted passage and the text around it, so it can be found again after a re-render.
/// Offsets are bytes into the text it was taken from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RangeAnchor {
    pub exact_text: String,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub prefix: String,
    pub suffix: String,
}

const NORMALIZED_CONTEXT_CHARS: usize = 64;

fn common_suffix(a: impl Iterator<Item = char>, b: &str) -> usize {
    a.zip(b.chars().rev()).take_while(|(a, b)| a == b).count()
}

fn common_prefix(a: impl Iterator<Item = char>, b: &str) -> usize {
    a.zip(b.chars()).take_while(|(a, b)| a == b).count()
}

fn context_score(full: &str, at: &Range<usize>, prefix: &str, suffix: &str) -> usize {
    common_suffix(full[..at.start].chars().rev(), prefix)
        + common_prefix(full[at.end..].chars(), suffix)
}

fn normalized_context_score(full: &str, at: &Range<usize>, prefix: &str, suffix: &str) -> usize {
    let window = |context: &str| NORMALIZED_CONTEXT_CHARS.max(context.chars().count() * 2);
    let before_start = full[..at.start]
        .char_indices()
        .rev()
        .take(window(prefix))
        .last()
        .map_or(at.start, |(i, _)| i);
    let after_end = full[at.end..]
        .char_indices()
        .nth(window(suffix))
        .map_or(full.len(), |(i, _)| at.end + i);
    let before = collapse_spaces(&full[before_start..at.start]);
    let after = collapse_spaces(&full[at.end..after_end]);
    let prefix = collapse_spaces(prefix);
    let suffix = collapse_spaces(suffix);
    common_suffix(trim_end(&before).chars().rev(), trim_end(&prefix))
        + common_prefix(trim_start(&after).chars(), trim_start(&suffix))
}

fn best_candidate(
    candidates: Vec<Range<usize>>,
    anchor: &RangeAnchor,
    score: impl Fn(&Range<usize>) -> usize,
) -> Option<Range<usize>> {
    if candidates.len() < 2 {
        return candidates.into_iter().next();
    }
    // why: `min_by_key` keeps the first of equal candidates, as the earliest match should win.
    candidates.into_iter().min_by_key(|at| {
        let distance = anchor.start.map_or(0, |start| at.start.abs_diff(start));
        (Reverse(score(at)), distance)
    })
}

fn overlapping_matches(text: &str, needle: &str) -> Vec<usize> {
    let step = needle.chars().next().map_or(1, char::len_utf8);
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(needle) {
        found.push(from + at);
        from += at + step;
    }
    found
}

/// Text with whitespace runs as one space, and the source range of every byte of it.
fn normalized_map(full: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::with_capacity(full.len());
    let mut sources = Vec::with_capacity(full.len());
    let mut chars = full.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let mut end = start + c.len_utf8();
        if is_space(c) {
            while let Some((at, space)) = chars.next_if(|(_, c)| is_space(*c)) {
                end = at + space.len_utf8();
            }
            if !text.is_empty() && end < full.len() {
                text.push(' ');
                sources.push(start..end);
            }
        } else {
            text.push(c);
            sources.extend(std::iter::repeat_n(start..end, c.len_utf8()));
        }
    }
    (text, sources)
}

/// Byte range of an anchored passage in `full`: its stored offsets if they still hold, else the
/// occurrence with the best matching context, else the same ignoring whitespace changes.
pub fn resolve_text_range(full: &str, anchor: &RangeAnchor) -> Option<Range<usize>> {
    if full.is_empty() || anchor.exact_text.is_empty() {
        return None;
    }
    if let (Some(start), Some(end)) = (anchor.start, anchor.end) {
        if full.get(start..end) == Some(anchor.exact_text.as_str()) {
            return Some(start..end);
        }
    }

    let exact: Vec<_> = overlapping_matches(full, &anchor.exact_text)
        .into_iter()
        .map(|at| at..at + anchor.exact_text.len())
        .collect();
    if !exact.is_empty() {
        return best_candidate(exact, anchor, |at| {
            context_score(full, at, &anchor.prefix, &anchor.suffix)
        });
    }

    let target = collapse_and_trim(&anchor.exact_text);
    if target.is_empty() {
        return None;
    }
    let (text, sources) = normalized_map(full);
    let normalized = overlapping_matches(&text, &target)
        .into_iter()
        .map(|at| sources[at].start..sources[at + target.len() - 1].end)
        .collect();
    best_candidate(normalized, anchor, |at| {
        normalized_context_score(full, at, &anchor.prefix, &anchor.suffix)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(exact: &str, offsets: Option<(usize, usize)>, context: [&str; 2]) -> RangeAnchor {
        RangeAnchor {
            exact_text: exact.to_string(),
            start: offsets.map(|(start, _)| start),
            end: offsets.map(|(_, end)| end),
            prefix: context[0].to_string(),
            suffix: context[1].to_string(),
        }
    }

    #[test]
    fn returns_stored_offsets_when_they_still_match() {
        assert_eq!(
            resolve_text_range(
                "Alpha beta gamma delta",
                &anchor("beta gamma", Some((6, 16)), ["Alpha ", " delta"])
            ),
            Some(6..16)
        );
    }

    #[test]
    fn picks_a_shifted_match_by_its_context() {
        let full =
            "prefix-A target suffix-A ... prefix-B target suffix-B ... prefix-C target suffix-C";
        let start = full.find("prefix-B target").unwrap() + "prefix-B ".len();
        assert_eq!(
            resolve_text_range(
                full,
                &anchor("target", Some((10, 16)), ["prefix-B ", " suffix-B"])
            ),
            Some(start..start + "target".len())
        );
    }

    #[test]
    fn falls_back_to_the_closest_of_identical_contexts() {
        let full = "item repeat end  item repeat end  item repeat end";
        let third = full.rfind("repeat").unwrap();
        assert_eq!(
            resolve_text_range(
                full,
                &anchor("repeat", Some((third + 1, third + 7)), ["item ", " end"])
            ),
            Some(third..third + "repeat".len())
        );
    }

    #[test]
    fn picks_the_first_match_without_context_or_offsets() {
        assert_eq!(
            resolve_text_range("foo bar foo bar", &anchor("foo", None, ["", ""])),
            Some(0..3)
        );
    }

    #[test]
    fn matches_across_whitespace_changes() {
        let full = "Intro paragraph.\n\nFirst   line\n  second\tline   tail.";
        let range = resolve_text_range(
            full,
            &anchor(
                "First line second line",
                Some((0, 22)),
                ["Intro paragraph. ", " tail."],
            ),
        )
        .unwrap();
        assert_eq!(&full[range], "First   line\n  second\tline");
    }

    #[test]
    fn uses_context_in_the_whitespace_fallback() {
        let full = "One: foo   bar! Two: foo\n\tbar?";
        let range = resolve_text_range(full, &anchor("foo bar", None, ["Two: ", "?"])).unwrap();
        assert_eq!(&full[range], "foo\n\tbar");
    }

    #[test]
    fn returns_none_without_a_match() {
        assert_eq!(
            resolve_text_range(
                "Completely different text",
                &anchor("missing phrase", Some((0, 14)), ["", ""])
            ),
            None
        );
    }

    #[test]
    fn is_safe_on_multibyte_text_and_stale_offsets() {
        let full = "é “naïve”  plan — é";
        let range = resolve_text_range(full, &anchor("“naïve” plan", Some((1, 9)), ["é ", ""]));
        assert_eq!(&full[range.unwrap()], "“naïve”  plan");
        assert_eq!(
            resolve_text_range("éé", &anchor("é", Some((1, 2)), ["é", ""])),
            Some(2..4)
        );
    }
}
