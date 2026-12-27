pub(super) use crate::logic::text::{
    collapse_spaces, is_space, parse_timestamp_ms, trim, trim_end, trim_start, utf16_len,
    utf16_prefix,
};
use std::cmp::Ordering;

pub(super) fn is_blank(text: Option<&str>) -> bool {
    text.is_none_or(|t| trim(t).is_empty())
}

pub(super) fn trim_at_word_boundary(text: &str, max: usize) -> Option<String> {
    let clean = trim(text);
    if utf16_len(clean) <= max {
        return None;
    }
    let slice = utf16_prefix(clean, max.saturating_sub(1).max(1));
    let cut = match slice.rfind(' ') {
        Some(at) if utf16_len(&slice[..at]) >= max * 55 / 100 => &slice[..at],
        _ => slice,
    };
    let cut = cut.trim_end_matches([',', ';', ':', '-', '–', '—']);
    Some(format!("{}…", trim_end(cut)))
}

pub(super) fn normalize_posix(raw: &str) -> String {
    let slashed = trim(raw).replace('\\', "/");
    let relative = slashed.strip_prefix("./").unwrap_or(&slashed);
    relative.trim_end_matches('/').to_string()
}

pub(super) fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

const COLLATION_ORDER: &str =
    "\t\n\u{b}\u{c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";

fn collation_rank(c: char) -> u32 {
    let lower = c.to_lowercase().next().unwrap_or(c);
    match COLLATION_ORDER.find(lower) {
        Some(at) if lower.is_ascii() => at as u32,
        _ => 0x1000 + lower as u32,
    }
}

/// why: stands in for `localeCompare`: ICU's root order for ASCII, code point order beyond it.
pub(super) fn compare_labels(a: &str, b: &str) -> Ordering {
    let ranks = a
        .chars()
        .map(collation_rank)
        .cmp(b.chars().map(collation_rank));
    ranks.then_with(|| {
        let case = |c: char| c.is_uppercase();
        a.chars().map(case).cmp(b.chars().map(case))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_sort_like_locale_compare() {
        let mut labels = vec!["b", "B", "a", "_x", "-x", "A1", "a 1", "10", "Zed", "é"];
        labels.sort_by(|a, b| compare_labels(a, b));
        assert_eq!(
            labels,
            ["_x", "-x", "10", "a", "a 1", "A1", "b", "B", "Zed", "é"]
        );
    }

    #[test]
    fn utf16_prefix_never_splits_a_character() {
        assert_eq!(utf16_prefix("a🦀b", 2), "a");
        assert_eq!(utf16_prefix("a🦀b", 3), "a🦀");
        assert_eq!(utf16_prefix("é—", 9), "é—");
    }

    #[test]
    fn timestamps_parse_fractions_and_offsets() {
        assert_eq!(parse_timestamp_ms("1970-01-02T00:00:00Z"), Some(86_400_000));
        assert_eq!(
            parse_timestamp_ms("2026-12-20T07:00:00.123456+00:00"),
            parse_timestamp_ms("2026-12-20T09:00:00.123+02:00")
        );
        assert_eq!(parse_timestamp_ms("2026-12-20"), Some(1_797_724_800_000));
        assert_eq!(parse_timestamp_ms("soon"), None);
    }
}
