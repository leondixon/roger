use std::borrow::Cow;

// why: JS `\s` and `trim` include the BOM and exclude NEL, unlike `char::is_whitespace`.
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

pub(super) fn is_blank(text: &str) -> bool {
    text.chars().all(is_space)
}

pub(super) fn non_empty(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !t.is_empty())
}

pub(super) fn normalize_newlines(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

pub(super) fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.chars() {
        if is_space(c) {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out
}

pub(super) fn collapse_and_trim(text: &str) -> String {
    collapse_spaces(trim(text))
}

pub(super) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The longest prefix that fits in `max` UTF-16 units without splitting a character.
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

pub(super) fn ellipsize(text: &str, max: usize) -> String {
    if utf16_len(text) <= max {
        return text.to_string();
    }
    let cut = max.saturating_sub(1).max(1);
    format!("{}…", trim_end(utf16_prefix(text, cut)))
}

/// Cuts `text` to `cut` units, backing up to a word when that keeps more than 60% of `max`.
pub(super) fn ellipsize_at_word(text: &str, cut: usize, max: usize, trailing: &[char]) -> String {
    let slice = trim_end(utf16_prefix(text, cut));
    let clipped = match slice.rfind(' ') {
        Some(at) if utf16_len(&slice[..at]) as f64 > max as f64 * 0.6 => &slice[..at],
        _ => slice,
    };
    format!("{}…", clipped.trim_end_matches(trailing))
}

pub(super) fn paragraphs(text: &str) -> impl Iterator<Item = &str> {
    text.split("\n\n")
        .map(|part| part.trim_start_matches('\n'))
        .filter(|part| !part.is_empty())
}

pub(super) fn squeeze_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut newlines = 0;
    for c in text.chars() {
        newlines = if c == '\n' { newlines + 1 } else { 0 };
        if newlines <= 2 {
            out.push(c);
        }
    }
    out
}

pub(super) fn find_ignore_ascii_case(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    haystack.as_bytes()[from..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
        .map(|at| from + at)
}

pub(super) fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

pub(super) fn strip_suffix_ignore_ascii_case<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let at = text.len().checked_sub(suffix.len())?;
    let tail = text.get(at..)?;
    tail.eq_ignore_ascii_case(suffix).then(|| &text[..at])
}

fn leading_count(text: &str, pred: impl Fn(char) -> bool) -> usize {
    text.chars().take_while(|c| pred(*c)).count()
}

/// Text after an ATX heading marker of at most `max_level` hashes, with its level.
pub(super) fn heading_marker(line: &str, max_level: usize) -> Option<(usize, &str)> {
    let level = leading_count(line, |c| c == '#');
    let rest = &line[level..];
    ((1..=max_level).contains(&level) && rest.starts_with(is_space)).then_some((level, rest))
}

/// Level and text of a Markdown heading, without its closing hashes.
pub(super) fn heading(line: &str, max_level: usize) -> Option<(usize, &str)> {
    let (level, rest) = heading_marker(line, max_level)?;
    let text = trim(rest);
    if text.is_empty() {
        return (rest.chars().count() >= 2).then_some((level, ""));
    }
    let open = trim_end(text.trim_end_matches('#'));
    Some((level, if open.is_empty() { &text[..1] } else { open }))
}

/// Length of a list marker and the whitespace after it, at the very start of `text`.
pub(super) fn list_marker_len(text: &str) -> Option<usize> {
    let marker = if text.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = leading_count(text, |c| c.is_ascii_digit());
        if digits == 0 || !text[digits..].starts_with(['.', ')']) {
            return None;
        }
        digits + 1
    };
    let rest = &text[marker..];
    rest.starts_with(is_space)
        .then(|| text.len() - trim_start(rest).len())
}

pub(super) fn is_list_item(line: &str) -> bool {
    list_marker_len(trim_start(line)).is_some()
}

pub(super) fn is_rule(trimmed: &str) -> bool {
    trimmed.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|mark| trimmed.chars().all(|c| c == *mark))
}

/// Cells of a table divider row (`|---|:-:|`), or `None` for any other line.
pub(super) fn divider_cells(line: &str) -> Option<usize> {
    let row = trim(line);
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').unwrap_or(row);
    let is_divider = |cell: &str| {
        let cell = trim(cell);
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.chars().all(|c| c == '-')
    };
    row.split('|')
        .all(is_divider)
        .then(|| row.split('|').count())
}

pub(super) fn is_fence_line(trimmed: &str) -> bool {
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

#[derive(Default)]
pub(super) struct FenceTracker {
    open: Option<char>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FenceLine {
    Outside,
    Opens,
    Inside,
    Closes,
}

impl FenceTracker {
    pub(super) fn step(&mut self, trimmed: &str) -> FenceLine {
        let marker = trimmed.chars().next().filter(|_| is_fence_line(trimmed));
        match (self.open, marker) {
            (None, None) => FenceLine::Outside,
            (None, Some(_)) => {
                self.open = marker;
                FenceLine::Opens
            }
            (Some(open), Some(marker)) if open == marker => {
                self.open = None;
                FenceLine::Closes
            }
            (Some(_), _) => FenceLine::Inside,
        }
    }
}

/// Milliseconds since the epoch of an RFC 3339 timestamp; anything below a millisecond is dropped.
pub(super) fn parse_timestamp_ms(value: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let digits = value.get(range)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let bytes = value.as_bytes();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    if bytes.len() == 10 {
        return Some(days * 86_400_000);
    }
    if !matches!(bytes[10], b'T' | b't' | b' ') || bytes.get(13) != Some(&b':') {
        return None;
    }
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    let mut at = 16;
    let mut second = 0;
    let mut millis = 0;
    if bytes.get(at) == Some(&b':') {
        second = number(17..19)?;
        at = 19;
        if bytes.get(at) == Some(&b'.') {
            let digits = leading_count(&value[at + 1..], |c| c.is_ascii_digit());
            if digits == 0 {
                return None;
            }
            for place in 0..3 {
                let digit = if place < digits {
                    i64::from(bytes[at + 1 + place] - b'0')
                } else {
                    0
                };
                millis = millis * 10 + digit;
            }
            at += 1 + digits;
        }
    }
    if hour > 24 || minute > 59 || second > 59 {
        return None;
    }
    let offset_minutes = match value.get(at..)? {
        "" | "Z" | "z" => 0,
        zone => {
            let sign = match zone.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let minutes_at = if zone.as_bytes().get(3) == Some(&b':') {
                at + 4
            } else {
                at + 3
            };
            if bytes.len() != minutes_at + 2 {
                return None;
            }
            sign * (number(at + 1..at + 3)? * 60 + number(minutes_at..minutes_at + 2)?)
        }
    };
    let minutes = days * 1440 + hour * 60 + minute - offset_minutes;
    Some((minutes * 60 + second) * 1000 + millis)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiffOp {
    Eq(usize, usize),
    Del(usize),
    Add(usize),
}

/// Longest-common-subsequence edit script; at a tie, deletions come before additions.
pub(super) fn lcs<T: PartialEq>(old: &[T], new: &[T]) -> Vec<DiffOp> {
    let width = new.len() + 1;
    let mut lengths = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lengths[i * width + j] = if old[i] == new[j] {
                lengths[(i + 1) * width + j + 1] + 1
            } else {
                lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
            };
        }
    }
    let mut ops = Vec::with_capacity(old.len().max(new.len()));
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            ops.push(DiffOp::Eq(i, j));
            i += 1;
            j += 1;
        } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
            ops.push(DiffOp::Del(i));
            i += 1;
        } else {
            ops.push(DiffOp::Add(j));
            j += 1;
        }
    }
    ops.extend((i..old.len()).map(DiffOp::Del));
    ops.extend((j..new.len()).map(DiffOp::Add));
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timestamps_to_milliseconds() {
        assert_eq!(parse_timestamp_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_timestamp_ms("2026-12-20T10:00:00Z"),
            Some(1_797_760_800_000)
        );
        assert_eq!(
            parse_timestamp_ms("2026-12-20T12:00:00.123456+02:00"),
            Some(1_797_760_800_123)
        );
        assert_eq!(parse_timestamp_ms("2026-12-20"), Some(1_797_724_800_000));
        assert_eq!(parse_timestamp_ms(""), None);
        assert_eq!(parse_timestamp_ms("yesterday at ten"), None);
        assert_eq!(parse_timestamp_ms("2026-12-20T10:00:00Zé"), None);
    }

    #[test]
    fn never_splits_a_character_when_truncating() {
        assert_eq!(utf16_prefix("a😀b", 2), "a");
        assert_eq!(utf16_prefix("a😀b", 3), "a😀");
        assert_eq!(ellipsize("😀😀😀", 4), "😀…");
        assert_eq!(ellipsize("añb", 3), "añb");
    }

    #[test]
    fn reads_headings_and_divider_rows() {
        assert_eq!(heading("## Title ##", 3), Some((2, "Title")));
        assert_eq!(heading("#### Deep", 3), None);
        assert_eq!(heading("#NoSpace", 3), None);
        assert_eq!(divider_cells("| :--- | ----- |"), Some(2));
        assert_eq!(divider_cells("---"), Some(1));
        assert_eq!(divider_cells("| a | - |"), None);
    }
}
