use super::text::{collapse_and_trim, is_space, trim, trim_end, utf16_len, utf16_prefix};
use roger_core::{Point, Rect, Size};
use std::ops::Range;

pub const INLINE_QUOTE_MAX_CHARS: usize = 60;

pub fn format_inline_quote(text: &str, max_len: usize) -> String {
    let normalized = collapse_and_trim(&text.replace(['“', '”'], "\""));
    if normalized.is_empty() {
        return String::new();
    }
    if utf16_len(&normalized) <= max_len {
        return format!("“{normalized}”");
    }

    let budget = max_len.saturating_sub(1).max(1);
    let full = utf16_prefix(&normalized, budget);
    let mut cut = full;
    if let Some(at) = cut.rfind(' ') {
        if utf16_len(&cut[..at]) >= budget / 2 {
            cut = &cut[..at];
        }
    }
    cut = cut.trim_end_matches(|c: char| {
        is_space(c) || matches!(c, ',' | ';' | ':' | '-' | '—' | '–' | '(')
    });
    if cut.is_empty() {
        cut = trim_end(full);
    }
    format!("“{cut}…”")
}

pub fn inline_quote_ranges(draft: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut from = 0;
    std::iter::from_fn(move || loop {
        let start = from + draft[from..].find('“')?;
        let body = start + '“'.len_utf8();
        let close = body + draft[body..].find(['”', '\n'])?;
        if close > body && draft[close..].starts_with('”') {
            from = close + '”'.len_utf8();
            return Some(start..from);
        }
        from = body;
    })
}

pub fn has_note_commentary(note: &str) -> bool {
    let mut from = 0;
    for quote in inline_quote_ranges(note) {
        if !trim(&note[from..quote.start]).is_empty() {
            return true;
        }
        from = quote.end;
    }
    !trim(&note[from..]).is_empty()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteEdit {
    pub text: String,
    pub cursor: usize,
}

fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

pub fn delete_inline_quote_on_backspace(draft: &str, selection: Range<usize>) -> Option<QuoteEdit> {
    if selection.start != selection.end || selection.start == 0 {
        return None;
    }
    let caret = selection.start.min(draft.len());
    inline_quote_ranges(draft).find_map(|quote| {
        let space_after = draft[quote.end..].starts_with(' ');
        let at_trailing_space = space_after && caret == quote.end + 1;
        if !(caret > quote.start && caret <= quote.end) && !at_trailing_space {
            return None;
        }
        let before = &draft[..quote.start];
        let takes_space = at_trailing_space
            || (space_after && (before.is_empty() || before.ends_with(['\n', ' ', '\t'])));
        let end = quote.end + usize::from(takes_space);
        Some(QuoteEdit {
            text: format!("{before}{}", &draft[end..]),
            cursor: quote.start,
        })
    })
}

pub fn insert_inline_quote(
    draft: &str,
    quoted: &str,
    selection: Option<Range<usize>>,
) -> Option<QuoteEdit> {
    let token = format_inline_quote(quoted, INLINE_QUOTE_MAX_CHARS);
    if token.is_empty() {
        return None;
    }
    let selection = selection.unwrap_or(draft.len()..draft.len());
    let start = floor_boundary(draft, selection.start.min(selection.end));
    let end = floor_boundary(draft, selection.start.max(selection.end));

    let (before, after) = (&draft[..start], &draft[end..]);
    let needs_space = !before.is_empty() && !before.ends_with(|c| is_space(c) || c == '(');
    let leading = if needs_space { " " } else { "" };
    let trailing = if after.starts_with([' ', '\t']) {
        ""
    } else {
        " "
    };
    Some(QuoteEdit {
        text: format!("{before}{leading}{token}{trailing}{after}"),
        cursor: before.len() + leading.len() + token.len() + 1,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverPlacement {
    Above,
    Below,
}

pub const SELECTION_POPOVER_GAP: f32 = 8.0;
pub const SELECTION_POPOVER_PADDING: f32 = 8.0;

pub fn selection_popover_position(
    selection: Rect,
    container: Rect,
    popover: Size,
) -> (Point, PopoverPlacement) {
    let (gap, padding) = (SELECTION_POPOVER_GAP, SELECTION_POPOVER_PADDING);
    let center_x = selection.x + selection.width / 2.0 - container.x;
    let max_left = (container.width - popover.width - padding).max(padding);
    let left = (center_x - popover.width / 2.0).max(padding).min(max_left);

    let space_above = selection.y - container.y;
    if space_above >= popover.height + gap + padding {
        let top = space_above - popover.height - gap;
        return (Point::new(left, top), PopoverPlacement::Above);
    }
    let max_top = (container.height - popover.height - padding).max(padding);
    let top = (selection.bottom() - container.y + gap)
        .max(padding)
        .min(max_top);
    (Point::new(left, top), PopoverPlacement::Below)
}
