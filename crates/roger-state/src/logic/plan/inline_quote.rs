use super::text::{collapse_and_trim, is_space, trim, trim_end, utf16_len, utf16_prefix};
use roger_core::{Point, Rect, Size};
use std::ops::Range;

pub const INLINE_QUOTE_MAX_CHARS: usize = 60;

/// Compact `“...”` form of highlighted text, cut at a word boundary. Empty for blank text.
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

/// Byte ranges of the `“...”` tokens in a draft.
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

/// Whether a note says anything beyond the passages it quotes.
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

/// Result of an edit to a composer draft. `cursor` is a byte offset into `text`.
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

/// Deletes a whole quote token on Backspace when the caret is inside it, right after it, or after
/// its trailing space. `None` leaves the key to the input. `selection` is in bytes.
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

/// Puts a quote token at the selection (byte offsets; the end when `None`) with the caret after a
/// trailing space. `None` when the quoted text is blank.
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

/// Clamped position, relative to `container`, of a selection toolbar: above the selection when it
/// fits, else below.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn format(text: &str) -> String {
        format_inline_quote(text, INLINE_QUOTE_MAX_CHARS)
    }

    fn edit(text: &str, cursor: usize) -> Option<QuoteEdit> {
        Some(QuoteEdit {
            text: text.to_string(),
            cursor,
        })
    }

    fn at(draft: &str, before: &str) -> Range<usize> {
        let caret = draft.find(before).unwrap() + before.len();
        caret..caret
    }

    #[test]
    fn popover_goes_above_when_space_allows_and_flips_below_near_the_top() {
        let container = Rect::new(0.0, 0.0, 800.0, 600.0);
        let popover = Size::new(176.0, 36.0);

        assert_eq!(
            selection_popover_position(Rect::new(300.0, 200.0, 200.0, 24.0), container, popover),
            (
                Point::new(400.0 - 88.0, 200.0 - 36.0 - 8.0),
                PopoverPlacement::Above
            )
        );
        assert_eq!(
            selection_popover_position(Rect::new(10.0, 20.0, 80.0, 24.0), container, popover),
            (Point::new(8.0, 44.0 + 8.0), PopoverPlacement::Below)
        );
    }

    #[test]
    fn format_collapses_whitespace_sanitizes_quotes_and_truncates_on_words() {
        assert_eq!(
            format("  Validate\n  single-user loop  "),
            "“Validate single-user loop”"
        );
        assert_eq!(format("   "), "");
        assert_eq!(
            format("Uses “smart” quotes inside"),
            "“Uses \"smart\" quotes inside”"
        );
        let long = "Option A (Recommended for writing on the same line) — Inline quoted text: inserts \"<quoted text>\" at the cursor";
        let formatted = format(long);
        assert_eq!(
            formatted,
            "“Option A (Recommended for writing on the same line)…”"
        );
        assert!(utf16_len(&formatted) <= 62);
    }

    #[test]
    fn insert_places_quotes_inline_across_lines() {
        let first = insert_inline_quote("", "Validate single-user loop first", None).unwrap();
        assert_eq!(first.text, "“Validate single-user loop first” ");
        assert_eq!(first.cursor, first.text.len());

        let reply = format!("{}Yes, let's do this.\n", first.text);
        let second = insert_inline_quote(
            &reply,
            "Chat A attached context should not carry over into a New Chat",
            Some(reply.len()..reply.len()),
        )
        .unwrap();
        assert_eq!(
            second.text,
            "“Validate single-user loop first” Yes, let's do this.\n“Chat A attached context should not carry over into a New…” "
        );
        assert_eq!(second.cursor, second.text.len());
    }

    #[test]
    fn insert_handles_spacing_in_the_middle_of_text() {
        assert_eq!(
            insert_inline_quote("Note\nSecond line", "Key phrase", Some(4..4)),
            edit(
                "Note “Key phrase” \nSecond line",
                "Note “Key phrase” ".len()
            )
        );
        assert_eq!(
            insert_inline_quote("See  later", "Key phrase", Some(4..4)),
            edit("See “Key phrase” later", "See “Key phrase” ".len())
        );
        assert_eq!(insert_inline_quote("hello", "   ", Some(2..2)), None);
        assert_eq!(
            insert_inline_quote("Update THIS part soon", "footer spacing", Some(7..11)),
            edit(
                "Update “footer spacing” part soon",
                "Update “footer spacing” ".len()
            )
        );
    }

    #[test]
    fn insert_is_safe_inside_multibyte_text() {
        assert_eq!(
            insert_inline_quote("é", "x", Some(1..99)),
            edit("“x” ", "“x” ".len())
        );
    }

    #[test]
    fn backspace_removes_a_quote_with_or_without_its_trailing_space() {
        for draft in ["“foo” ", "“foo”"] {
            assert_eq!(
                delete_inline_quote_on_backspace(draft, draft.len()..draft.len()),
                edit("", 0)
            );
        }
    }

    #[test]
    fn backspace_removes_consecutive_quotes_one_by_one() {
        let initial = "“first” “second” ";
        let after =
            delete_inline_quote_on_backspace(initial, initial.len()..initial.len()).unwrap();
        assert_eq!(Some(after.clone()), edit("“first” ", "“first” ".len()));
        assert_eq!(
            delete_inline_quote_on_backspace(&after.text, after.cursor..after.cursor),
            edit("", 0)
        );
    }

    #[test]
    fn backspace_leaves_no_double_or_leading_spaces() {
        let middle = "hello “foo” world";
        for caret in ["hello “foo” ", "hello “foo”"] {
            assert_eq!(
                delete_inline_quote_on_backspace(middle, at(middle, caret)),
                edit("hello world", 6)
            );
        }
        let start = "“foo” world";
        assert_eq!(
            delete_inline_quote_on_backspace(start, at(start, "“foo”")),
            edit("world", 0)
        );
        let newline = "line 1\n“foo” next";
        assert_eq!(
            delete_inline_quote_on_backspace(newline, at(newline, "“foo”")),
            edit("line 1\nnext", 7)
        );
    }

    #[test]
    fn backspace_inside_a_quote_deletes_all_of_it() {
        let draft = "hello “foo” world";
        assert_eq!(
            delete_inline_quote_on_backspace(draft, at(draft, "“fo")),
            edit("hello world", 6)
        );
    }

    #[test]
    fn backspace_ignores_extra_spaces_carets_before_quotes_and_selections() {
        let ignored = |draft: &str, selection: Range<usize>| {
            assert_eq!(delete_inline_quote_on_backspace(draft, selection), None);
        };
        let two_spaces = "“foo”  ";
        ignored(two_spaces, two_spaces.len()..two_spaces.len());
        ignored("foo “bar”", 4..4);
        ignored("“foo” ", 4..7);
        ignored("", 0..0);
        ignored("“foo”", 0..0);
    }
}
