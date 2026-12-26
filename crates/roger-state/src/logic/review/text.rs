use std::cmp::Ordering;

// why: the frontend trims with JS rules, which count a BOM as space and U+0085 as text.
pub(super) fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

pub(super) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

pub(super) fn trim_start(text: &str) -> &str {
    text.trim_start_matches(is_space)
}

pub(super) fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_space)
}

pub(super) fn is_blank(text: Option<&str>) -> bool {
    text.is_none_or(|t| trim(t).is_empty())
}

pub(super) fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_space = false;
    for c in text.chars() {
        let space = is_space(c);
        if !space {
            out.push(c);
        } else if !in_space {
            out.push(' ');
        }
        in_space = space;
    }
    out
}

pub(super) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Longest prefix of at most `max` UTF-16 units that does not split a character.
pub(super) fn utf16_prefix(text: &str, max: usize) -> &str {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        used += c.len_utf16();
        if used > max {
            return &text[..at];
        }
    }
    text
}

/// Cuts at the last space when that keeps over half of `max`, and marks the cut with an ellipsis.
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

pub(super) fn push_unique(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|v| v == value) {
        list.push(value.to_string());
    }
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

/// Stand-in for `localeCompare`: ICU's root order for ASCII, code point order beyond it.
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

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn digits(text: &str, range: std::ops::Range<usize>) -> Option<i64> {
    let part = text.get(range)?;
    part.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| part.parse().ok())?
}

pub(super) fn parse_timestamp_ms(raw: &str) -> Option<i64> {
    let text = trim(raw);
    let days = days_from_civil(
        digits(text, 0..4)?,
        digits(text, 5..7)?,
        digits(text, 8..10)?,
    );
    if text.len() == 10 {
        return Some(days * 86_400_000);
    }
    let (hour, minute, second) = (
        digits(text, 11..13)?,
        digits(text, 14..16)?,
        digits(text, 17..19)?,
    );
    let mut rest = text.get(19..)?;
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let end = fraction
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(fraction.len());
        millis = format!("{:0<3}", &fraction[..end])[..3].parse().ok()?;
        rest = &fraction[end..];
    }
    let offset_minutes = match rest.as_bytes().first() {
        None | Some(b'Z' | b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let minutes = digits(rest, 1..3)? * 60 + digits(rest, rest.len() - 2..rest.len())?;
            if *sign == b'-' {
                -minutes
            } else {
                minutes
            }
        }
        Some(_) => return None,
    };
    let seconds = days * 86_400 + hour * 3_600 + (minute - offset_minutes) * 60 + second;
    Some(seconds * 1_000 + millis)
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
