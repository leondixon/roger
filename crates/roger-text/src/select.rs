//! why: only blocks in the frame are selectable, so a virtualised list must keep the anchor's.

use roger_core::{
    BlockBreak, Color, CornerRadii, FontWeight, PaintCommand, PaintList, Point, Rect, RichCluster,
    RichLayout, RichLine, RichText, Selectable, TextMeasurer, TextSpan, Transform,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPoint {
    pub block: String,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSelection {
    pub anchor: TextPoint,
    pub focus: TextPoint,
}

impl TextSelection {
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }
}

struct MapBlock {
    command: usize,
    select: Arc<Selectable>,
    text: Arc<RichText>,
    plain: String,
    layout: Arc<RichLayout>,
    bounds: Rect,
    transform: Transform,
    visible: Rect,
}

pub struct SelectionMap {
    blocks: Vec<MapBlock>,
}

pub struct BlockText<'a> {
    pub key: &'a str,
    pub text: &'a str,
    pub brk: BlockBreak,
    pub origin: Point,
}

pub struct Highlight {
    quads: Vec<(usize, PaintCommand)>,
}

impl Highlight {
    pub fn insert_into(self, paint: &mut PaintList) -> Vec<usize> {
        let mut inserted = Vec::with_capacity(self.quads.len());
        if self.quads.is_empty() {
            return inserted;
        }
        let mut quads = self.quads.into_iter().peekable();
        let commands = std::mem::take(&mut paint.commands);
        for (i, command) in commands.into_iter().enumerate() {
            while let Some((_, quad)) = quads.next_if(|(at, _)| *at == i) {
                inserted.push(paint.commands.len());
                paint.commands.push(quad);
            }
            paint.commands.push(command);
        }
        inserted
    }
}

impl SelectionMap {
    pub fn new(paint: &PaintList, measurer: &dyn TextMeasurer, scope: &str) -> Self {
        Self::collect(paint, measurer, |_, key| key.starts_with(scope))
    }

    pub fn collect(
        paint: &PaintList,
        measurer: &dyn TextMeasurer,
        wanted: impl Fn(usize, &str) -> bool,
    ) -> Self {
        let mut blocks = Vec::new();
        let mut transforms = vec![Transform::IDENTITY];
        let mut clips: Vec<Rect> = Vec::new();
        for (command, cmd) in paint.commands.iter().enumerate() {
            let transform = transforms.last().copied().unwrap_or_default();
            match cmd {
                PaintCommand::PushTransform(inner) => transforms.push(transform.then(*inner)),
                PaintCommand::PopTransform => {
                    transforms.pop();
                }
                PaintCommand::PushClip { bounds } => {
                    let clip = transform.apply_rect(*bounds);
                    clips.push(clips.last().map_or(clip, |outer| clip.intersect(*outer)));
                }
                PaintCommand::PopClip => {
                    clips.pop();
                }
                PaintCommand::RichText {
                    bounds,
                    text,
                    select: Some(select),
                } if wanted(command, &select.key) => {
                    let screen = transform.apply_rect(*bounds);
                    blocks.push(MapBlock {
                        command,
                        select: Arc::clone(select),
                        text: Arc::clone(text),
                        plain: text.plain_text(),
                        layout: measurer.layout_rich(text, Some(bounds.width)),
                        bounds: *bounds,
                        transform,
                        visible: clips.last().map_or(screen, |clip| screen.intersect(*clip)),
                    });
                }
                _ => {}
            }
        }
        Self { blocks }
    }

    pub fn is_over_text(&self, p: Point) -> bool {
        self.blocks.iter().filter(|b| b.visible.contains(p)).any(|b| {
            let local = b.local(p);
            b.layout.lines.iter().any(|line| {
                let y = local.y - line.top;
                let x0 = line.clusters.iter().map(|c| c.x).fold(f32::MAX, f32::min);
                (0.0..b.layout.line_height).contains(&y)
                    && (x0..x0 + line.width).contains(&local.x)
            })
        })
    }

    pub fn hit(&self, p: Point) -> Option<TextPoint> {
        let mut visible = self
            .blocks
            .iter()
            .filter(|b| b.visible.width > 0.0 && b.visible.height > 0.0)
            .peekable();
        visible.peek()?;
        let mut first: Option<&MapBlock> = None;
        let mut last: Option<&MapBlock> = None;
        for block in visible {
            if first.is_none_or(|cur| block.visible.y < cur.visible.y - 0.5) {
                first = Some(block);
            }
            if last.is_none_or(|cur| block.visible.bottom() >= cur.visible.bottom() - 0.5) {
                last = Some(block);
            }
        }
        if let Some(first) = first {
            if p.y < first.visible.y - first.layout.line_height.max(1.0) * 0.5 {
                return Some(TextPoint {
                    block: first.select.key.clone(),
                    offset: 0,
                });
            }
        }
        if let Some(last) = last {
            if p.y > last.visible.bottom() + last.layout.line_height.max(1.0) * 0.5 {
                return Some(TextPoint {
                    block: last.select.key.clone(),
                    offset: last.plain.len(),
                });
            }
        }
        let (block, _) = self.nearest_block(p)?;
        Some(block.hit(p))
    }

    pub fn hit_near(&self, p: Point) -> Option<TextPoint> {
        let (block, vertical_gap) = self.nearest_block(p)?;
        if vertical_gap > block.layout.line_height.max(1.0) * 0.75 {
            return None;
        }
        Some(block.hit(p))
    }

    fn nearest_block(&self, p: Point) -> Option<(&MapBlock, f32)> {
        let gap = |lo: f32, hi: f32, v: f32| (lo - v).max(v - hi).max(0.0);
        let block = self
            .blocks
            .iter()
            .filter(|b| b.visible.width > 0.0 && b.visible.height > 0.0)
            .min_by(|a, b| {
                let distance = |b: &MapBlock| {
                    let r = b.visible;
                    (gap(r.y, r.bottom(), p.y), gap(r.x, r.right(), p.x))
                };
                let (a, b) = (distance(a), distance(b));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            })?;
        let r = block.visible;
        Some((block, gap(r.y, r.bottom(), p.y)))
    }

    pub fn word_at(&self, point: &TextPoint) -> Option<TextSelection> {
        let block = &self.blocks[self.index_of(point)?];
        let (start, word) = block
            .plain
            .split_word_bound_indices()
            .take_while(|(start, _)| *start <= point.offset)
            .last()?;
        Some(block.select_range(start..start + word.len()))
    }

    pub fn block_at(&self, point: &TextPoint) -> Option<TextSelection> {
        let block = &self.blocks[self.index_of(point)?];
        Some(block.select_range(0..block.plain.len()))
    }

    pub fn line_at(&self, point: &TextPoint) -> Option<TextSelection> {
        let block = &self.blocks[self.index_of(point)?];
        let line = block
            .layout
            .lines
            .iter()
            .take_while(|line| line.range.start <= point.offset)
            .last()?;
        let end = line.range.end.min(block.plain.len());
        let text = block.plain[line.range.start..end].trim_end_matches(['\n', '\r']);
        Some(block.select_range(line.range.start..line.range.start + text.len()))
    }

    pub fn blocks(&self) -> impl Iterator<Item = BlockText<'_>> {
        self.blocks.iter().map(|block| BlockText {
            key: &block.select.key,
            text: &block.plain,
            brk: block.select.brk,
            origin: Point::new(
                block.transform.apply_rect(block.bounds).x,
                block.transform.apply_rect(block.bounds).y,
            ),
        })
    }

    pub fn highlight_each(
        &self,
        color: Color,
        span: impl Fn(&str) -> Option<Range<usize>>,
    ) -> (Highlight, Vec<Rect>) {
        let mut quads = Vec::new();
        let mut visible = Vec::new();
        for block in &self.blocks {
            let Some(range) = span(&block.select.key) else {
                continue;
            };
            let range = block.boundary(range.start)..block.boundary(range.end);
            for bounds in block.local_rects(&range) {
                let on_screen = block.transform.apply_rect(bounds).intersect(block.visible);
                if on_screen.width > 0.0 && on_screen.height > 0.0 {
                    visible.push(on_screen);
                }
                let quad = PaintCommand::Rect {
                    bounds,
                    radii: CornerRadii::zero(),
                    fill: color,
                    border: None,
                    shadow: None,
                };
                quads.push((block.command, quad));
            }
        }
        (Highlight { quads }, visible)
    }

    pub fn all(&self) -> Option<TextSelection> {
        let (first, last) = (self.blocks.first()?, self.blocks.last()?);
        Some(TextSelection {
            anchor: first.select_range(0..0).anchor,
            focus: last.select_range(0..last.plain.len()).focus,
        })
    }

    pub fn rects(&self, selection: &TextSelection) -> Vec<Rect> {
        self.ranges(selection)
            .flat_map(|(block, range)| {
                block.local_rects(&range).into_iter().filter_map(|rect| {
                    let rect = block.transform.apply_rect(rect).intersect(block.visible);
                    (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
                })
            })
            .collect()
    }

    pub fn highlight(&self, selection: &TextSelection, color: Color) -> Highlight {
        let mut quads = Vec::new();
        for (block, range) in self.ranges(selection) {
            for bounds in block.local_rects(&range) {
                let quad = PaintCommand::Rect {
                    bounds,
                    radii: CornerRadii::zero(),
                    fill: color,
                    border: None,
                    shadow: None,
                };
                quads.push((block.command, quad));
            }
        }
        Highlight { quads }
    }

    pub fn plain_text(&self, selection: &TextSelection) -> String {
        let mut out = String::new();
        for (i, (block, range)) in self.ranges(selection).enumerate() {
            if i > 0 {
                out.push_str(match block.select.brk {
                    BlockBreak::Paragraph => "\n\n",
                    BlockBreak::Line => "\n",
                    BlockBreak::Cell => "\t",
                });
            }
            out.push_str(&block.plain[range]);
        }
        out
    }

    pub fn markdown(&self, selection: &TextSelection) -> String {
        let ranges: Vec<_> = self.ranges(selection).collect();
        let mut out = String::new();
        for (i, (block, range)) in ranges.iter().enumerate() {
            let marked = ranges.len() > 1 || *range == (0..block.plain.len());
            let select = &block.select;
            if i > 0 {
                match select.brk {
                    BlockBreak::Paragraph => {
                        out.push('\n');
                        out.push_str(select.blank_line.trim_end());
                        out.push('\n');
                    }
                    BlockBreak::Line => out.push('\n'),
                    BlockBreak::Cell => out.push_str(" | "),
                }
            }
            let body = markdown_source(&block.text, range);
            if marked {
                out.push_str(&select.prefix);
                out.push_str(&body.replace('\n', &format!("\n{}", select.line_prefix)));
                out.push_str(&select.suffix);
            } else {
                out.push_str(&body);
            }
        }
        out
    }

    fn index_of(&self, point: &TextPoint) -> Option<usize> {
        self.blocks.iter().position(|b| b.select.key == point.block)
    }

    fn ranges(
        &self,
        selection: &TextSelection,
    ) -> impl Iterator<Item = (&MapBlock, Range<usize>)> + '_ {
        let place = |point: &TextPoint| {
            let index = self.index_of(point)?;
            Some((index, self.blocks[index].boundary(point.offset)))
        };
        let ends = place(&selection.anchor).zip(place(&selection.focus));
        let (from, to) = ends.map_or(((0, 0), (0, 0)), |(a, b)| (a.min(b), a.max(b)));
        let count = if from == to { 0 } else { to.0 - from.0 + 1 };
        self.blocks[from.0.min(self.blocks.len())..]
            .iter()
            .take(count)
            .enumerate()
            .map(move |(i, block)| {
                let start = if i == 0 { from.1 } else { 0 };
                let end = if i + 1 == count { to.1 } else { block.plain.len() };
                (block, start..end)
            })
    }
}

impl MapBlock {
    fn hit(&self, p: Point) -> TextPoint {
        let gap = |lo: f32, hi: f32, v: f32| (lo - v).max(v - hi).max(0.0);
        let local = self.local(p);
        let line_height = self.layout.line_height.max(1.0);
        let line = self.layout.lines.iter().min_by(|a, b| {
            let distance = |l: &RichLine| gap(l.top, l.top + line_height, local.y);
            distance(a).total_cmp(&distance(b))
        });
        TextPoint {
            block: self.select.key.clone(),
            offset: line.map_or(0, |line| offset_at(line, &self.plain, local.x)),
        }
    }

    fn local(&self, p: Point) -> Point {
        let p = self.transform.invert(p);
        Point::new(p.x - self.bounds.x, p.y - self.bounds.y)
    }

    fn boundary(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.plain.len());
        while !self.plain.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn select_range(&self, range: Range<usize>) -> TextSelection {
        let point = |offset| TextPoint {
            block: self.select.key.clone(),
            offset,
        };
        TextSelection {
            anchor: point(range.start),
            focus: point(range.end),
        }
    }

    fn local_rects(&self, range: &Range<usize>) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for line in &self.layout.lines {
            let origin = Point::new(self.bounds.x, self.bounds.y + line.top);
            out.extend(rects_in_clusters(
                &line.clusters,
                &self.plain,
                range,
                origin,
                self.layout.line_height,
            ));
        }
        out
    }
}

pub fn rects_in_clusters(
    clusters: &[RichCluster],
    plain: &str,
    range: &Range<usize>,
    origin: Point,
    line_height: f32,
) -> Vec<Rect> {
    const LINE_BREAK_WIDTH: f32 = 5.0;
    let mut out: Vec<Rect> = Vec::new();
    for c in clusters {
        if c.range.start >= range.end || c.range.end <= range.start {
            continue;
        }
        let is_break = plain
            .get(c.range.clone())
            .is_some_and(|s| s.starts_with('\n'));
        let width = if is_break { LINE_BREAK_WIDTH } else { c.width };
        let x = origin.x + c.x;
        match out.last_mut() {
            Some(last) if (last.right() - x).abs() < 0.5 => last.width = x + width - last.x,
            _ => out.push(Rect::new(x, origin.y, width, line_height)),
        }
    }
    out
}

pub fn offset_at_clusters(
    clusters: &[RichCluster],
    line_range: &Range<usize>,
    plain: &str,
    x: f32,
) -> usize {
    let nearest = clusters
        .iter()
        .filter(|c| {
            !plain
                .get(c.range.clone())
                .is_some_and(|s| s.starts_with(['\n', '\r']))
        })
        .min_by(|a, b| {
            let distance = |c: &RichCluster| (c.x - x).max(x - c.x - c.width).max(0.0);
            distance(a).total_cmp(&distance(b))
        });
    match nearest {
        Some(c) if (x < c.x + c.width * 0.5) != c.rtl => c.range.start,
        Some(c) => c.range.end,
        None => line_range.start,
    }
}

pub fn x_at_clusters(clusters: &[RichCluster], line_range: &Range<usize>, offset: usize) -> f32 {
    if clusters.is_empty() || offset <= line_range.start {
        return clusters.first().map_or(0.0, |c| if c.rtl { c.x + c.width } else { c.x });
    }
    for c in clusters {
        if offset == c.range.start {
            return if c.rtl { c.x + c.width } else { c.x };
        }
        if offset > c.range.start && offset < c.range.end {
            let frac = (offset - c.range.start) as f32 / (c.range.end - c.range.start).max(1) as f32;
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

fn offset_at(line: &RichLine, plain: &str, x: f32) -> usize {
    offset_at_clusters(&line.clusters, &line.range, plain, x)
}

#[derive(PartialEq, Clone, Copy, Default)]
struct Marks<'a> {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    href: Option<&'a str>,
}

impl<'a> Marks<'a> {
    fn of(span: &'a TextSpan, base: FontWeight) -> Self {
        let padded = span.chip.is_some_and(|c| c.pad_x > 0.0);
        let mono = span.font.is_mono();
        // why: lines of a code block are mono without a padded chip, and their colours and
        // slanted comments mean nothing in Markdown.
        if mono && !padded && span.href.is_none() {
            return Self::default();
        }
        let is_bold = |w: FontWeight| matches!(w, FontWeight::SemiBold | FontWeight::Bold);
        Self {
            bold: is_bold(span.weight) && !is_bold(base),
            italic: span.italic,
            strike: span.strike,
            code: mono && padded && span.href.is_none(),
            href: span.href.as_deref(),
        }
    }

    fn wrap(self, text: &str, out: &mut String) {
        let core = text.trim();
        if core.is_empty() || self == Self::default() {
            out.push_str(text);
            return;
        }
        let lead = text.len() - text.trim_start().len();
        let open: String = [(self.bold, "**"), (self.italic, "_"), (self.strike, "~~")]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, mark)| *mark)
            .collect();
        let close: String = [(self.strike, "~~"), (self.italic, "_"), (self.bold, "**")]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, mark)| *mark)
            .collect();
        out.push_str(&text[..lead]);
        out.push_str(&open);
        if self.code {
            let fence = if core.contains('`') { "``" } else { "`" };
            out.extend([fence, core, fence]);
        } else if let Some(href) = self.href {
            let spaced = href.contains([' ', '(', ')', ':']) && !href.contains("://");
            let (l, r) = if spaced { ("(<", ">)") } else { ("(", ")") };
            out.extend(["[", core, "]", l, href, r]);
        } else {
            out.push_str(core);
        }
        out.push_str(&close);
        out.push_str(&text[lead + core.len()..]);
    }
}

fn markdown_source(text: &RichText, range: &Range<usize>) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let mut marks = Marks::default();
    let mut at = 0;
    for span in &text.spans {
        let start = range.start.clamp(at, at + span.text.len()) - at;
        let end = range.end.clamp(at, at + span.text.len()) - at;
        at += span.text.len();
        if start == end {
            continue;
        }
        let next = Marks::of(span, text.weight);
        if next != marks {
            marks.wrap(&run, &mut out);
            run.clear();
            marks = next;
        }
        run.push_str(&span.text[start..end]);
    }
    marks.wrap(&run, &mut out);
    out
}
