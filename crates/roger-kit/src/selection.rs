use crate::scroll::Scrolls;
use roger_core::{BlockBreak, Color, FrameOutput, HitRegion, NodeId, Point, Rect, TextMeasurer};
use roger_text::select::{SelectionMap, TextPoint, TextSelection};
use serde::{Deserialize, Serialize};
use std::ops::Range;

const EDGE: f32 = 12.0;
const MIN_SPEED: f32 = 90.0;
const MAX_SPEED: f32 = 1800.0;
const SPEED_PER_PIXEL: f32 = 14.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selected {
    pub text: String,
    pub region: String,
    pub bounds: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectionContext {
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Unit {
    Char,
    Word,
    Line,
}

impl Unit {
    fn around(self, map: &SelectionMap, point: TextPoint) -> TextSelection {
        let span = match self {
            Self::Char => None,
            Self::Word => map.word_at(&point),
            Self::Line => map.line_at(&point),
        };
        span.unwrap_or_else(|| TextSelection {
            anchor: point.clone(),
            focus: point,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Block {
    key: String,
    brk: BlockBreak,
    text: String,
    // why: orders blocks that were never on screen together.
    y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Area {
    region: String,
    marked: bool,
    scrolls: Vec<String>,
    unit: Unit,
    origin: TextSelection,
    ends: TextSelection,
    blocks: Vec<Block>,
}

// why: Markdown, code and diffs number the blocks of one document as `key/0/1`.
fn document_of(mut key: &str) -> &str {
    while let Some((head, tail)) = key.rsplit_once('/') {
        if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        key = head;
    }
    key
}

impl Area {
    fn map(&self, frame: &FrameOutput, measurer: &dyn TextMeasurer) -> Option<SelectionMap> {
        let paint = &frame.paint_list;
        if !self.marked {
            let map = SelectionMap::collect(paint, measurer, |_, key| {
                document_of(key) == self.region
            });
            return Some(map);
        }
        let regions = &frame.interaction.text_regions;
        let (from, to) = regions.iter().find(|r| r.id == self.region)?.commands;
        Some(SelectionMap::collect(paint, measurer, |i, _| {
            (from..to).contains(&i)
        }))
    }

    fn index(&self, key: &str) -> Option<usize> {
        self.blocks.iter().position(|b| b.key == key)
    }

    fn place(&self, point: &TextPoint) -> Option<(usize, usize)> {
        Some((self.index(&point.block)?, point.offset))
    }

    fn remember(&mut self, map: &SelectionMap, frame: &FrameOutput) -> bool {
        let scrolled = self
            .scrolls
            .iter()
            .find_map(|id| frame.interaction.scroll(id))
            .map_or(0.0, |s| s.offset.y);
        let mut unchanged = true;
        let mut ahead: Vec<Block> = Vec::new();
        let mut next: Option<usize> = None;
        for seen in map.blocks() {
            let block = Block {
                key: seen.key.to_string(),
                brk: seen.brk,
                text: seen.text.to_string(),
                y: seen.origin.y + scrolled,
            };
            match self.index(&block.key) {
                Some(mut at) => {
                    let old = &self.blocks[at].text;
                    for end in [&self.ends.anchor, &self.ends.focus] {
                        if end.block == block.key {
                            let kept = old.get(..end.offset);
                            unchanged &= kept.is_some() && block.text.get(..end.offset) == kept;
                        }
                    }
                    self.blocks[at] = block;
                    let count = ahead.len();
                    self.blocks.splice(at..at, ahead.drain(..));
                    at += count;
                    next = Some(at + 1);
                }
                None => match next {
                    Some(at) => {
                        self.blocks.insert(at, block);
                        next = Some(at + 1);
                    }
                    None => ahead.push(block),
                },
            }
        }
        if let Some(first) = ahead.first() {
            let at = self.blocks.partition_point(|b| b.y <= first.y);
            self.blocks.splice(at..at, ahead);
        }
        unchanged
    }

    fn extend(&mut self, map: &SelectionMap, point: TextPoint) {
        let span = self.unit.around(map, point);
        let origin = &self.origin;
        self.ends = if self.place(&span.anchor) < self.place(&origin.anchor) {
            TextSelection {
                anchor: origin.focus.clone(),
                focus: span.anchor,
            }
        } else {
            let past = self.place(&span.focus) > self.place(&origin.focus);
            TextSelection {
                anchor: origin.anchor.clone(),
                focus: if past { span.focus } else { origin.focus.clone() },
            }
        };
    }

    fn ordered(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.place(&self.ends.anchor)?;
        let b = self.place(&self.ends.focus)?;
        (a != b).then_some((a.min(b), a.max(b)))
    }

    fn range_in(&self, index: usize) -> Option<Range<usize>> {
        let (from, to) = self.ordered()?;
        if index < from.0 || index > to.0 {
            return None;
        }
        let text = &self.blocks[index].text;
        let start = if index == from.0 { from.1 } else { 0 };
        let end = if index == to.0 { to.1 } else { text.len() };
        Some(start.min(text.len())..end.min(text.len()))
    }

    fn text(&self) -> String {
        let mut out = String::new();
        let Some((from, to)) = self.ordered() else {
            return out;
        };
        for index in from.0..=to.0 {
            let block = &self.blocks[index];
            if index > from.0 {
                out.push_str(block_break_str(block.brk));
            }
            let range = self.range_in(index).unwrap_or_default();
            out.push_str(block.text.get(range).unwrap_or_default());
        }
        out
    }

    fn context(&self, max_before: usize, max_after: usize) -> Option<SelectionContext> {
        let (from, to) = self.ordered()?;
        let mut before_raw = String::new();
        for (index, block) in self.blocks[..=from.0].iter().enumerate() {
            if index > 0 {
                before_raw.push_str(block_break_str(block.brk));
            }
            if index == from.0 {
                let end = from.1.min(block.text.len());
                before_raw.push_str(block.text.get(..end).unwrap_or_default());
            } else {
                before_raw.push_str(&block.text);
            }
        }
        let mut after_raw = String::new();
        for (offset, block) in self.blocks[to.0..].iter().enumerate() {
            if offset > 0 {
                after_raw.push_str(block_break_str(block.brk));
            }
            if offset == 0 {
                let start = to.1.min(block.text.len());
                after_raw.push_str(block.text.get(start..).unwrap_or_default());
            } else {
                after_raw.push_str(&block.text);
            }
        }
        Some(SelectionContext {
            before: take_tail_chars(&before_raw, max_before),
            after: take_head_chars(&after_raw, max_after),
        })
    }
}

fn block_break_str(brk: BlockBreak) -> &'static str {
    match brk {
        BlockBreak::Paragraph => "\n\n",
        BlockBreak::Line => "\n",
        BlockBreak::Cell => "\t",
    }
}

fn take_tail_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 || s.is_empty() {
        return String::new();
    }
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    let skip = total - max_chars;
    let cut = s
        .char_indices()
        .nth(skip)
        .map_or(s.len(), |(idx, _)| idx);
    let slice = &s[cut..];
    let prev = s[..cut].chars().next_back();
    let next = slice.chars().next();
    let mid_word = prev.is_some_and(|c| !c.is_whitespace())
        && next.is_some_and(|c| !c.is_whitespace());
    if mid_word {
        if let Some(ws) = slice.find(char::is_whitespace) {
            return slice[ws..].trim_start().to_string();
        }
    }
    slice.trim_start().to_string()
}

fn take_head_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 || s.is_empty() {
        return String::new();
    }
    let Some((cut, _)) = s.char_indices().nth(max_chars) else {
        return s.to_string();
    };
    let slice = &s[..cut];
    let prev = slice.chars().next_back();
    let next = s[cut..].chars().next();
    let mid_word = prev.is_some_and(|c| !c.is_whitespace())
        && next.is_some_and(|c| !c.is_whitespace());
    if mid_word {
        if let Some(ws) = slice.rfind(char::is_whitespace) {
            return slice[..ws].trim_end().to_string();
        }
    }
    slice.trim_end().to_string()
}

pub(crate) fn on_link(frame: &FrameOutput, p: Point) -> bool {
    let Some(hit) = frame.hit_test(p) else {
        return false;
    };
    let id = hit.node_id.0;
    let texts = &frame.interaction.texts;
    texts.iter().any(|t| t.span.first < id && id <= t.span.last)
}

// why: a button around plain selectable text takes the press, not the text.
pub(crate) fn press_target(frame: &FrameOutput, p: Point) -> Option<&HitRegion> {
    let hit = frame.hit_test(p)?;
    let plain = hit.action.is_none()
        && !hit.focusable
        && frame
            .interaction
            .texts
            .iter()
            .any(|t| t.span.first == hit.node_id.0);
    if !plain {
        return Some(hit);
    }
    let passage = frame
        .interaction
        .text_regions
        .iter()
        .filter(|r| r.span.contains(hit.node_id))
        .map(|r| r.span.first)
        .max()
        .unwrap_or(0);
    let around = frame.hit_regions.iter().rev().find(|r| {
        r.action.is_some()
            && r.node_id.0 >= passage
            && r.bounds.contains(p)
            && holds(frame, r.node_id, hit.node_id)
    });
    Some(around.unwrap_or(hit))
}

fn holds(frame: &FrameOutput, outer: NodeId, inner: NodeId) -> bool {
    let mut last = outer;
    while let Some(child) = frame.ui_tree.get(last).and_then(|n| n.children.last()) {
        last = *child;
    }
    outer.0 <= inner.0 && inner.0 <= last.0
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PageSelection {
    area: Option<Area>,
    shown: Option<Selected>,
    dragging: bool,
    painted: Vec<usize>,
    autoscroll: Vec<(String, f32, f32)>,
}

impl PageSelection {
    pub fn shown(&self) -> Option<&Selected> {
        self.shown.as_ref()
    }

    pub fn has_region(&self) -> bool {
        self.area.is_some()
    }

    pub fn has_text(&self) -> bool {
        self.area.as_ref().is_some_and(|a| a.ordered().is_some())
    }

    pub fn text(&self) -> Option<String> {
        self.area
            .as_ref()
            .map(Area::text)
            .filter(|text| !text.is_empty())
    }

    pub fn context(&self, max_before: usize, max_after: usize) -> Option<SelectionContext> {
        self.area.as_ref()?.context(max_before, max_after)
    }

    pub fn autoscroll(&self) -> &[(String, f32, f32)] {
        &self.autoscroll
    }

    pub fn clear(&mut self) {
        self.area = None;
        self.shown = None;
        self.release();
    }

    pub fn forget_paint(&mut self) {
        self.painted.clear();
    }

    pub fn release(&mut self) {
        self.dragging = false;
        self.autoscroll.clear();
    }

    pub fn press(
        &mut self,
        p: Point,
        hit: &HitRegion,
        clicks: u32,
        extend: bool,
        frame: &FrameOutput,
        measurer: &dyn TextMeasurer,
    ) -> bool {
        let f = &frame.interaction;
        let marked = f.text_regions.iter().find(|r| r.span.contains(hit.node_id));
        let (region, marked) = match marked {
            Some(region) => (region.id.clone(), true),
            None => match f.texts.iter().find(|t| t.span.contains(hit.node_id)) {
                Some(text) => (document_of(&text.key).to_string(), false),
                None => return false,
            },
        };
        let unit = match clicks {
            0 | 1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let kept = self
            .area
            .take()
            .filter(|a| extend && a.region == region && a.marked == marked);
        let extending = kept.is_some();
        let nowhere = TextPoint {
            block: String::new(),
            offset: 0,
        };
        let empty = TextSelection {
            anchor: nowhere.clone(),
            focus: nowhere,
        };
        let mut area = kept.unwrap_or_else(|| Area {
            region,
            marked,
            scrolls: f
                .scrolls
                .iter()
                .filter(|s| s.span.contains(hit.node_id))
                .map(|s| s.id.clone())
                .collect(),
            unit,
            origin: empty.clone(),
            ends: empty,
            blocks: Vec::new(),
        });
        self.shown = None;
        let Some(map) = area.map(frame, measurer) else {
            return false;
        };
        area.remember(&map, frame);
        let point = if extending {
            map.hit(p)
        } else {
            map.hit_near(p)
        };
        let Some(point) = point else {
            return false;
        };
        area.unit = unit;
        if extending {
            let anchor = area.ends.anchor.clone();
            area.origin = TextSelection {
                anchor: anchor.clone(),
                focus: anchor,
            };
            area.extend(&map, point);
        } else {
            area.origin = unit.around(&map, point);
            area.ends = area.origin.clone();
        }
        self.area = Some(area);
        self.dragging = true;
        true
    }

    pub fn drag(
        &mut self,
        p: Point,
        frame: &FrameOutput,
        measurer: &dyn TextMeasurer,
        scrolls: &Scrolls,
    ) {
        self.follow(p, frame, measurer);
        self.autoscroll.clear();
        let Some(area) = &self.area else {
            return;
        };
        let speed = |from: f32, to: f32, at: f32| {
            let past = (at - (to - EDGE)).max(0.0) + (at - (from + EDGE)).min(0.0);
            if past == 0.0 {
                return 0.0;
            }
            (past.abs() * SPEED_PER_PIXEL).clamp(MIN_SPEED, MAX_SPEED) * past.signum()
        };
        let (mut across, mut down) = (false, false);
        for id in &area.scrolls {
            let (Some(region), Some(state)) = (frame.interaction.scroll(id), scrolls.get(id)) else {
                continue;
            };
            let b = region.bounds;
            let mut x = speed(b.x, b.right(), p.x);
            let mut y = speed(b.y, b.bottom(), p.y);
            if across || !region.axis.horizontal() || !state.can_scroll(x.signum(), 0.0) {
                x = 0.0;
            }
            if down || !region.axis.vertical() || !state.can_scroll(0.0, y.signum()) {
                y = 0.0;
            }
            across |= x != 0.0;
            down |= y != 0.0;
            if x != 0.0 || y != 0.0 {
                self.autoscroll.push((id.clone(), x, y));
            }
        }
    }

    fn follow(&mut self, p: Point, frame: &FrameOutput, measurer: &dyn TextMeasurer) {
        let Some(area) = &mut self.area else {
            return;
        };
        let Some(map) = area.map(frame, measurer) else {
            return;
        };
        area.remember(&map, frame);
        if let Some(point) = map.hit(p) {
            area.extend(&map, point);
        }
    }

    pub fn select_all(&mut self, frame: &FrameOutput, measurer: &dyn TextMeasurer) -> bool {
        let Some(area) = &mut self.area else {
            return false;
        };
        let Some(all) = area.map(frame, measurer).and_then(|map| {
            area.remember(&map, frame);
            map.all()
        }) else {
            return false;
        };
        area.unit = Unit::Char;
        area.origin = all.clone();
        area.ends = all;
        true
    }

    pub fn refresh(
        &mut self,
        pointer: Option<Point>,
        frame: &FrameOutput,
        measurer: &dyn TextMeasurer,
    ) -> bool {
        if let Some(p) = pointer.filter(|_| self.dragging) {
            self.follow(p, frame, measurer);
        }
        let shown = self.visible(frame, measurer);
        let changed = shown != self.shown;
        self.shown = shown;
        changed
    }

    fn visible(&mut self, frame: &FrameOutput, measurer: &dyn TextMeasurer) -> Option<Selected> {
        // why: a click leaves an empty selection behind, which must not cost anything.
        let area = self.area.as_mut().filter(|a| a.ordered().is_some())?;
        let map = area
            .map(frame, measurer)
            .filter(|map| map.blocks().next().is_some());
        let Some(map) = map else {
            // why: a row of a windowed list comes back when it is scrolled to again.
            let windowed = area
                .scrolls
                .iter()
                .any(|id| frame.interaction.scroll(id).is_some_and(|s| s.rows.is_some()));
            if !windowed {
                self.clear();
            }
            return None;
        };
        if !area.remember(&map, frame) {
            self.clear();
            return None;
        }
        if self.dragging {
            return None;
        }
        let (_, rects) = map.highlight_each(Color::TRANSPARENT, |key| {
            area.index(key).and_then(|i| area.range_in(i))
        });
        let bounds = rects.into_iter().reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            let (right, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
            Rect::new(x, y, right - x, bottom - y)
        })?;
        Some(Selected {
            text: area.text(),
            region: area.region.clone(),
            bounds,
        })
    }

    pub fn strip(&mut self, frame: &mut FrameOutput) {
        let painted = std::mem::take(&mut self.painted);
        if painted.is_empty() {
            return;
        }
        let mut next = painted.iter().peekable();
        let mut at = 0;
        frame.paint_list.commands.retain(|_| {
            let highlight = next.next_if_eq(&&at).is_some();
            at += 1;
            !highlight
        });
        let before = |index: usize| painted.partition_point(|p| *p < index);
        for editor in &mut frame.interaction.editors {
            editor.caret_command = editor.caret_command.map(|i| i - before(i));
        }
        for live in &mut frame.interaction.live {
            live.command -= before(live.command);
        }
        for region in &mut frame.interaction.text_regions {
            let (from, to) = region.commands;
            region.commands = (from - before(from), to - before(to));
        }
    }

    pub fn paint(&mut self, frame: &mut FrameOutput, measurer: &dyn TextMeasurer, color: Color) {
        let Some(area) = &self.area else {
            return;
        };
        let Some(map) = area.map(frame, measurer) else {
            return;
        };
        let (highlight, _) = map.highlight_each(color, |key| {
            area.index(key).and_then(|i| area.range_in(i))
        });
        self.painted = highlight.insert_into(&mut frame.paint_list);
        let inserted: Vec<usize> = self.painted.iter().enumerate().map(|(n, p)| p - n).collect();
        let up_to = |index: usize| inserted.partition_point(|at| *at <= index);
        let below = |index: usize| inserted.partition_point(|at| *at < index);
        for editor in &mut frame.interaction.editors {
            editor.caret_command = editor.caret_command.map(|i| i + up_to(i));
        }
        for live in &mut frame.interaction.live {
            live.command += up_to(live.command);
        }
        for region in &mut frame.interaction.text_regions {
            let (from, to) = region.commands;
            region.commands = (from + below(from), to + below(to));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_area(blocks: Vec<(&str, BlockBreak, &str)>, anchor: (&str, usize), focus: (&str, usize)) -> Area {
        let ends = TextSelection {
            anchor: TextPoint {
                block: anchor.0.to_string(),
                offset: anchor.1,
            },
            focus: TextPoint {
                block: focus.0.to_string(),
                offset: focus.1,
            },
        };
        Area {
            region: "doc".to_string(),
            marked: true,
            scrolls: Vec::new(),
            unit: Unit::Char,
            origin: ends.clone(),
            ends,
            blocks: blocks
                .into_iter()
                .enumerate()
                .map(|(i, (key, brk, text))| Block {
                    key: key.to_string(),
                    brk,
                    text: text.to_string(),
                    y: i as f32 * 20.0,
                })
                .collect(),
        }
    }

    #[test]
    fn selection_context_joins_blocks_and_trims_to_word_boundaries() {
        let area = test_area(
            vec![
                ("b0", BlockBreak::Paragraph, "alpha beta gamma"),
                ("b1", BlockBreak::Paragraph, "delta TARGET epsilon zeta"),
                ("b2", BlockBreak::Line, "eta theta iota"),
            ],
            ("b1", 6),
            ("b1", 12),
        );
        let full = area.context(200, 200).expect("context");
        assert_eq!(full.before, "alpha beta gamma\n\ndelta ");
        assert_eq!(full.after, " epsilon zeta\neta theta iota");

        let trimmed = area.context(12, 12).expect("trimmed");
        assert_eq!(trimmed.before, "delta ");
        assert_eq!(trimmed.after, " epsilon");
    }
}
