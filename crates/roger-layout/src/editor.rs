//! why: paint and [`EditorRegion`] share line data, so a click lands on the character drawn.

use crate::interact::EditorSpec;
use roger_core::{
    Color, CornerRadii, EditorLine, EditorRegion, NodeId, PaintCommand, PaintList, Point, Rect,
    Secrecy, Size, TextAlign, TextMeasurer, TextStyle,
};
use std::cell::RefCell;
use unicode_segmentation::UnicodeSegmentation;

const SPELLING_DOT: f32 = 2.0;
const CARET_WIDTH: f32 = 2.0;
const WRAP_CACHE_ENTRIES: usize = 16;

pub fn line_height(style: &TextStyle) -> f32 {
    (style.size * style.line_height).ceil().max(1.0)
}

fn breaks_anywhere(grapheme: &str) -> bool {
    grapheme.chars().next().is_some_and(|c| {
        matches!(c, '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
            && !matches!(c, '、' | '。' | '」' | '』' | '）' | '！' | '？' | '，' | '：' | '；')
    })
}

fn wrap(
    text: &str,
    style: &TextStyle,
    width: Option<f32>,
    m: &dyn TextMeasurer,
) -> Vec<EditorLine> {
    let mut lines = Vec::new();
    let mut base = 0;
    for hard in text.split('\n') {
        let hard_end = base + hard.len();
        let mut start = base;
        if let Some(limit) = width {
            let xs = m.caret_offsets(hard, style);
            let mut line_x = 0.0;
            let mut opportunity: Option<(usize, f32)> = None;
            let mut char_idx = 0;
            for (rel, g) in hard.grapheme_indices(true) {
                let at = base + rel;
                let x = xs[char_idx];
                char_idx += g.chars().count();
                let space = g.chars().all(char::is_whitespace);
                if breaks_anywhere(g) && at > start {
                    opportunity = Some((at, x));
                }
                if !space && xs[char_idx] - line_x > limit && at > start {
                    let (cut, cut_x) = opportunity.unwrap_or((at, x));
                    lines.push(EditorLine {
                        start,
                        end: cut,
                        wrapped: true,
                    });
                    start = cut;
                    line_x = cut_x;
                    opportunity = None;
                }
                if space {
                    opportunity = Some((at + g.len(), xs[char_idx]));
                }
            }
        }
        lines.push(EditorLine {
            start,
            end: hard_end,
            wrapped: false,
        });
        base = hard_end + 1;
    }
    lines
}

struct WrapEntry {
    text: String,
    style: TextStyle,
    width: Option<f32>,
    lines: Vec<EditorLine>,
}

thread_local! {
    // why: flexbox asks for the same height several times per layout, and most layouts happen
    // because something other than the text changed.
    static WRAPS: RefCell<Vec<WrapEntry>> = const { RefCell::new(Vec::new()) };
}

pub fn wrap_lines(
    text: &str,
    style: &TextStyle,
    width: Option<f32>,
    measurer: &dyn TextMeasurer,
) -> Vec<EditorLine> {
    WRAPS.with_borrow_mut(|cache| {
        if let Some(i) = cache
            .iter()
            .position(|e| e.width == width && e.style == *style && e.text == text)
        {
            let entry = cache.remove(i);
            let lines = entry.lines.clone();
            cache.push(entry);
            return lines;
        }
        let lines = wrap(text, style, width, measurer);
        if cache.len() == WRAP_CACHE_ENTRIES {
            cache.remove(0);
        }
        cache.push(WrapEntry {
            text: text.to_string(),
            style: style.clone(),
            width,
            lines: lines.clone(),
        });
        lines
    })
}

fn wrap_width(spec: &EditorSpec, width: f32) -> Option<f32> {
    spec.multiline.then(|| (width - CARET_WIDTH).max(1.0))
}

pub fn measure(spec: &EditorSpec, width: f32, measurer: &dyn TextMeasurer) -> Size {
    let lines = if spec.multiline {
        wrap_lines(&spec.text, &spec.style, wrap_width(spec, width), measurer).len()
    } else {
        1
    };
    let shown = lines.clamp(spec.min_lines.max(1), spec.max_lines.max(1));
    Size::new(width, shown as f32 * line_height(&spec.style))
}

/// why: a soft-wrap offset belongs to the lower line unless `upstream`.
pub fn line_of(lines: &[EditorLine], offset: usize, upstream: bool) -> usize {
    let idx = lines
        .partition_point(|l| l.start <= offset)
        .saturating_sub(1);
    if upstream && idx > 0 && lines[idx].start == offset && lines[idx - 1].wrapped {
        idx - 1
    } else {
        idx
    }
}

pub fn line_align_offset(line_width: f32, viewport_width: f32, align: TextAlign) -> f32 {
    let slack = (viewport_width - CARET_WIDTH - line_width).max(0.0);
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => slack * 0.5,
        TextAlign::Right => slack,
    }
}

pub fn x_in_line(
    text: &str,
    line: EditorLine,
    offset: usize,
    style: &TextStyle,
    measurer: &dyn TextMeasurer,
) -> f32 {
    let run = &text[line.start..line.end];
    let chars = text[line.start..offset.clamp(line.start, line.end)]
        .chars()
        .count();
    measurer.caret_offsets(run, style)[chars]
}

pub fn dots(text: &str) -> String {
    "\u{2022}".repeat(text.graphemes(true).count())
}

pub fn drawn_offsets(
    run: &str,
    style: &TextStyle,
    masked: bool,
    measurer: &dyn TextMeasurer,
) -> Vec<f32> {
    if !masked {
        return measurer.caret_offsets(run, style);
    }
    let shown = measurer.caret_offsets(&dots(run), style);
    let mut offsets = vec![0.0];
    for (i, grapheme) in run.graphemes(true).enumerate() {
        offsets.extend(grapheme.chars().skip(1).map(|_| shown[i]));
        offsets.push(shown[i + 1]);
    }
    offsets
}

fn masked_spec(spec: &EditorSpec) -> EditorSpec {
    let at = |offset: usize| dots(&spec.text[..offset]).len();
    EditorSpec {
        text: dots(&spec.text),
        spans: Vec::new(),
        selection: (at(spec.selection.0), at(spec.selection.1)),
        marked: spec.marked.map(|(from, to)| (at(from), at(to))),
        ..spec.clone()
    }
}

pub fn emit(
    spec: &EditorSpec,
    id: &str,
    node: NodeId,
    viewport: Rect,
    measurer: &dyn TextMeasurer,
    paint: &mut PaintList,
) -> EditorRegion {
    let masked = spec.secrecy == Secrecy::Masked;
    let dotted;
    let spec = if masked {
        dotted = masked_spec(spec);
        &dotted
    } else {
        spec
    };
    let text = spec.text.as_str();
    let style = TextStyle {
        wrap: false,
        ..spec.style.clone()
    };
    let lh = line_height(&style);
    let lines = wrap_lines(
        text,
        &spec.style,
        wrap_width(spec, viewport.width),
        measurer,
    );
    let caret_at = spec.selection.1;
    let caret_line = line_of(&lines, caret_at, spec.upstream);
    let caret_run = &text[lines[caret_line].start..lines[caret_line].end];
    let caret_xs = measurer.caret_offsets(caret_run, &style);
    let caret_line_w = *caret_xs.last().unwrap_or(&0.0);
    let caret_chars = text[lines[caret_line].start..caret_at.clamp(lines[caret_line].start, lines[caret_line].end)]
        .chars()
        .count();
    let caret_x = caret_xs[caret_chars];
    let caret_align = line_align_offset(caret_line_w, viewport.width, style.align);

    let content_w = if spec.multiline {
        viewport.width
    } else {
        measurer
            .caret_offsets(text, &style)
            .iter()
            .fold(0.0f32, |a, &b| a.max(b))
            + CARET_WIDTH
    };
    let content = Size::new(content_w, lines.len() as f32 * lh);
    let mut scroll = spec.scroll;
    if !spec.multiline && !spec.focused {
        scroll.x = 0.0;
    } else if spec.reveal_caret {
        let top = caret_line as f32 * lh;
        scroll.y = scroll.y.min(top).max(top + lh - viewport.height);
        scroll.x = scroll
            .x
            .min(caret_x)
            .max(caret_x + CARET_WIDTH - viewport.width);
    }
    scroll.x = scroll
        .x
        .clamp(0.0, (content.width - viewport.width).max(0.0));
    scroll.y = scroll
        .y
        .clamp(0.0, (content.height - viewport.height).max(0.0));

    let origin = Point::new(viewport.x - scroll.x, viewport.y - scroll.y);
    let fill = |paint: &mut PaintList, bounds: Rect, color: Color, radius: f32| {
        paint.push(PaintCommand::Rect {
            bounds,
            radii: CornerRadii::all(radius),
            fill: color,
            border: None,
            shadow: None,
        });
    };

    if text.is_empty() {
        paint.push(PaintCommand::Text {
            bounds: Rect::new(origin.x, origin.y, viewport.width, lh),
            text: spec.placeholder.clone(),
            style: TextStyle {
                color: spec.placeholder_color,
                ..style.clone()
            },
        });
    }

    let (sel_start, sel_end) = (
        spec.selection.0.min(spec.selection.1),
        spec.selection.0.max(spec.selection.1),
    );
    let first = (scroll.y / lh).floor() as usize;
    let last = (((scroll.y + viewport.height) / lh).ceil() as usize).min(lines.len());
    for (i, line) in lines.iter().enumerate().take(last).skip(first) {
        if text.is_empty() {
            break;
        }
        let y = origin.y + i as f32 * lh;
        let run = &text[line.start..line.end];
        let xs = measurer.caret_offsets(run, &style);
        let align_x = line_align_offset(*xs.last().unwrap_or(&0.0), viewport.width, style.align);
        let x_at = |offset: usize| {
            origin.x
                + align_x
                + xs[text[line.start..offset.clamp(line.start, line.end)]
                    .chars()
                    .count()]
        };
        let range_rect = |from: usize, to: usize| {
            let (a, b) = (x_at(from), x_at(to));
            Rect::new(a.min(b), y, (a - b).abs(), lh)
        };

        for span in &spec.spans {
            if let Some(bg) = span.background {
                if span.start < line.end && span.end > line.start {
                    let r = range_rect(span.start, span.end);
                    fill(
                        paint,
                        Rect::new(r.x - 2.0, r.y + 1.0, r.width + 4.0, lh - 2.0),
                        bg,
                        4.0,
                    );
                }
            }
        }
        if sel_start < sel_end && sel_start <= line.end && sel_end > line.start {
            let mut r = range_rect(sel_start, sel_end);
            if sel_end > line.end && !line.wrapped {
                r.width += style.size * 0.35;
            }
            fill(paint, r, spec.selection_color, 2.0);
        }

        let mut at = line.start;
        while at < line.end {
            let inside = spec.spans.iter().find(|s| s.start <= at && at < s.end);
            let end = match inside {
                Some(s) => s.end,
                None => spec
                    .spans
                    .iter()
                    .map(|s| s.start)
                    .filter(|&s| s > at)
                    .min()
                    .unwrap_or(line.end),
            }
            .min(line.end);
            let r = range_rect(at, end);
            paint.push(PaintCommand::Text {
                bounds: Rect::new(r.x, y, r.width.ceil() + 2.0, lh),
                text: text[at..end].to_string(),
                style: TextStyle {
                    color: inside.map_or(style.color, |s| s.color),
                    align: TextAlign::Left,
                    ..style.clone()
                },
            });
            at = end;
        }

        for &(from, to) in &spec.misspelled {
            // why: like macOS, a word is not marked while it is still being typed.
            let typing = spec.focused && sel_start == sel_end && sel_end == to;
            if typing || from >= line.end || to <= line.start {
                continue;
            }
            let r = range_rect(from, to);
            let mut x = r.x;
            while x + SPELLING_DOT <= r.right() {
                let dot = Rect::new(x, y + lh - SPELLING_DOT, SPELLING_DOT, SPELLING_DOT);
                fill(paint, dot, spec.misspelled_color, SPELLING_DOT * 0.5);
                x += SPELLING_DOT * 1.6;
            }
        }

        if let Some((from, to)) = spec.marked {
            if from < line.end && to > line.start {
                let r = range_rect(from, to);
                fill(
                    paint,
                    Rect::new(r.x, y + lh - 2.0, r.width, 1.0),
                    style.color,
                    0.0,
                );
            }
        }
    }

    let caret_h = (style.size * 1.25).min(lh);
    let caret = Rect::new(
        (origin.x + caret_align + caret_x).min(viewport.right() - CARET_WIDTH),
        origin.y + caret_line as f32 * lh + (lh - caret_h) * 0.5,
        CARET_WIDTH,
        caret_h,
    );
    let caret_command = (spec.focused && sel_start == sel_end).then(|| {
        fill(paint, caret, spec.caret_color, 1.0);
        paint.commands.len() - 1
    });

    let (lines, selection, display_text) = match spec.secrecy {
        Secrecy::Private => (
            vec![EditorLine {
                start: 0,
                end: 0,
                wrapped: false,
            }],
            (0, 0),
            String::new(),
        ),
        Secrecy::Open | Secrecy::Masked => (lines, spec.selection, spec.text.clone()),
    };

    EditorRegion {
        id: id.to_string(),
        node,
        value: spec.value.clone(),
        viewport,
        scroll,
        content,
        line_height: lh,
        lines,
        selection,
        display_text,
        style,
        multiline: spec.multiline,
        submit_key: spec.submit_key,
        on_submit: spec.on_submit.clone(),
        catch_all: spec.catch_all,
        masked,
        spellcheck: spec.spellcheck,
        caret,
        caret_command,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::ApproxTextMeasurer;

    fn wrapped(text: &str, chars: usize) -> Vec<&str> {
        let style = TextStyle::default();
        let width = style.size * 0.54 * chars as f32 + 0.5;
        wrap(text, &style, Some(width), &ApproxTextMeasurer)
            .iter()
            .map(|l| &text[l.start..l.end])
            .collect()
    }

    #[test]
    fn wraps_at_words_and_keeps_every_byte() {
        assert_eq!(wrapped("one two three", 8), ["one two ", "three"]);
        assert_eq!(wrapped("a\n\nb", 8), ["a", "", "b"]);
        assert_eq!(wrapped("", 8), [""]);
    }

    #[test]
    fn breaks_long_words_between_graphemes_and_japanese_anywhere() {
        assert_eq!(wrapped("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrapped("日本語入力。", 3), ["日本語", "入力。"]);
        let flags = "🇬🇧🇯🇵🇫🇷";
        assert_eq!(wrapped(flags, 3), ["🇬🇧", "🇯🇵", "🇫🇷"]);
    }

    #[test]
    fn soft_wrap_boundary_picks_a_line_by_affinity() {
        let lines = wrap(
            "abcdef",
            &TextStyle::default(),
            Some(13.0 * 0.54 * 3.0 + 0.5),
            &ApproxTextMeasurer,
        );
        assert_eq!(line_of(&lines, 3, false), 1);
        assert_eq!(line_of(&lines, 3, true), 0);
        assert_eq!(line_of(&lines, 6, false), 1);
    }

    #[test]
    fn unfocused_single_line_field_shows_start_of_long_text() {
        let text = "/private/tmp/claude-501/s/782295458245/scratchpad/lc/stubs/agy";
        let mut spec = EditorSpec {
            value: None,
            text: text.into(),
            placeholder: String::new(),
            style: TextStyle::default(),
            placeholder_color: Color::WHITE,
            selection_color: Color::WHITE,
            caret_color: Color::WHITE,
            spans: Vec::new(),
            spellcheck: false,
            misspelled: Vec::new(),
            misspelled_color: Color::WHITE,
            selection: (text.len(), text.len()),
            upstream: false,
            marked: None,
            focused: false,
            scroll: Point::new(120.0, 0.0),
            reveal_caret: true,
            multiline: false,
            min_lines: 1,
            max_lines: 1,
            submit_key: roger_core::SubmitKey::Enter,
            on_submit: None,
            catch_all: false,
            secrecy: Secrecy::Open,
        };
        let mut paint = PaintList::default();
        let region = emit(
            &spec,
            "cli-path",
            NodeId(1),
            Rect::new(0.0, 0.0, 140.0, 20.0),
            &ApproxTextMeasurer,
            &mut paint,
        );
        assert_eq!(region.scroll.x, 0.0);

        spec.focused = true;
        let mut paint = PaintList::default();
        let focused_region = emit(
            &spec,
            "cli-path",
            NodeId(1),
            Rect::new(0.0, 0.0, 140.0, 20.0),
            &ApproxTextMeasurer,
            &mut paint,
        );
        assert!(focused_region.scroll.x > 0.0);
    }
}
