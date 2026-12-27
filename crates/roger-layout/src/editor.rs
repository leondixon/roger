//! why: paint and [`EditorRegion`] share line data, so a click lands on the character drawn.

use crate::interact::EditorSpec;
use roger_core::{
    Color, CornerRadii, EditorBlock, EditorLine, EditorRegion, EditorSpan, EditorVisualLine,
    NodeId, PaintCommand, PaintList, Point, Rect, RichCluster, RichText, Secrecy, Size, SpanChip,
    TextAlign, TextMeasurer, TextSpan, TextStyle,
};
use std::cell::RefCell;
use std::sync::Arc;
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

fn is_styled(spec: &EditorSpec) -> bool {
    !spec.blocks.is_empty() || spec.spans.iter().any(EditorSpan::is_rich)
}

fn default_blocks(text: &str) -> Vec<EditorBlock> {
    let mut blocks = Vec::new();
    let mut base = 0;
    for part in text.split('\n') {
        let end = base + part.len();
        blocks.push(EditorBlock {
            start: base,
            end,
            indent_x: 0.0,
            hanging_indent_x: 0.0,
            pad_x: 0.0,
            pad_y: 0.0,
            margin_y: 0.0,
            background: None,
            bar_color: None,
            radius: 0.0,
            font: None,
            size: None,
            line_height: None,
        });
        base = end + 1;
    }
    blocks
}

fn cluster_x(clusters: &[RichCluster], line_start: usize, offset: usize) -> f32 {
    if clusters.is_empty() || offset <= line_start {
        return clusters
            .first()
            .map_or(0.0, |c| if c.rtl { c.x + c.width } else { c.x });
    }
    for c in clusters {
        if offset == c.range.start {
            return if c.rtl { c.x + c.width } else { c.x };
        }
        if offset > c.range.start && offset < c.range.end {
            let frac =
                (offset - c.range.start) as f32 / (c.range.end - c.range.start).max(1) as f32;
            return if c.rtl {
                c.x + c.width * (1.0 - frac)
            } else {
                c.x + c.width * frac
            };
        }
        if offset == c.range.end {
            return if c.rtl { c.x } else { c.x + c.width };
        }
    }
    clusters
        .iter()
        .map(|c| c.x + c.width)
        .fold(0.0f32, f32::max)
}

struct StyledBlockDraw {
    block_top: f32,
    block_bottom: f32,
    text_bounds: Rect,
    rich: Option<Arc<RichText>>,
    background: Option<Color>,
    bar_color: Option<Color>,
    radius: f32,
}

struct StyledLayout {
    visual_lines: Vec<EditorVisualLine>,
    blocks: Vec<StyledBlockDraw>,
    total_height: f32,
}

fn build_block_spans(
    text: &str,
    range: std::ops::Range<usize>,
    base: &TextStyle,
    spans: &[EditorSpan],
) -> Vec<TextSpan> {
    let mut out = Vec::new();
    let mut at = range.start;
    while at < range.end {
        let inside = spans.iter().find(|s| s.start <= at && at < s.end);
        let end = match inside {
            Some(s) => s.end,
            None => spans
                .iter()
                .map(|s| s.start)
                .filter(|&s| s > at)
                .min()
                .unwrap_or(range.end),
        }
        .min(range.end);
        let mut span = TextSpan::new(&text[at..end], base);
        if let Some(s) = inside {
            span.color = s.color;
            if let Some(font) = s.font {
                span.font = font;
            }
            if let Some(size) = s.size {
                span.size = size;
            }
            if let Some(weight) = s.weight {
                span.weight = weight;
            }
            span.italic = s.italic;
            span.strike = s.strike;
            if let Some(fill) = s.background {
                span.chip = Some(SpanChip {
                    fill,
                    border: None,
                    radius: if s.radius > 0.0 { s.radius } else { 4.0 },
                    pad_x: s.pad_x,
                });
            }
        }
        out.push(span);
        at = end;
    }
    out
}

fn layout_styled(spec: &EditorSpec, width: f32, measurer: &dyn TextMeasurer) -> StyledLayout {
    let wrap_w = wrap_width(spec, width).unwrap_or_else(|| width.max(1.0));
    let owned_blocks;
    let blocks = if spec.blocks.is_empty() {
        owned_blocks = default_blocks(&spec.text);
        owned_blocks.as_slice()
    } else {
        spec.blocks.as_slice()
    };
    let mut visual_lines = Vec::new();
    let mut draws = Vec::with_capacity(blocks.len());
    let mut cursor_y = 0.0f32;
    let len = spec.text.len();

    for block in blocks {
        let b_start = block.start.min(len);
        let b_end = block.end.min(len).max(b_start);
        cursor_y += block.margin_y;
        let block_top = cursor_y;
        cursor_y += block.pad_y;

        let block_style = TextStyle {
            font: block.font.unwrap_or(spec.style.font),
            size: block.size.unwrap_or(spec.style.size),
            line_height: block.line_height.unwrap_or(spec.style.line_height),
            align: TextAlign::Left,
            wrap: true,
            ..spec.style.clone()
        };
        let block_lh = line_height(&block_style);
        let text_x = block.indent_x + block.pad_x;
        let text_w = (wrap_w - block.indent_x - block.pad_x * 2.0).max(1.0);
        let block_text = &spec.text[b_start..b_end];

        if block_text.is_empty() {
            visual_lines.push(EditorVisualLine {
                start: b_start,
                end: b_start,
                wrapped: false,
                x: text_x,
                y: cursor_y,
                height: block_lh,
                clusters: Vec::new(),
            });
            let block_bottom = cursor_y + block_lh + block.pad_y;
            draws.push(StyledBlockDraw {
                block_top,
                block_bottom,
                text_bounds: Rect::new(text_x, cursor_y, text_w, block_lh),
                rich: None,
                background: block.background,
                bar_color: block.bar_color,
                radius: block.radius,
            });
            cursor_y = block_bottom + block.margin_y;
            continue;
        }

        let spans = build_block_spans(&spec.text, b_start..b_end, &block_style, &spec.spans);
        let rich = Arc::new(RichText::new(&block_style, spans));
        let layout = measurer.layout_rich(&rich, Some(text_w));
        let rl_lh = layout.line_height.max(1.0);
        let mut last_end = b_start;
        for rl in &layout.lines {
            let raw_start = (b_start + rl.range.start).min(b_end);
            let raw_end = (b_start + rl.range.end).min(b_end);
            let has_nl = spec.text[raw_start..raw_end].ends_with('\n');
            let line_end = if has_nl {
                raw_end.saturating_sub(1)
            } else {
                raw_end
            };
            let wrapped = raw_end < b_end && !has_nl;
            let clusters: Vec<RichCluster> = rl
                .clusters
                .iter()
                .filter_map(|c| {
                    let s = (b_start + c.range.start).min(b_end);
                    let e = (b_start + c.range.end).min(b_end);
                    if spec.text.get(s..e).is_some_and(|t| t.starts_with('\n')) {
                        return None;
                    }
                    Some(RichCluster {
                        range: s..e,
                        x: c.x,
                        width: c.width,
                        rtl: c.rtl,
                    })
                })
                .collect();
            visual_lines.push(EditorVisualLine {
                start: raw_start,
                end: line_end,
                wrapped,
                x: text_x,
                y: cursor_y + rl.top,
                height: rl_lh,
                clusters,
            });
            last_end = raw_end;
        }
        let mut rich_h = layout.height.max(block_lh);
        if block_text.ends_with('\n')
            && visual_lines
                .last()
                .is_none_or(|vl| vl.start < b_end || vl.end < b_end)
        {
            visual_lines.push(EditorVisualLine {
                start: b_end,
                end: b_end,
                wrapped: false,
                x: text_x,
                y: cursor_y + rich_h,
                height: rl_lh,
                clusters: Vec::new(),
            });
            rich_h += rl_lh;
        } else if visual_lines.is_empty() || last_end < b_end {
            visual_lines.push(EditorVisualLine {
                start: last_end,
                end: b_end,
                wrapped: false,
                x: text_x,
                y: cursor_y,
                height: rl_lh,
                clusters: Vec::new(),
            });
        }

        let block_bottom = cursor_y + rich_h + block.pad_y;
        draws.push(StyledBlockDraw {
            block_top,
            block_bottom,
            text_bounds: Rect::new(text_x, cursor_y, text_w, rich_h),
            rich: Some(rich),
            background: block.background,
            bar_color: block.bar_color,
            radius: block.radius,
        });
        cursor_y = block_bottom + block.margin_y;
    }

    if visual_lines.is_empty() {
        let lh = line_height(&spec.style);
        visual_lines.push(EditorVisualLine {
            start: 0,
            end: 0,
            wrapped: false,
            x: 0.0,
            y: 0.0,
            height: lh,
            clusters: Vec::new(),
        });
        cursor_y = lh;
    }

    StyledLayout {
        visual_lines,
        blocks: draws,
        total_height: cursor_y,
    }
}

pub fn measure(spec: &EditorSpec, width: f32, measurer: &dyn TextMeasurer) -> Size {
    if is_styled(spec) {
        let laid = layout_styled(spec, width, measurer);
        let lh = line_height(&spec.style);
        let min_h = spec.min_lines.max(1) as f32 * lh;
        let max_h = spec.max_lines.max(1) as f32 * lh;
        return Size::new(width, laid.total_height.clamp(min_h, max_h));
    }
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
        blocks: Vec::new(),
        selection: (at(spec.selection.0), at(spec.selection.1)),
        marked: spec.marked.map(|(from, to)| (at(from), at(to))),
        ..spec.clone()
    }
}

fn emit_styled(
    spec: &EditorSpec,
    id: &str,
    node: NodeId,
    viewport: Rect,
    measurer: &dyn TextMeasurer,
    paint: &mut PaintList,
) -> EditorRegion {
    let style = TextStyle {
        wrap: false,
        ..spec.style.clone()
    };
    let lh = line_height(&style);
    let laid = layout_styled(spec, viewport.width, measurer);
    let lines: Vec<EditorLine> = laid
        .visual_lines
        .iter()
        .map(|vl| EditorLine {
            start: vl.start,
            end: vl.end,
            wrapped: vl.wrapped,
        })
        .collect();
    let caret_at = spec.selection.1.min(spec.text.len());
    let caret_line = line_of(&lines, caret_at, spec.upstream);
    let caret_vl = &laid.visual_lines[caret_line];
    let caret_x = caret_vl.x + cluster_x(&caret_vl.clusters, caret_vl.start, caret_at);

    let content = Size::new(viewport.width, laid.total_height);
    let mut scroll = spec.scroll;
    if spec.reveal_caret {
        scroll.y = scroll
            .y
            .min(caret_vl.y)
            .max(caret_vl.y + caret_vl.height - viewport.height);
    }
    scroll.x = 0.0;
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

    for block in &laid.blocks {
        if block.block_bottom < scroll.y || block.block_top > scroll.y + viewport.height {
            continue;
        }
        let y = origin.y + block.block_top;
        let h = (block.block_bottom - block.block_top).max(1.0);
        if let Some(bg) = block.background {
            fill(paint, Rect::new(origin.x, y, viewport.width, h), bg, block.radius);
        }
        if let Some(bar) = block.bar_color {
            fill(paint, Rect::new(origin.x, y, 3.0, h), bar, 999.0);
        }
    }

    if spec.text.is_empty() && !spec.placeholder.is_empty() {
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
    if sel_start < sel_end {
        for vl in &laid.visual_lines {
            if vl.y + vl.height < scroll.y || vl.y > scroll.y + viewport.height {
                continue;
            }
            if sel_start <= vl.end && sel_end >= vl.start {
                let a = vl.x + cluster_x(&vl.clusters, vl.start, sel_start.max(vl.start));
                let mut b = vl.x + cluster_x(&vl.clusters, vl.start, sel_end.min(vl.end));
                if sel_end > vl.end && !vl.wrapped {
                    b += style.size * 0.35;
                }
                if b > a {
                    fill(
                        paint,
                        Rect::new(origin.x + a, origin.y + vl.y, b - a, vl.height),
                        spec.selection_color,
                        2.0,
                    );
                }
            }
        }
    }

    for block in &laid.blocks {
        if block.block_bottom < scroll.y || block.block_top > scroll.y + viewport.height {
            continue;
        }
        if let Some(rich) = &block.rich {
            paint.push(PaintCommand::RichText {
                bounds: Rect::new(
                    origin.x + block.text_bounds.x,
                    origin.y + block.text_bounds.y,
                    block.text_bounds.width,
                    block.text_bounds.height,
                ),
                text: Arc::clone(rich),
                select: None,
            });
        }
    }

    for vl in &laid.visual_lines {
        if vl.y + vl.height < scroll.y || vl.y > scroll.y + viewport.height {
            continue;
        }
        let y = origin.y + vl.y;
        for &(from, to) in &spec.misspelled {
            let typing = spec.focused && sel_start == sel_end && sel_end == to;
            if typing || from >= vl.end || to <= vl.start {
                continue;
            }
            let a = origin.x + vl.x + cluster_x(&vl.clusters, vl.start, from.max(vl.start));
            let b = origin.x + vl.x + cluster_x(&vl.clusters, vl.start, to.min(vl.end));
            let mut x = a;
            while x + SPELLING_DOT <= b {
                let dot = Rect::new(x, y + vl.height - SPELLING_DOT, SPELLING_DOT, SPELLING_DOT);
                fill(paint, dot, spec.misspelled_color, SPELLING_DOT * 0.5);
                x += SPELLING_DOT * 1.6;
            }
        }
        if let Some((from, to)) = spec.marked {
            if from < vl.end && to > vl.start {
                let a = origin.x + vl.x + cluster_x(&vl.clusters, vl.start, from.max(vl.start));
                let b = origin.x + vl.x + cluster_x(&vl.clusters, vl.start, to.min(vl.end));
                fill(
                    paint,
                    Rect::new(a, y + vl.height - 2.0, (b - a).max(1.0), 1.0),
                    style.color,
                    0.0,
                );
            }
        }
    }

    let caret_h = (caret_vl.height * 0.82).min(caret_vl.height);
    let caret = Rect::new(
        (origin.x + caret_x).min(viewport.right() - CARET_WIDTH),
        origin.y + caret_vl.y + (caret_vl.height - caret_h) * 0.5,
        CARET_WIDTH,
        caret_h,
    );
    let caret_command = (spec.focused && sel_start == sel_end).then(|| {
        fill(paint, caret, spec.caret_color, 1.0);
        paint.commands.len() - 1
    });

    EditorRegion {
        id: id.to_string(),
        node,
        value: spec.value.clone(),
        viewport,
        scroll,
        content,
        line_height: lh,
        lines,
        selection: spec.selection,
        display_text: spec.text.clone(),
        style,
        multiline: spec.multiline,
        submit_key: spec.submit_key,
        on_submit: spec.on_submit.clone(),
        catch_all: spec.catch_all,
        masked: false,
        spellcheck: spec.spellcheck,
        supports_formatting: spec.supports_formatting,
        visual_lines: laid.visual_lines,
        slack_people: spec.slack_people.clone(),
        caret,
        caret_command,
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
    if !masked && is_styled(spec) {
        return emit_styled(spec, id, node, viewport, measurer, paint);
    }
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
        supports_formatting: spec.supports_formatting,
        visual_lines: Vec::new(),
        slack_people: spec.slack_people.clone(),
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
            blocks: Vec::new(),
            supports_formatting: false,
            slack_people: Vec::new(),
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
