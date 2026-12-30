pub(super) const OUTCOME_FALLBACK_MAX_CHARS: usize = 6_000;
const HUGE_FENCED_BLOCK_CHARS: usize = 400;
const HUGE_FENCED_BLOCK_LINES: usize = 10;

fn is_list_item_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("• ")
        || trimmed.starts_with("– ")
        || trimmed.starts_with("— ")
    {
        return true;
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

fn is_heading_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ')
}

fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count >= 3 {
        Some((first, count))
    } else {
        None
    }
}

fn is_fence_close(line: &str, fence_char: char, min_len: usize) -> bool {
    let trimmed = line.trim();
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed.chars().skip(count).all(|c| c.is_whitespace())
}

#[derive(Debug)]
enum OutcomeSegment {
    TextLine(String),
    Blank,
    FencedBlock {
        raw_lines: Vec<String>,
        inner_lines: Vec<String>,
        char_len: usize,
        closed: bool,
    },
}

fn parse_outcome_segments(raw: &str) -> Vec<OutcomeSegment> {
    let mut segments = Vec::new();
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if let Some((fence_char, fence_len)) = parse_fence_open(line) {
            let mut raw_lines = vec![line.trim_end().to_string()];
            let mut inner_lines = Vec::new();
            let mut char_len = line.chars().count();
            let mut closed = false;
            i += 1;
            while i < lines.len() {
                let inner = lines[i];
                raw_lines.push(inner.trim_end().to_string());
                char_len += 1 + inner.chars().count();
                if is_fence_close(inner, fence_char, fence_len) {
                    closed = true;
                    i += 1;
                    break;
                }
                let norm = inner.split_whitespace().collect::<Vec<_>>().join(" ");
                if !norm.is_empty() {
                    inner_lines.push(norm);
                }
                i += 1;
            }
            segments.push(OutcomeSegment::FencedBlock {
                raw_lines,
                inner_lines,
                char_len,
                closed,
            });
            continue;
        }

        let norm = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if norm.is_empty() {
            segments.push(OutcomeSegment::Blank);
        } else {
            segments.push(OutcomeSegment::TextLine(norm));
        }
        i += 1;
    }

    segments
}

fn render_outcome_segments(segments: &[OutcomeSegment], strip_all_fences: bool) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    let mut pending_blank = false;

    for seg in segments {
        match seg {
            OutcomeSegment::Blank => {
                if !out_lines.is_empty() {
                    pending_blank = true;
                }
            }
            OutcomeSegment::TextLine(line) => {
                if pending_blank {
                    let prev_is_list = out_lines.last().is_some_and(|l| is_list_item_line(l));
                    let curr_is_list = is_list_item_line(line);
                    if !(prev_is_list && curr_is_list) {
                        out_lines.push(String::new());
                    }
                    pending_blank = false;
                }
                out_lines.push(line.clone());
            }
            OutcomeSegment::FencedBlock {
                raw_lines,
                char_len,
                closed,
                ..
            } => {
                let is_huge = !closed
                    || *char_len > HUGE_FENCED_BLOCK_CHARS
                    || raw_lines.len().saturating_sub(2) > HUGE_FENCED_BLOCK_LINES;
                if strip_all_fences || is_huge {
                    if !out_lines.is_empty() {
                        pending_blank = true;
                    }
                } else {
                    if pending_blank {
                        out_lines.push(String::new());
                        pending_blank = false;
                    }
                    out_lines.extend(raw_lines.iter().cloned());
                }
            }
        }
    }

    while out_lines.last().is_some_and(|l| l.is_empty()) {
        out_lines.pop();
    }
    out_lines.join("\n")
}

fn has_balanced_inline_markdown(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut in_code = false;
    let mut in_bold_star = false;
    let mut in_bold_under = false;
    let mut open_brackets: usize = 0;
    let mut in_link_url = false;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if in_code {
            i += 1;
            continue;
        }
        if in_link_url {
            if b == b')' {
                in_link_url = false;
            }
            i += 1;
            continue;
        }
        if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            in_bold_star = !in_bold_star;
            i += 2;
            continue;
        }
        if b == b'_' && i + 1 < bytes.len() && bytes[i + 1] == b'_' {
            let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            let next_alnum = i + 2 < bytes.len() && bytes[i + 2].is_ascii_alphanumeric();
            if !(prev_alnum && next_alnum) {
                in_bold_under = !in_bold_under;
            }
            i += 2;
            continue;
        }
        if b == b'[' {
            open_brackets += 1;
        } else if b == b']' && open_brackets > 0 {
            open_brackets -= 1;
            if i + 1 < bytes.len() && bytes[i + 1] == b'(' {
                in_link_url = true;
                i += 2;
                continue;
            }
        }
        i += 1;
    }

    !in_code && !in_bold_star && !in_bold_under && open_brackets == 0 && !in_link_url
}

fn is_abbreviation_before_dot(prefix: &str) -> bool {
    let lower = prefix.trim_end().to_ascii_lowercase();
    let last_token = lower
        .rsplit(|c: char| c.is_whitespace() || c == '(' || c == '[' || c == '"' || c == '\'')
        .next()
        .unwrap_or("");
    matches!(
        last_token,
        "e.g" | "i.e" | "etc" | "vs" | "dr" | "mr" | "ms" | "mrs" | "fig" | "no" | "st"
    )
}

/// Find the byte end index of the last complete sentence in `text` whose char length is `<= max_chars`
/// and whose inline markdown tokens are balanced.
fn find_last_complete_sentence_end(text: &str, max_chars: usize) -> Option<usize> {
    let char_indices: Vec<(usize, char)> = text.char_indices().collect();
    if char_indices.is_empty() || max_chars == 0 {
        return None;
    }
    let limit = char_indices.len().min(max_chars);
    let mut in_code = false;
    let mut in_link_url = false;
    let mut last_good: Option<usize> = None;

    for idx in 0..limit {
        let (byte_pos, ch) = char_indices[idx];
        if ch == '`' {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if ch == ']' && idx + 1 < char_indices.len() && char_indices[idx + 1].1 == '(' {
            in_link_url = true;
            continue;
        }
        if in_link_url {
            if ch == ')' {
                in_link_url = false;
            }
            continue;
        }

        if ch != '.' && ch != '!' && ch != '?' {
            continue;
        }

        // Include closing quotes/parens/emphasis immediately after punctuation if they fit.
        let mut end_idx = idx + 1;
        while end_idx < limit {
            let next_ch = char_indices[end_idx].1;
            if matches!(next_ch, '"' | '\'' | '”' | '’' | ')' | ']' | '*' | '_') {
                end_idx += 1;
            } else {
                break;
            }
        }

        let followed_by_boundary = if end_idx < char_indices.len() {
            char_indices[end_idx].1.is_whitespace()
        } else {
            true
        };
        if !followed_by_boundary {
            continue;
        }
        if ch == '.' && is_abbreviation_before_dot(&text[..byte_pos]) {
            continue;
        }

        let end_byte = if end_idx < char_indices.len() {
            char_indices[end_idx].0
        } else {
            text.len()
        };
        let candidate = text[..end_byte].trim_end();
        if !candidate.is_empty() && has_balanced_inline_markdown(candidate) {
            last_good = Some(candidate.len());
        }
    }

    last_good
}

fn meaningful_content_after_prefix(text: &str) -> &str {
    let trimmed = text.trim();
    let stripped = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("• "))
        .or_else(|| trimmed.strip_prefix("– "))
        .or_else(|| trimmed.strip_prefix("— "))
        .unwrap_or(trimmed);
    stripped.trim()
}

fn strip_unclosed_paired_marker(text: &str, marker: &str) -> String {
    let marker_bytes = marker.as_bytes();
    let bytes = text.as_bytes();
    let mut positions: Vec<usize> = Vec::new();
    let mut in_code = false;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if !in_code && bytes[i..].starts_with(marker_bytes) {
            let skip_word_underscore = marker == "__"
                && i > 0
                && bytes[i - 1].is_ascii_alphanumeric()
                && i + 2 < bytes.len()
                && bytes[i + 2].is_ascii_alphanumeric();
            if !skip_word_underscore {
                positions.push(i);
                i += marker_bytes.len();
                continue;
            }
        }
        i += 1;
    }

    if positions.len().is_multiple_of(2) {
        return text.to_string();
    }

    let Some(&open_pos) = positions.last() else {
        return text.to_string();
    };
    let before = text[..open_pos].trim_end();
    // If the unmatched opener appears in the last 40% of the snippet and meaningful text precedes it,
    // drop the half-started emphasized fragment cleanly; otherwise strip only the unclosed marker.
    if open_pos * 100 >= text.len() * 60 && !meaningful_content_after_prefix(before).is_empty() {
        before.to_string()
    } else {
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..open_pos]);
        out.push_str(&text[open_pos + marker.len()..]);
        out
    }
}

fn sanitize_truncated_markdown(raw: &str) -> String {
    let mut s = raw.trim_end().to_string();

    // 1. Repair unclosed markdown links at the tail: `[label](partial` -> `label` or drop `[partial`.
    {
        let bytes = s.as_bytes();
        let mut in_code = false;
        let mut last_open_bracket: Option<usize> = None;
        let mut close_bracket_for_last: Option<usize> = None;
        let mut open_paren_after_close: Option<usize> = None;
        let mut closed_link = false;

        for (i, &b) in bytes.iter().enumerate() {
            if b == b'`' {
                in_code = !in_code;
                continue;
            }
            if in_code {
                continue;
            }
            if b == b'[' {
                last_open_bracket = Some(i);
                close_bracket_for_last = None;
                open_paren_after_close = None;
                closed_link = false;
            } else if b == b']' && last_open_bracket.is_some() && close_bracket_for_last.is_none() {
                close_bracket_for_last = Some(i);
            } else if b == b'('
                && close_bracket_for_last.is_some_and(|c| c + 1 == i)
                && open_paren_after_close.is_none()
            {
                open_paren_after_close = Some(i);
            } else if b == b')' && open_paren_after_close.is_some() {
                closed_link = true;
            }
        }

        if let Some(open_b) = last_open_bracket {
            if let Some(close_b) = close_bracket_for_last {
                if open_paren_after_close.is_some() && !closed_link {
                    let label = s[open_b + 1..close_b].trim().to_string();
                    s.truncate(open_b);
                    s.push_str(&label);
                }
            } else {
                // Unclosed `[partial` without `]`.
                let before = s[..open_b].trim_end();
                if open_b * 100 >= s.len() * 50 && !meaningful_content_after_prefix(before).is_empty()
                {
                    s = before.to_string();
                } else {
                    s.remove(open_b);
                }
            }
        }
    }

    // 2. Repair unclosed inline code backtick.
    let backticks: Vec<usize> = s.match_indices('`').map(|(idx, _)| idx).collect();
    if backticks.len() % 2 == 1 {
        if let Some(&open_pos) = backticks.last() {
            let before = s[..open_pos].trim_end();
            if open_pos * 100 >= s.len() * 25 && !meaningful_content_after_prefix(before).is_empty() {
                s = before.to_string();
            } else {
                s.remove(open_pos);
            }
        }
    }

    // 3. Repair unclosed bold `**` and `__`.
    s = strip_unclosed_paired_marker(&s, "**");
    s = strip_unclosed_paired_marker(&s, "__");

    // 4. Repair unclosed single `*` italic emphasis (excluding bullet prefixes like `* ` at line start).
    {
        let bytes = s.as_bytes();
        let mut in_code = false;
        let mut star_positions = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                in_code = !in_code;
                i += 1;
                continue;
            }
            if !in_code && bytes[i] == b'*' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    i += 2;
                    continue;
                }
                let at_line_start = i == 0 || bytes[i - 1] == b'\n';
                let is_bullet = at_line_start && i + 1 < bytes.len() && bytes[i + 1] == b' ';
                if !is_bullet {
                    star_positions.push(i);
                }
            }
            i += 1;
        }
        if star_positions.len() % 2 == 1 {
            if let Some(&pos) = star_positions.last() {
                let before = s[..pos].trim_end();
                if pos * 100 >= s.len() * 60 && !meaningful_content_after_prefix(before).is_empty() {
                    s = before.to_string();
                } else {
                    s.remove(pos);
                }
            }
        }
    }

    // 5. Strip trailing dangling punctuation / list markers / empty lines / headings.
    // Note: do NOT strip balanced closing backticks (`) here; step 2 already repaired any unclosed backtick.
    loop {
        let trimmed = s
            .trim_end_matches(|c: char| {
                c.is_whitespace()
                    || matches!(c, ',' | ';' | ':' | '-' | '–' | '—' | '(' | '[' | '#')
            })
            .to_string();
        let mut lines: Vec<&str> = trimmed.lines().collect();
        while lines.last().is_some_and(|l| {
            let t = l.trim();
            t.is_empty()
                || is_heading_line(t)
                || matches!(t, "-" | "*" | "•" | "–" | "—")
                || (t.len() > 1
                    && t.ends_with('.')
                    && t[..t.len() - 1].chars().all(|c| c.is_ascii_digit()))
        }) {
            lines.pop();
        }
        let next = lines.join("\n");
        if next.len() == s.len() {
            break;
        }
        s = next;
    }

    s
}

fn truncate_at_word_boundary(text: &str, max_chars: usize) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let slice_end = chars[max_chars].0;
    let prefix = &text[..slice_end];

    // Cut cleanly at the last whitespace boundary if one exists past 25% of the slice
    // (or anywhere if the next char is mid-word).
    let next_is_boundary = text[slice_end..]
        .chars()
        .next()
        .is_none_or(|c| c.is_whitespace());
    let cut = if next_is_boundary {
        prefix.trim_end()
    } else if let Some(ws_idx) = prefix.rfind(|c: char| c.is_whitespace()) {
        let candidate = prefix[..ws_idx].trim_end();
        if !meaningful_content_after_prefix(candidate).is_empty() {
            candidate
        } else {
            prefix.trim_end()
        }
    } else {
        prefix.trim_end()
    };

    sanitize_truncated_markdown(cut)
}

fn drop_trailing_headings_and_blanks(lines: &mut Vec<&str>) {
    while lines
        .last()
        .is_some_and(|l| l.trim().is_empty() || is_heading_line(l))
    {
        lines.pop();
    }
}

pub(super) fn compact_outcome_fallback(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }

    let segments = parse_outcome_segments(raw);
    let mut joined = render_outcome_segments(&segments, false);

    // If small fenced blocks still pushed the reply past max_chars, strip all fenced blocks first.
    if joined.chars().count() > max_chars {
        let stripped = render_outcome_segments(&segments, true);
        if !stripped.trim().is_empty() {
            joined = stripped;
        }
    }

    // Fallback if the entire reply was fenced code (stripping left nothing): keep inner text lines.
    if joined.trim().is_empty() {
        let fallback_lines: Vec<String> = segments
            .into_iter()
            .flat_map(|seg| match seg {
                OutcomeSegment::FencedBlock { inner_lines, .. } => inner_lines,
                OutcomeSegment::TextLine(l) => vec![l],
                OutcomeSegment::Blank => Vec::new(),
            })
            .collect();
        joined = fallback_lines.join("\n");
    }

    if joined.chars().count() <= max_chars {
        return joined;
    }

    if max_chars == 1 {
        return "…".to_string();
    }

    let lines: Vec<&str> = joined.lines().collect();
    let line_budget = max_chars.saturating_sub(2); // reserve room for "\n…"

    let mut kept_lines: Vec<&str> = Vec::new();
    let mut kept_chars: usize = 0;
    let mut overflow_idx: Option<usize> = None;

    for (idx, &line) in lines.iter().enumerate() {
        let sep_len = if kept_lines.is_empty() { 0 } else { 1 };
        let add_len = sep_len + line.chars().count();
        if kept_chars + add_len <= line_budget {
            kept_lines.push(line);
            kept_chars += add_len;
        } else {
            overflow_idx = Some(idx);
            break;
        }
    }

    let mut clean_complete = kept_lines.clone();
    drop_trailing_headings_and_blanks(&mut clean_complete);
    let complete_prefix = clean_complete.join("\n");
    let complete_chars = complete_prefix.chars().count();

    if let Some(idx) = overflow_idx {
        let next_line = lines[idx];

        // If we already have substantial complete paragraphs/bullets (>= 50% of budget),
        // stop cleanly at the complete block boundary without cutting the next bullet/paragraph.
        if !complete_prefix.is_empty() && complete_chars * 2 >= max_chars {
            let safe = sanitize_truncated_markdown(&complete_prefix);
            if !safe.is_empty() {
                return format!("{safe}\n…");
            }
        }

        // Otherwise try to fit complete sentence(s) from the overflowing line (unless it's a heading).
        if !is_heading_line(next_line) && !next_line.trim().is_empty() {
            let sep_len = if complete_prefix.is_empty() { 0 } else { 1 };
            // Reserve 2 chars for " …" after a complete sentence.
            let sentence_budget = max_chars.saturating_sub(complete_chars + sep_len + 2);
            if sentence_budget > 0 {
                if let Some(sent_end) = find_last_complete_sentence_end(next_line, sentence_budget)
                {
                    let sentence_part = next_line[..sent_end].trim_end();
                    let sent_chars = sentence_part.chars().count();
                    if !sentence_part.is_empty()
                        && (!complete_prefix.is_empty() || sent_chars * 100 >= sentence_budget * 30)
                    {
                        if complete_prefix.is_empty() {
                            return format!("{sentence_part} …");
                        } else {
                            return format!("{complete_prefix}\n{sentence_part} …");
                        }
                    }
                }
            }
        }

        // If we have at least one complete line/bullet/paragraph and the next line didn't even fit
        // a single complete sentence, prefer stopping cleanly at the complete line/bullet boundary.
        if !complete_prefix.is_empty() {
            let safe = sanitize_truncated_markdown(&complete_prefix);
            if !safe.is_empty() {
                return format!("{safe}\n…");
            }
        }

        // Single huge overflowing line/bullet with no complete sentence fitting in budget:
        // cut cleanly at a word boundary and strip/close any incomplete markdown tokens.
        let word_budget = max_chars.saturating_sub(1); // reserve room for "…"
        let cut = truncate_at_word_boundary(next_line, word_budget);
        if !cut.is_empty() {
            return format!("{cut}…");
        }
    } else if !complete_prefix.is_empty() {
        let safe = sanitize_truncated_markdown(&complete_prefix);
        if !safe.is_empty() {
            return format!("{safe}\n…");
        }
    }

    // Final safety fallback (e.g. a single giant unbroken token > max_chars).
    let fallback_budget = max_chars.saturating_sub(1);
    let cut = truncate_at_word_boundary(&joined, fallback_budget);
    if cut.is_empty() {
        let mut out: String = joined.chars().take(fallback_budget).collect();
        out = sanitize_truncated_markdown(&out);
        out.push('…');
        out
    } else {
        format!("{cut}…")
    }
}

