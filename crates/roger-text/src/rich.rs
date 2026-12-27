//! why: logical units independent of display scale, so measuring and painting break lines alike.

use crate::faces;
use crate::font::{hash_text, FontEngine, FxMap, MAX_TEXT_CACHE_ENTRIES};
use roger_core::{
    FaceGlyph, FontKind, FontWeight, PillLead, Rect, RichCluster, RichGlyph, RichLayout, RichLine,
    RichText, SpanBox, TextAlign, TextSpan,
};
use std::ops::Range;
use std::sync::Arc;
use unicode_bidi::{BidiInfo, Level};
use unicode_linebreak::{linebreaks, BreakOpportunity};
use unicode_segmentation::UnicodeSegmentation;

const WRAP_TOLERANCE: f32 = 0.51;

#[derive(Clone, Copy, PartialEq)]
enum Break {
    None,
    Allowed,
    Mandatory,
}

struct Glyph {
    ch: char,
    shaped: Option<FaceGlyph>,
    dx: f32,
    dy: f32,
}

struct Cluster {
    range: Range<usize>,
    span: u32,
    advance: f32,
    pad_left: f32,
    glyphs: Range<usize>,
    level: Level,
    brk: Break,
    space: bool,
}

pub(crate) struct Shaped {
    clusters: Vec<Cluster>,
    glyphs: Vec<Glyph>,
}

#[derive(Default)]
pub(crate) struct RichCache {
    shaped: FxMap<u64, (String, Arc<Shaped>)>,
    shaped_prev: FxMap<u64, (String, Arc<Shaped>)>,
    layouts: FxMap<(u64, u32), (String, Arc<RichLayout>)>,
    layouts_prev: FxMap<(u64, u32), (String, Arc<RichLayout>)>,
    last_layout: FxMap<u64, (String, Option<f32>, Arc<RichLayout>)>,
}

impl RichCache {
    pub(crate) fn clear(&mut self) {
        self.shaped.clear();
        self.shaped_prev.clear();
        self.layouts.clear();
        self.layouts_prev.clear();
        self.last_layout.clear();
    }
}

fn plain_matches(cached: &str, text: &RichText) -> bool {
    let mut rest = cached;
    for span in &text.spans {
        let Some(next) = rest.strip_prefix(span.text.as_str()) else {
            return false;
        };
        rest = next;
    }
    rest.is_empty()
}

fn width_compatible(
    text: &RichText,
    limit: Option<f32>,
    orig_limit: Option<f32>,
    layout: &RichLayout,
) -> bool {
    if text.align != TextAlign::Left {
        return false;
    }
    match limit {
        None => orig_limit.is_none() || layout.lines.len() <= 1,
        Some(w) => {
            w >= layout.width - 0.5
                && (layout.lines.len() <= 1 || orig_limit.is_some_and(|orig| w <= orig + 0.5))
        }
    }
}

fn rich_key(text: &RichText) -> u64 {
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    let mut mix = |v: u64| h = (h.rotate_left(23) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    mix(u64::from(text.size.to_bits()) << 32 | u64::from(text.line_height.to_bits()));
    mix((text.align as u64) << 1 | u64::from(text.wrap));
    for s in &text.spans {
        mix(hash_text(&s.text));
        mix(s.font.cache_key());
        mix(u64::from(s.size.to_bits()) << 32
            | (s.weight as u64) << 8
            | u64::from(s.italic) << 4
            | u64::from(s.underline) << 3
            | u64::from(s.strike) << 2
            | u64::from(s.action.is_some()) << 1
            | u64::from(s.chip.is_some()));
        mix(s.chip.map_or(0, |c| u64::from(c.pad_x.to_bits())));
        if let Some(pill) = &s.pill {
            mix(1);
            mix(hash_text(&pill.suffix));
            mix(u64::from(pill.suffix_size.to_bits()) << 32 | u64::from(pill.height.to_bits()));
            let lead_bits = match pill.lead {
                None => 0u64,
                Some(PillLead::Icon { size, .. }) => 1u64 << 32 | u64::from(size.to_bits()),
                Some(PillLead::Dot { size, .. }) => 2u64 << 32 | u64::from(size.to_bits()),
            };
            mix(lead_bits);
        }
    }
    h
}

const PILL_GAP: f32 = 5.0;

fn has_rtl(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32, 0x0590..=0x08FF | 0x200F | 0x202B | 0x202E | 0x2067
            | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
    })
}

impl FontEngine {
    pub(crate) fn is_simple_text(&self, text: &str, font: FontKind) -> bool {
        text.is_ascii()
            || !self.has_sans_font()
            || text
                .graphemes(true)
                .all(|g| faces::is_simple(g, |c| self.primary_has(font, c)))
    }

    pub(crate) fn rich_layout(&self, text: &RichText, max_width: Option<f32>) -> Arc<RichLayout> {
        let limit = if text.wrap {
            max_width.map(|w| w.max(0.0))
        } else {
            None
        };
        let key = rich_key(text);
        let align_width = max_width.filter(|_| text.align != TextAlign::Left);
        let width_key = limit.or(align_width).unwrap_or(-1.0).to_bits();

        {
            let cache = self.rich_cache.read();
            if let Some((cached, layout)) = cache
                .layouts
                .get(&(key, width_key))
                .or_else(|| cache.layouts_prev.get(&(key, width_key)))
            {
                if plain_matches(cached, text) {
                    return Arc::clone(layout);
                }
            }
            if let Some((cached, orig_limit, layout)) = cache.last_layout.get(&key) {
                if width_compatible(text, limit, *orig_limit, layout) && plain_matches(cached, text)
                {
                    return Arc::clone(layout);
                }
            }
        }

        let plain = text.plain_text();
        let cached = {
            let cache = self.rich_cache.read();
            cache
                .shaped
                .get(&key)
                .or_else(|| cache.shaped_prev.get(&key))
                .filter(|(t, _)| *t == plain)
                .map(|(_, s)| Arc::clone(s))
        };
        let shaped = cached.unwrap_or_else(|| {
            let shaped = Arc::new(self.shape_rich(text, &plain));
            let mut cache = self.rich_cache.write();
            if cache.shaped.len() >= MAX_TEXT_CACHE_ENTRIES {
                let old = std::mem::take(&mut cache.shaped);
                cache.shaped_prev = old;
            }
            cache.shaped.insert(key, (plain.clone(), Arc::clone(&shaped)));
            shaped
        });

        let layout = Arc::new(self.break_and_place(text, &shaped, limit, align_width));
        let mut cache = self.rich_cache.write();
        if cache.layouts.len() >= MAX_TEXT_CACHE_ENTRIES {
            let old = std::mem::take(&mut cache.layouts);
            cache.layouts_prev = old;
        }
        if cache.last_layout.len() >= MAX_TEXT_CACHE_ENTRIES {
            cache.last_layout.clear();
        }
        if text.align == TextAlign::Left {
            cache
                .last_layout
                .insert(key, (plain.clone(), limit, Arc::clone(&layout)));
        }
        cache
            .layouts
            .insert((key, width_key), (plain, Arc::clone(&layout)));
        layout
    }

    fn measure_plain_width(&self, text: &str, font: FontKind, weight: FontWeight, size: f32) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        if let Some(face) = self.primary_face(font) {
            return face
                .char_advances(text, weight, size, font.letter_spacing())
                .into_iter()
                .sum();
        }
        let mut total = 0.0f32;
        let mut prev = None;
        for ch in text.chars() {
            total += self.measure_char_step(ch, prev, font, weight, size, 1.0);
            prev = Some(ch);
        }
        total
    }

    fn shape_rich(&self, text: &RichText, plain: &str) -> Shaped {
        let bidi = has_rtl(plain).then(|| BidiInfo::new(plain, None));
        let level_at = |i: usize| bidi.as_ref().map_or(Level::ltr(), |b| b.levels[i]);
        let mut out = Shaped {
            clusters: Vec::with_capacity(plain.len()),
            glyphs: Vec::with_capacity(plain.len()),
        };
        let mut atomic_spans: Vec<Range<usize>> = Vec::new();

        let mut base = 0usize;
        for (idx, span) in text.spans.iter().enumerate() {
            let first = out.clusters.len();
            self.shape_span(span, idx as u32, base, &level_at, &mut out);
            let pad_x = span.chip.map_or(0.0, |c| c.pad_x);
            let lead_w = span.pill.as_ref().and_then(|p| p.lead).map_or(0.0, |lead| {
                let side = match lead {
                    PillLead::Icon { size, .. } | PillLead::Dot { size, .. } => size,
                };
                side + PILL_GAP
            });
            let suffix_w = span.pill.as_ref().map_or(0.0, |pill| {
                if pill.suffix.is_empty() {
                    0.0
                } else {
                    PILL_GAP
                        + self.measure_plain_width(
                            &pill.suffix,
                            FontKind::Sans.normal(),
                            FontWeight::Medium,
                            pill.suffix_size,
                        )
                }
            });
            let left_extra = pad_x + lead_w;
            let right_extra = pad_x + suffix_w;
            if out.clusters.len() > first && (left_extra > 0.0 || right_extra > 0.0) {
                out.clusters[first].pad_left = left_extra;
                out.clusters[first].advance += left_extra;
                let last = out.clusters.len() - 1;
                out.clusters[last].advance += right_extra;
            }
            if span.pill.is_some() && out.clusters.len() > first + 1 {
                atomic_spans.push(first..out.clusters.len() - 1);
            }
            base += span.text.len();
        }

        let mut next = 0usize;
        for (pos, opportunity) in linebreaks(plain) {
            while next < out.clusters.len() && out.clusters[next].range.end < pos {
                next += 1;
            }
            let Some(cluster) = out.clusters.get_mut(next) else {
                break;
            };
            if cluster.range.end == pos {
                cluster.brk = match opportunity {
                    BreakOpportunity::Mandatory if pos == plain.len() => Break::None,
                    BreakOpportunity::Mandatory => Break::Mandatory,
                    BreakOpportunity::Allowed => Break::Allowed,
                };
            }
        }
        for range in atomic_spans {
            for cluster in &mut out.clusters[range] {
                if cluster.brk == Break::Allowed {
                    cluster.brk = Break::None;
                }
            }
        }
        out
    }

    fn shape_span(
        &self,
        span: &TextSpan,
        idx: u32,
        base: usize,
        level_at: &dyn Fn(usize) -> Level,
        out: &mut Shaped,
    ) {
        let text = span.text.as_str();
        let shapes = self.has_sans_font();
        let weight = if span.font.is_mono() {
            FontWeight::Regular
        } else {
            span.weight
        };
        let letter_spacing = span.font.letter_spacing();
        let mut simple_run: Option<Range<usize>> = None;
        let mut run: Option<(Range<usize>, u16, Level)> = None;

        let flush_simple = |simple: &mut Option<Range<usize>>, out: &mut Shaped| {
            let Some(range) = simple.take() else {
                return;
            };
            let slice = &text[range.start - base..range.end - base];
            let shaped_adv = self
                .primary_face(span.font)
                .map(|face| face.char_advances(slice, weight, span.size, letter_spacing));
            let mut prev: Option<char> = None;
            let mut char_idx = 0usize;
            for (rel, cluster) in slice.grapheme_indices(true) {
                let start = range.start + rel;
                let end = start + cluster.len();
                let level = level_at(start);
                let blank = cluster.starts_with(['\n', '\r', '\t', ' ']);
                let ch = cluster.chars().next().unwrap_or(' ');
                let n_chars = cluster.chars().count();
                let advance = if ch == '\n' || ch == '\r' {
                    0.0
                } else if let Some(advs) = &shaped_adv {
                    advs[char_idx..char_idx + n_chars].iter().sum()
                } else {
                    self.measure_char_step(ch, prev, span.font, weight, span.size, 1.0)
                };
                char_idx += n_chars;
                let glyph_start = out.glyphs.len();
                if !ch.is_whitespace() && !ch.is_control() {
                    out.glyphs.push(Glyph {
                        ch,
                        shaped: None,
                        dx: 0.0,
                        dy: 0.0,
                    });
                }
                out.clusters.push(Cluster {
                    range: start..end,
                    span: idx,
                    advance,
                    pad_left: 0.0,
                    glyphs: glyph_start..out.glyphs.len(),
                    level,
                    brk: Break::None,
                    space: blank,
                });
                prev = Some(ch);
            }
        };

        for (at, cluster) in text.grapheme_indices(true) {
            let start = base + at;
            let end = start + cluster.len();
            let level = level_at(start);
            let blank = cluster.starts_with(['\n', '\r', '\t', ' ']);
            let simple = blank
                || !shapes
                || (!span.italic
                    // why: the shaper swaps mirrored brackets in right-to-left runs.
                    && !level.is_rtl()
                    && faces::is_simple(cluster, |c| self.primary_has(span.font, c)));
            if simple {
                if let Some(r) = run.take() {
                    shape_run(text, base, r, idx, weight, span.size, letter_spacing, out);
                }
                match &mut simple_run {
                    Some(range) => range.end = end,
                    None => simple_run = Some(start..end),
                }
                continue;
            }
            flush_simple(&mut simple_run, out);
            let face = faces::pick(cluster, span.font, span.italic);
            match &mut run {
                Some((range, f, l)) if *f == face && *l == level => range.end = end,
                _ => {
                    if let Some(r) = run.take() {
                        shape_run(text, base, r, idx, weight, span.size, letter_spacing, out);
                    }
                    run = Some((start..end, face, level));
                }
            }
        }
        flush_simple(&mut simple_run, out);
        if let Some(r) = run.take() {
            shape_run(text, base, r, idx, weight, span.size, letter_spacing, out);
        }
    }

    fn break_and_place(
        &self,
        text: &RichText,
        shaped: &Shaped,
        limit: Option<f32>,
        align_width: Option<f32>,
    ) -> RichLayout {
        let line_h = text.line_height_px();
        let lines = break_lines(&shaped.clusters, limit);
        let widest = lines.iter().map(|(_, w)| *w).fold(0.0f32, f32::max);
        let base_font = text.spans.first().map_or(FontKind::Sans, |s| s.font);
        let baseline_in_line = self.baseline_in_line(base_font, text.size, line_h);

        let mut layout = RichLayout {
            width: (widest * 64.0).ceil() / 64.0,
            height: lines.len().max(1) as f32 * line_h,
            line_height: line_h,
            lines: Vec::with_capacity(lines.len()),
            glyphs: Vec::with_capacity(shaped.glyphs.len()),
            boxes: Vec::new(),
        };

        for (row, (range, width)) in lines.into_iter().enumerate() {
            let top = row as f32 * line_h;
            let baseline = top + baseline_in_line;
            let clusters = &shaped.clusters[range.clone()];
            let slack = align_width.map_or(0.0, |w| w - width);
            let mut x = match text.align {
                TextAlign::Left => 0.0,
                TextAlign::Center => slack * 0.5,
                TextAlign::Right => slack,
            };

            let mut placed: Vec<RichCluster> = Vec::with_capacity(clusters.len());
            for i in visual_order(clusters) {
                let c = &clusters[i];
                let span = &text.spans[c.span as usize];
                let glyph_baseline = if let Some(pill) = &span.pill {
                    let pill_top = top + (line_h - pill.height) * 0.5;
                    pill_top + self.baseline_in_line(span.font, span.size, pill.height)
                } else {
                    baseline
                };
                for g in &shaped.glyphs[c.glyphs.clone()] {
                    layout.glyphs.push(RichGlyph {
                        ch: g.ch,
                        shaped: g.shaped,
                        span: c.span,
                        x: x + c.pad_left + g.dx,
                        y: glyph_baseline + g.dy,
                    });
                }
                if span.chip.is_some()
                    || span.pill.is_some()
                    || span.underline
                    || span.strike
                    || span.action.is_some()
                {
                    let rect = if let Some(pill) = &span.pill {
                        let pill_top = top + (line_h - pill.height) * 0.5;
                        Rect::new(x, pill_top, c.advance, pill.height)
                    } else {
                        let (a, d) = self.vertical_metrics(span.font, span.size);
                        let grow = if span.chip.is_some() { 1.0 } else { 0.0 };
                        Rect::new(x, baseline - a - grow, c.advance, a - d + grow * 2.0)
                    };
                    match layout.boxes.last_mut() {
                        Some(b)
                            if b.span == c.span
                                && (b.baseline - glyph_baseline).abs() < 0.01
                                && (b.rect.right() - x).abs() < 0.01 =>
                        {
                            b.rect.width += c.advance;
                        }
                        _ => layout.boxes.push(SpanBox {
                            span: c.span,
                            rect,
                            baseline: glyph_baseline,
                        }),
                    }
                }
                placed.push(RichCluster {
                    range: c.range.clone(),
                    x,
                    width: c.advance,
                    rtl: c.level.is_rtl(),
                });
                x += c.advance;
            }
            let line_start = layout.lines.last().map_or(0, |l| l.range.end);
            let start = clusters.first().map_or(line_start, |c| c.range.start);
            let end = clusters.last().map_or(start, |c| c.range.end);
            layout.lines.push(RichLine {
                range: start..end,
                top,
                width,
                clusters: placed,
            });
        }
        layout
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_run(
    text: &str,
    base: usize,
    (range, face, level): (Range<usize>, u16, Level),
    span: u32,
    weight: FontWeight,
    size: f32,
    letter_spacing: f32,
    out: &mut Shaped,
) {
    let source = &text[range.start - base..range.end - base];
    let Some(loaded) = faces::face(face) else {
        return;
    };
    let mut glyphs = loaded.shape(
        source,
        range.start,
        weight,
        size,
        level.is_rtl(),
        letter_spacing,
    );
    if level.is_rtl() {
        // why: shaping returns right-to-left runs in visual order, but clusters are kept in
        // logical order until the line is reordered. A stable sort keeps marks with their base.
        glyphs.sort_by_key(|g| g.cluster);
    }
    let mut i = 0;
    while i < glyphs.len() {
        let cluster = glyphs[i].cluster as usize;
        let glyph_start = out.glyphs.len();
        let mut pen = 0.0f32;
        while i < glyphs.len() && glyphs[i].cluster as usize == cluster {
            let g = &glyphs[i];
            out.glyphs.push(Glyph {
                ch: '\u{fffd}',
                shaped: Some(FaceGlyph {
                    face,
                    glyph: g.glyph,
                }),
                dx: pen + g.dx,
                dy: g.dy,
            });
            pen += g.advance;
            i += 1;
        }
        let end = glyphs.get(i).map_or(range.end, |g| g.cluster as usize);
        out.clusters.push(Cluster {
            range: cluster..end,
            span,
            advance: pen,
            pad_left: 0.0,
            glyphs: glyph_start..out.glyphs.len(),
            level,
            brk: Break::None,
            space: false,
        });
    }
}

fn trimmed_width(clusters: &[Cluster]) -> f32 {
    let end = clusters.iter().rposition(|c| !c.space).map_or(0, |i| i + 1);
    clusters[..end].iter().map(|c| c.advance).sum()
}

fn break_lines(clusters: &[Cluster], limit: Option<f32>) -> Vec<(Range<usize>, f32)> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut width = 0.0f32;
    let mut candidate: Option<usize> = None;
    let mut i = 0usize;
    // why: a zero limit is the min-content query, where words must stay whole.
    let min_content = limit == Some(0.0);

    while i < clusters.len() {
        let c = &clusters[i];
        if let Some(limit) = limit {
            let overflows = width + c.advance > limit + WRAP_TOLERANCE && !c.space && i > start;
            if overflows {
                let at = candidate.or((!min_content).then_some(i));
                if let Some(at) = at {
                    lines.push((start..at, trimmed_width(&clusters[start..at])));
                    start = at;
                    width = clusters[at..i].iter().map(|c| c.advance).sum();
                    candidate = None;
                    continue;
                }
            }
        }
        width += c.advance;
        i += 1;
        match c.brk {
            Break::Mandatory => {
                lines.push((start..i, trimmed_width(&clusters[start..i])));
                start = i;
                width = 0.0;
                candidate = None;
            }
            Break::Allowed => candidate = Some(i),
            Break::None => {}
        }
    }
    let ends_with_newline = clusters.last().is_some_and(|c| c.brk == Break::Mandatory);
    if start < clusters.len() || ends_with_newline {
        lines.push((start..clusters.len(), trimmed_width(&clusters[start..])));
    }
    lines
}

fn visual_order(clusters: &[Cluster]) -> Vec<usize> {
    if clusters.iter().all(|c| c.level == Level::ltr()) {
        return (0..clusters.len()).collect();
    }
    let levels: Vec<Level> = clusters.iter().map(|c| c.level).collect();
    BidiInfo::reorder_visual(&levels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{SpanChip, TextMeasurer, TextStyle, Color};

    fn rich(text: &str, size: f32) -> RichText {
        let style = TextStyle {
            size,
            ..TextStyle::default()
        };
        RichText::new(&style, vec![TextSpan::new(text, &style)])
    }

    fn faces_used(layout: &RichLayout) -> Vec<Option<u16>> {
        layout.glyphs.iter().map(|g| g.shaped.map(|s| s.face)).collect()
    }

    #[test]
    fn covered_text_keeps_the_unshaped_path() {
        let engine = FontEngine::new();
        let layout = engine.layout_rich(&rich("Plain café — ok", 14.0), None);
        assert!(faces_used(&layout).iter().all(Option::is_none));
    }

    #[test]
    fn every_script_resolves_to_a_real_glyph() {
        let engine = FontEngine::new();
        for text in [
            "日本語のテキスト", "简体中文", "한국어", "مرحبا بالعالم", "שלום עולם", "हिन्दी",
            "ภาษาไทย", "e\u{0301}a\u{0308}", "🎉👩‍👩‍👧‍👦🇬🇧👍🏽", "বাংলা",
        ] {
            let layout = engine.layout_rich(&rich(text, 14.0), None);
            assert!(!layout.glyphs.is_empty(), "{text}");
            for g in &layout.glyphs {
                if let Some(s) = g.shaped {
                    assert_ne!(s.glyph, 0, "{text} hit .notdef in face {}", s.face);
                }
            }
        }
    }

    #[test]
    fn emoji_sequences_form_one_cluster_and_rasterize_in_colour() {
        use roger_core::{FontWeight, GlyphRasterizer};
        let engine = FontEngine::new();
        for text in ["👩‍👩‍👧‍👦", "🇬🇧", "👍🏽", "1️⃣", "❤️"] {
            let layout = engine.layout_rich(&rich(text, 14.0), None);
            assert_eq!(layout.lines[0].clusters.len(), 1, "{text}");
            assert_eq!(layout.glyphs.len(), 1, "{text}");
            let shaped = layout.glyphs[0].shaped.expect("emoji are shaped");
            assert_eq!(shaped.face, faces::EMOJI);
            let raster = engine
                .rasterize_shaped(shaped, FontWeight::Regular, 28)
                .expect("emoji bitmap");
            assert!(raster.is_color);
            assert_eq!(raster.alpha.len() as u32, raster.width * raster.height * 4);
        }
    }

    #[test]
    fn right_to_left_runs_are_reordered_inside_left_to_right_text() {
        let engine = FontEngine::new();
        let text = "abc שלום def";
        let layout = engine.layout_rich(&rich(text, 14.0), None);
        let clusters = &layout.lines[0].clusters;
        assert!(clusters.windows(2).all(|w| w[0].x <= w[1].x));
        let hebrew: Vec<_> = clusters.iter().filter(|c| c.rtl).collect();
        assert_eq!(hebrew.len(), 4);
        assert!(hebrew.windows(2).all(|w| w[0].range.start > w[1].range.start));
        assert!(!clusters[0].rtl);
    }

    #[test]
    fn brackets_mirror_in_right_to_left_text() {
        let engine = FontEngine::new();
        let id = |t: &str| {
            let layout = engine.layout_rich(&rich(t, 14.0), None);
            let bracket = t.find('(').unwrap();
            let cluster = layout.lines[0]
                .clusters
                .iter()
                .find(|c| c.range.contains(&bracket))
                .unwrap()
                .clone();
            let g = layout.glyphs.iter().find(|g| (g.x - cluster.x).abs() < 1.0).unwrap();
            (g.ch, g.shaped)
        };
        assert_eq!(id("a (b)").0, '(');
        assert!(id("שלום (א)").1.is_some());
    }

    #[test]
    fn arabic_letters_join() {
        let engine = FontEngine::new();
        let joined = engine.layout_rich(&rich("ههه", 14.0), None);
        let ids: Vec<_> = joined.glyphs.iter().map(|g| g.shaped.unwrap().glyph).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids[0] != ids[1] && ids[1] != ids[2]);
    }

    #[test]
    fn cjk_breaks_between_ideographs_and_words_stay_whole() {
        let engine = FontEngine::new();
        let cjk = engine.layout_rich(&rich("日本語日本語日本語日本語", 14.0), Some(60.0));
        assert!(cjk.lines.len() >= 3);
        assert!(cjk.lines.iter().all(|l| l.width <= 60.5));
        let words = engine.layout_rich(&rich("alpha beta gamma", 14.0), Some(0.0));
        assert_eq!(words.lines.len(), 3);
        let long = engine.layout_rich(&rich(&"x".repeat(80), 14.0), Some(100.0));
        assert!(long.lines.len() > 3 && long.lines.iter().all(|l| l.width <= 100.6));
    }

    #[test]
    fn newlines_and_chips_shape_the_layout() {
        let engine = FontEngine::new();
        let style = TextStyle::default();
        assert_eq!(engine.layout_rich(&rich("a\n\nb", 13.0), None).lines.len(), 3);

        let bare = TextSpan::new("code", &style);
        let chip = TextSpan {
            chip: Some(SpanChip {
                fill: Color::WHITE,
                border: None,
                radius: 5.0,
                pad_x: 5.0,
            }),
            ..bare.clone()
        };
        let a = engine.layout_rich(&RichText::new(&style, vec![bare]), None);
        let b = engine.layout_rich(&RichText::new(&style, vec![chip]), None);
        assert!((b.lines[0].width - a.lines[0].width - 10.0).abs() < 0.01);
        assert_eq!(b.boxes.len(), 1);
        assert!((b.glyphs[0].x - 5.0).abs() < 0.01);
    }

    #[test]
    fn measured_width_reproduces_the_same_lines() {
        let engine = FontEngine::new();
        let text = rich("The quick brown fox jumps over the lazy dog, twice — 日本語 too.", 14.0);
        for w in [80.0, 133.0, 201.5, 300.0] {
            let a = engine.layout_rich(&text, Some(w));
            let b = engine.layout_rich(&text, Some(a.width));
            assert_eq!(a.lines.len(), b.lines.len());
        }
    }

    #[test]
    fn plain_text_with_uncovered_characters_uses_the_chain() {
        use roger_core::{GlyphRasterizer, Rect};
        let engine = FontEngine::new();
        let style = TextStyle::default();
        let glyphs = engine.layout_text("ok 日本 🎉", &style, Rect::new(10.0, 5.0, 300.0, 20.0), 2.0);
        assert_eq!(glyphs.len(), 5);
        assert!(glyphs[0].shaped.is_none() && glyphs[2].shaped.is_some());
        let metrics = engine.measure("ok 日本 🎉", &style, None);
        assert!(metrics.width > 50.0);
        let offsets = engine.shaped_caret_offsets("ok 日本 🎉", &style).expect("needs shaping");
        assert_eq!(offsets.len(), "ok 日本 🎉".chars().count() + 1);
        assert!(offsets.windows(2).all(|w| w[0] <= w[1]));
        assert!(engine.shaped_caret_offsets("plain", &style).is_none());
    }

    #[test]
    fn bold_mono_text_keeps_its_columns() {
        let engine = FontEngine::new();
        let style = TextStyle {
            font: FontKind::Mono,
            ..TextStyle::default()
        };
        let bold = TextSpan {
            weight: FontWeight::Bold,
            ..TextSpan::new("column 42", &style)
        };
        let regular = RichText::new(&style, vec![TextSpan::new("column 42", &style)]);
        let bold = RichText::new(&style, vec![bold]);
        let width = |t: &RichText| engine.layout_rich(t, None).lines[0].width;
        assert_eq!(width(&regular), width(&bold));
    }

    #[test]
    fn status_pill_reserves_lead_and_suffix_width_and_stays_unbroken() {
        use roger_core::{IconKind, PillLead, SpanPill};
        let engine = FontEngine::new();
        let style = TextStyle {
            size: 14.0,
            line_height: 1.62,
            ..TextStyle::default()
        };
        let plain = RichText::new(
            &style,
            vec![TextSpan {
                size: 12.5,
                weight: FontWeight::Medium,
                ..TextSpan::new("RETD-28", &style)
            }],
        );
        let pill_span = TextSpan {
            size: 12.5,
            weight: FontWeight::Medium,
            chip: Some(SpanChip {
                fill: Color::TRANSPARENT,
                border: None,
                radius: 6.0,
                pad_x: 7.0,
            }),
            pill: Some(SpanPill {
                lead: Some(PillLead::Icon {
                    kind: IconKind::TicketTodo,
                    color: Color::WHITE,
                    size: 13.0,
                }),
                suffix: "Todo".into(),
                suffix_color: Color::WHITE,
                suffix_size: 11.5,
                height: 21.0,
            }),
            ..TextSpan::new("RETD-28", &style)
        };
        let pill_only = RichText::new(&style, vec![pill_span.clone()]);
        let plain_l = engine.layout_rich(&plain, None);
        let pill_l = engine.layout_rich(&pill_only, None);
        assert_eq!(pill_l.boxes.len(), 1);
        assert!((pill_l.boxes[0].rect.height - 21.0).abs() < 0.01);
        assert!(
            pill_l.boxes[0].rect.width > plain_l.lines[0].width + 7.0 + 13.0 + 5.0 + 5.0 + 7.0,
            "pill box width {} should include padding, icon and suffix",
            pill_l.boxes[0].rect.width
        );
        assert!(
            (pill_l.glyphs[0].x - (7.0 + 13.0 + 5.0)).abs() < 0.01,
            "key text should start after pad_x + icon + gap, got {}",
            pill_l.glyphs[0].x
        );

        let wrapped = RichText::new(
            &style,
            vec![
                TextSpan::new("Prefix words ", &style),
                pill_span,
                TextSpan::new(" trailing.", &style),
            ],
        );
        let wrapped_l = engine.layout_rich(&wrapped, Some(pill_l.boxes[0].rect.width + 20.0));
        let pill_boxes: Vec<_> = wrapped_l.boxes.iter().filter(|b| b.span == 1).collect();
        assert_eq!(pill_boxes.len(), 1, "status pill must stay on one line");
    }
}
