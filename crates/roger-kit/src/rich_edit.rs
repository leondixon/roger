use roger_core::{EditorBlock, EditorSpan, FontKind, FontWeight, ResolvedTokens};
use roger_text::slack_mrkdwn::{
    parse_slack_mrkdwn, serialize_slack_mrkdwn, SlackBlock, SlackBlockKind, SlackInline, SlackMark,
    SlackOrigin, SlackPerson,
};
use std::ops::Range;

pub const MARK_BOLD: u8 = 1;
pub const MARK_ITALIC: u8 = 2;
pub const MARK_STRIKE: u8 = 4;
pub const MARK_CODE: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineStyle {
    Bold,
    Italic,
    Strike,
}

impl InlineStyle {
    pub fn bit(self) -> u8 {
        match self {
            Self::Bold => MARK_BOLD,
            Self::Italic => MARK_ITALIC,
            Self::Strike => MARK_STRIKE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichAtomKind {
    Link { href: String },
    Mention,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichAtom {
    pub start: usize,
    pub end: usize,
    pub kind: RichAtomKind,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BlockSnapshot {
    kind: SlackBlockKind,
    text: String,
    marks: Vec<u8>,
    atoms: Vec<RichAtom>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichBlock {
    pub start: usize,
    pub end: usize,
    pub kind: SlackBlockKind,
    pub origin: Option<SlackOrigin>,
    snapshot: Option<BlockSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichDoc {
    pub text: String,
    pub marks: Vec<u8>,
    pub atoms: Vec<RichAtom>,
    pub blocks: Vec<RichBlock>,
    pub pending_marks: Option<u8>,
    pub people: Vec<SlackPerson>,
    pub source_mrkdwn: String,
    pub dirty: bool,
}

fn flatten_inlines(
    inlines: &[SlackInline],
    active: u8,
    text: &mut String,
    marks: &mut Vec<u8>,
    atoms: &mut Vec<RichAtom>,
) {
    for inline in inlines {
        match inline {
            SlackInline::Text(s) => {
                text.push_str(s);
                marks.extend(std::iter::repeat_n(active, s.len()));
            }
            SlackInline::Code(s) => {
                text.push_str(s);
                marks.extend(std::iter::repeat_n(MARK_CODE, s.len()));
            }
            SlackInline::Styled { mark, children } => {
                let bit = match mark {
                    SlackMark::Bold => MARK_BOLD,
                    SlackMark::Italic => MARK_ITALIC,
                    SlackMark::Strike => MARK_STRIKE,
                };
                flatten_inlines(children, active | bit, text, marks, atoms);
            }
            SlackInline::Link {
                href,
                shown,
                source,
            } => {
                let start = text.len();
                text.push_str(shown);
                let end = text.len();
                marks.extend(std::iter::repeat_n(active, shown.len()));
                atoms.push(RichAtom {
                    start,
                    end,
                    kind: RichAtomKind::Link { href: href.clone() },
                    source: source.clone(),
                });
            }
            SlackInline::Mention { shown, source } => {
                let start = text.len();
                text.push_str(shown);
                let end = text.len();
                marks.extend(std::iter::repeat_n(active, shown.len()));
                atoms.push(RichAtom {
                    start,
                    end,
                    kind: RichAtomKind::Mention,
                    source: source.clone(),
                });
            }
        }
    }
}

#[derive(Clone)]
struct Segment {
    marks: u8,
    atom: Option<RichAtom>,
    text: String,
}

fn segments_to_inlines(segs: &[Segment], active: u8) -> Vec<SlackInline> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < segs.len() {
        let seg = &segs[i];
        if (seg.marks & MARK_CODE) != 0 && seg.atom.is_none() {
            let mut code = seg.text.clone();
            while i + 1 < segs.len()
                && (segs[i + 1].marks & MARK_CODE) != 0
                && segs[i + 1].atom.is_none()
            {
                i += 1;
                code.push_str(&segs[i].text);
            }
            out.push(SlackInline::Code(code));
            i += 1;
            continue;
        }
        let avail = (seg.marks & (MARK_BOLD | MARK_ITALIC | MARK_STRIKE)) & !active;
        if avail != 0 {
            let candidates = [
                (MARK_STRIKE, SlackMark::Strike),
                (MARK_ITALIC, SlackMark::Italic),
                (MARK_BOLD, SlackMark::Bold),
            ];
            let (best_bit, best_mark, best_len) = candidates
                .into_iter()
                .filter(|(bit, _)| (avail & bit) != 0)
                .map(|(bit, mark)| {
                    let run_len = segs[i..]
                        .iter()
                        .take_while(|s| (s.marks & bit) != 0 && (s.marks & MARK_CODE) == 0)
                        .count();
                    (bit, mark, run_len)
                })
                .max_by_key(|(_, _, len)| *len)
                .unwrap();
            let children = segments_to_inlines(&segs[i..i + best_len], active | best_bit);
            out.push(SlackInline::Styled {
                mark: best_mark,
                children,
            });
            i += best_len;
            continue;
        }
        match &seg.atom {
            Some(atom) => match &atom.kind {
                RichAtomKind::Link { href } => out.push(SlackInline::Link {
                    href: href.clone(),
                    shown: seg.text.clone(),
                    source: atom.source.clone(),
                }),
                RichAtomKind::Mention => out.push(SlackInline::Mention {
                    shown: seg.text.clone(),
                    source: atom.source.clone(),
                }),
            },
            None => {
                if let Some(SlackInline::Text(prev)) = out.last_mut() {
                    prev.push_str(&seg.text);
                } else {
                    out.push(SlackInline::Text(seg.text.clone()));
                }
            }
        }
        i += 1;
    }
    out
}

impl RichDoc {
    pub fn from_slack(mrkdwn: &str, people: &[SlackPerson]) -> Self {
        let parsed = parse_slack_mrkdwn(mrkdwn, people);
        let mut text = String::new();
        let mut marks = Vec::new();
        let mut atoms = Vec::new();
        let mut blocks = Vec::with_capacity(parsed.len().max(1));

        for (index, block) in parsed.into_iter().enumerate() {
            if index > 0 {
                text.push('\n');
                marks.push(0);
            }
            let start = text.len();
            let atoms_before = atoms.len();
            if block.kind == SlackBlockKind::Code {
                let shown = block.shown_text();
                text.push_str(&shown);
                marks.extend(std::iter::repeat_n(0, shown.len()));
            } else {
                flatten_inlines(&block.inlines, 0, &mut text, &mut marks, &mut atoms);
            }
            let end = text.len();
            let rel_atoms: Vec<RichAtom> = atoms[atoms_before..]
                .iter()
                .map(|a| RichAtom {
                    start: a.start - start,
                    end: a.end - start,
                    kind: a.kind.clone(),
                    source: a.source.clone(),
                })
                .collect();
            let snapshot = block.origin.as_ref().map(|_| BlockSnapshot {
                kind: block.kind,
                text: text[start..end].to_string(),
                marks: marks[start..end].to_vec(),
                atoms: rel_atoms,
            });
            blocks.push(RichBlock {
                start,
                end,
                kind: block.kind,
                origin: block.origin,
                snapshot,
            });
        }

        if blocks.is_empty() {
            blocks.push(RichBlock {
                start: 0,
                end: 0,
                kind: SlackBlockKind::Line,
                origin: None,
                snapshot: None,
            });
        }

        Self {
            text,
            marks,
            atoms,
            blocks,
            pending_marks: None,
            people: people.to_vec(),
            source_mrkdwn: mrkdwn.to_string(),
            dirty: false,
        }
    }

    pub fn matches_source(&self, mrkdwn: &str, people: &[SlackPerson]) -> bool {
        self.source_mrkdwn == mrkdwn && self.people == people
    }

    fn block_index_at(&self, offset: usize) -> usize {
        self.blocks
            .iter()
            .position(|b| offset >= b.start && offset <= b.end)
            .unwrap_or_else(|| self.blocks.len().saturating_sub(1))
    }

    pub fn snap_offset(&self, offset: usize, prefer_left: bool) -> usize {
        let offset = offset.min(self.text.len());
        if let Some(atom) = self
            .atoms
            .iter()
            .find(|a| offset > a.start && offset < a.end)
        {
            if prefer_left || offset - atom.start <= atom.end - offset {
                atom.start
            } else {
                atom.end
            }
        } else {
            offset
        }
    }

    pub fn step_left(&self, at: usize, prev_grapheme: usize) -> usize {
        if let Some(atom) = self.atoms.iter().find(|a| at > a.start && at <= a.end) {
            return atom.start;
        }
        self.snap_offset(prev_grapheme, true)
    }

    pub fn step_right(&self, at: usize, next_grapheme: usize) -> usize {
        if let Some(atom) = self.atoms.iter().find(|a| at >= a.start && at < a.end) {
            return atom.end;
        }
        self.snap_offset(next_grapheme, false)
    }

    pub fn expand_range_for_atoms(&self, range: Range<usize>) -> Range<usize> {
        let mut start = range.start;
        let mut end = range.end;
        if start == end {
            return start..end;
        }
        for atom in &self.atoms {
            if atom.start < end && atom.end > start {
                start = start.min(atom.start);
                end = end.max(atom.end);
            }
        }
        start..end
    }

    pub fn atom_ending_at(&self, at: usize) -> Option<Range<usize>> {
        self.atoms
            .iter()
            .find(|a| a.end == at)
            .map(|a| a.start..a.end)
    }

    pub fn atom_starting_at(&self, at: usize) -> Option<Range<usize>> {
        self.atoms
            .iter()
            .find(|a| a.start == at)
            .map(|a| a.start..a.end)
    }

    pub fn backspace_quote_start(&mut self, range: Range<usize>) -> Option<usize> {
        if !range.is_empty() {
            return None;
        }
        let idx = self.block_index_at(range.start);
        let block = &mut self.blocks[idx];
        if block.start == range.start && block.kind == SlackBlockKind::Quote {
            block.kind = SlackBlockKind::Line;
            block.origin = None;
            block.snapshot = None;
            self.pending_marks = None;
            self.dirty = true;
            self.source_mrkdwn = self.to_mrkdwn();
            return Some(range.start);
        }
        None
    }

    pub fn insert_newline(&mut self, range: Range<usize>) -> usize {
        let idx = self.block_index_at(range.start);
        if range.is_empty()
            && self.blocks[idx].kind == SlackBlockKind::Quote
            && self.blocks[idx].start == self.blocks[idx].end
        {
            self.blocks[idx].kind = SlackBlockKind::Line;
            self.blocks[idx].origin = None;
            self.blocks[idx].snapshot = None;
            self.pending_marks = None;
            self.dirty = true;
            self.source_mrkdwn = self.to_mrkdwn();
            return range.start;
        }
        self.replace(range, "\n")
    }

    pub fn toggle_style(&mut self, range: Range<usize>, style: InlineStyle) -> bool {
        let bit = style.bit();
        if range.is_empty() {
            let idx = self.block_index_at(range.start);
            if self.blocks[idx].kind == SlackBlockKind::Code {
                return false;
            }
            let cur = self
                .pending_marks
                .unwrap_or_else(|| self.insert_mark_at(range.start..range.start));
            self.pending_marks = Some((cur & !MARK_CODE) ^ bit);
            return false;
        }

        let range = self.expand_range_for_atoms(range);
        let mut eligible = Vec::new();
        let mut non_ws_eligible = Vec::new();
        for b in &self.blocks {
            if b.kind == SlackBlockKind::Code || b.end <= range.start || b.start >= range.end {
                continue;
            }
            let s = b.start.max(range.start);
            let e = b.end.min(range.end);
            for (rel, ch) in self.text[s..e].char_indices() {
                let at = s + rel;
                if (self.marks[at] & MARK_CODE) != 0 {
                    continue;
                }
                let ch_range = at..at + ch.len_utf8();
                eligible.push(ch_range.clone());
                if !ch.is_whitespace() {
                    non_ws_eligible.push(ch_range);
                }
            }
        }
        let target = if non_ws_eligible.is_empty() {
            &eligible
        } else {
            &non_ws_eligible
        };
        if target.is_empty() {
            return false;
        }
        let all_on = target
            .iter()
            .all(|r| self.marks[r.clone()].iter().all(|m| (*m & bit) != 0));
        for r in &eligible {
            for m in &mut self.marks[r.clone()] {
                if all_on {
                    *m &= !bit;
                } else {
                    *m |= bit;
                }
            }
        }
        self.pending_marks = None;
        self.dirty = true;
        self.source_mrkdwn = self.to_mrkdwn();
        true
    }

    fn insert_mark_at(&self, range: Range<usize>) -> u8 {
        let idx = self.block_index_at(range.start);
        let block = &self.blocks[idx];
        if block.kind == SlackBlockKind::Code {
            return 0;
        }
        if let Some(pending) = self.pending_marks {
            return pending;
        }
        if !range.is_empty() && range.start < self.marks.len() {
            let m = self.marks[range.start];
            return if (m & MARK_CODE) != 0 && range.end < block.end && (self.marks[range.end] & MARK_CODE) != 0 {
                MARK_CODE
            } else {
                m & !MARK_CODE
            };
        }
        let at = range.start;
        if at <= block.start {
            return 0;
        }
        if let Some(atom) = self.atoms.iter().find(|a| a.end == at) {
            let prev = self.marks[atom.start] & !MARK_CODE;
            let next = if at < block.end {
                self.marks[at] & !MARK_CODE
            } else {
                0
            };
            return prev & next;
        }
        let prev = self.marks[at - 1];
        if (prev & MARK_CODE) != 0 {
            if at < block.end && (self.marks[at] & MARK_CODE) != 0 {
                MARK_CODE
            } else {
                0
            }
        } else {
            prev
        }
    }

    pub fn replace(&mut self, range: Range<usize>, inserted: &str) -> usize {
        let range = self.expand_range_for_atoms(range);
        let insert_mark = self.insert_mark_at(range.clone());
        self.pending_marks = None;

        let start_block = self.block_index_at(range.start);
        let end_block = self.block_index_at(range.end);
        let in_single_code =
            start_block == end_block && self.blocks[start_block].kind == SlackBlockKind::Code;

        self.text.replace_range(range.clone(), inserted);
        self.marks.splice(
            range.clone(),
            std::iter::repeat_n(insert_mark, inserted.len()),
        );

        let delta = inserted.len() as isize - range.len() as isize;
        let shift = |v: usize| (v as isize + delta) as usize;

        let mut next_atoms = Vec::with_capacity(self.atoms.len());
        for mut atom in self.atoms.drain(..) {
            if atom.end <= range.start {
                next_atoms.push(atom);
            } else if atom.start >= range.end {
                atom.start = shift(atom.start);
                atom.end = shift(atom.end);
                next_atoms.push(atom);
            }
        }
        self.atoms = next_atoms;

        let first_block = self.blocks[start_block].clone();
        let last_block = self.blocks[end_block].clone();
        let merged_start = first_block.start;
        let merged_end = shift(last_block.end);
        let keep_kind = first_block.kind;

        if in_single_code {
            let mut updated = first_block;
            updated.end = merged_end;
            self.blocks[start_block] = updated;
            for b in &mut self.blocks[start_block + 1..] {
                b.start = shift(b.start);
                b.end = shift(b.end);
            }
        } else {
            let mut replacement_blocks = Vec::new();
            let inserted_parts: Vec<&str> = inserted.split('\n').collect();
            if inserted_parts.len() == 1 {
                let mut merged = RichBlock {
                    start: merged_start,
                    end: merged_end,
                    kind: keep_kind,
                    origin: if start_block == end_block {
                        first_block.origin
                    } else {
                        None
                    },
                    snapshot: if start_block == end_block {
                        first_block.snapshot
                    } else {
                        None
                    },
                };
                if keep_kind == SlackBlockKind::Code {
                    for m in &mut self.marks[merged.start..merged.end] {
                        *m = 0;
                    }
                    self.atoms
                        .retain(|a| a.end <= merged.start || a.start >= merged.end);
                    merged.origin = None;
                    merged.snapshot = None;
                }
                replacement_blocks.push(merged);
            } else {
                let mut cur = merged_start;
                let prefix_len = range.start - first_block.start;
                let suffix_len = last_block.end - range.end;
                for (i, part) in inserted_parts.iter().enumerate() {
                    let is_first = i == 0;
                    let is_last = i + 1 == inserted_parts.len();
                    let seg_len =
                        part.len() + if is_first { prefix_len } else { 0 } + if is_last { suffix_len } else { 0 };
                    let seg_end = cur + seg_len;
                    let kind = if is_first {
                        keep_kind
                    } else if keep_kind == SlackBlockKind::Quote {
                        SlackBlockKind::Quote
                    } else {
                        SlackBlockKind::Line
                    };
                    let keep_first_origin = is_first && range.start == first_block.end && part.is_empty();
                    let keep_last_origin = is_last && range.end == last_block.start && part.is_empty();
                    let (origin, snapshot) = if keep_first_origin {
                        (first_block.origin.clone(), first_block.snapshot.clone())
                    } else if keep_last_origin {
                        (last_block.origin.clone(), last_block.snapshot.clone())
                    } else {
                        (None, None)
                    };
                    replacement_blocks.push(RichBlock {
                        start: cur,
                        end: seg_end,
                        kind,
                        origin,
                        snapshot,
                    });
                    if !is_last {
                        self.marks[seg_end] = 0;
                    }
                    cur = seg_end + 1;
                }
            }
            for b in &mut self.blocks[end_block + 1..] {
                b.start = shift(b.start);
                b.end = shift(b.end);
            }
            self.blocks
                .splice(start_block..=end_block, replacement_blocks);
        }

        self.dirty = true;
        self.source_mrkdwn = self.to_mrkdwn();
        range.start + inserted.len()
    }

    pub fn refresh_if_dirty(&mut self) -> bool {
        if !self.dirty {
            return false;
        }
        *self = Self::from_slack(&self.source_mrkdwn, &self.people);
        true
    }

    fn block_is_unedited(&self, block: &RichBlock) -> bool {
        let Some(snap) = &block.snapshot else {
            return false;
        };
        if block.kind != snap.kind
            || self.text[block.start..block.end] != snap.text
            || self.marks[block.start..block.end] != snap.marks
        {
            return false;
        }
        let mut rel_count = 0usize;
        for atom in &self.atoms {
            if atom.start >= block.start && atom.end <= block.end {
                let Some(expected) = snap.atoms.get(rel_count) else {
                    return false;
                };
                if atom.start - block.start != expected.start
                    || atom.end - block.start != expected.end
                    || atom.kind != expected.kind
                    || atom.source != expected.source
                {
                    return false;
                }
                rel_count += 1;
            }
        }
        rel_count == snap.atoms.len()
    }

    fn build_block_inlines(&self, block: &RichBlock) -> Vec<SlackInline> {
        if block.kind == SlackBlockKind::Code {
            return vec![SlackInline::Text(self.text[block.start..block.end].to_string())];
        }
        let mut segs: Vec<Segment> = Vec::new();
        let mut at = block.start;
        while at < block.end {
            if let Some(atom) = self.atoms.iter().find(|a| a.start == at && a.end <= block.end) {
                let m = self.marks[atom.start] & (MARK_BOLD | MARK_ITALIC | MARK_STRIKE);
                segs.push(Segment {
                    marks: m,
                    atom: Some(atom.clone()),
                    text: self.text[atom.start..atom.end].to_string(),
                });
                at = atom.end;
                continue;
            }
            let next_atom = self
                .atoms
                .iter()
                .filter(|a| a.start > at && a.start < block.end)
                .map(|a| a.start)
                .min()
                .unwrap_or(block.end);
            let m = self.marks[at];
            let mut end = at;
            while end < next_atom && self.marks[end] == m {
                let ch_len = self.text[end..].chars().next().map_or(1, char::len_utf8);
                end = (end + ch_len).min(next_atom);
            }
            segs.push(Segment {
                marks: m,
                atom: None,
                text: self.text[at..end].to_string(),
            });
            at = end;
        }
        segments_to_inlines(&segs, 0)
    }

    pub fn to_mrkdwn(&self) -> String {
        let slack_blocks: Vec<SlackBlock> = self
            .blocks
            .iter()
            .map(|b| {
                if self.block_is_unedited(b) {
                    let origin = b.origin.clone().unwrap();
                    SlackBlock {
                        kind: b.kind,
                        inlines: origin.inlines.clone(),
                        origin: Some(origin),
                    }
                } else {
                    SlackBlock {
                        kind: b.kind,
                        inlines: self.build_block_inlines(b),
                        origin: b.origin.clone(),
                    }
                }
            })
            .collect();
        serialize_slack_mrkdwn(&slack_blocks)
    }

    pub fn editor_blocks(&self, tokens: &ResolvedTokens, preedit: Option<(usize, usize)>) -> Vec<EditorBlock> {
        let shift = |offset: usize, end: bool| match preedit {
            Some((at, len)) if offset > at || (end && offset == at) => offset + len,
            _ => offset,
        };
        self.blocks
            .iter()
            .map(|b| {
                let start = shift(b.start, false);
                let end = shift(b.end, true);
                match b.kind {
                    SlackBlockKind::Line => EditorBlock {
                        start,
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
                    },
                    SlackBlockKind::Quote => EditorBlock {
                        start,
                        end,
                        indent_x: 12.0,
                        hanging_indent_x: 0.0,
                        pad_x: 0.0,
                        pad_y: 0.0,
                        margin_y: 0.0,
                        background: None,
                        bar_color: Some(tokens.border_medium),
                        radius: 0.0,
                        font: None,
                        size: None,
                        line_height: None,
                    },
                    SlackBlockKind::List => EditorBlock {
                        start,
                        end,
                        indent_x: 0.0,
                        hanging_indent_x: 15.4,
                        pad_x: 0.0,
                        pad_y: 0.0,
                        margin_y: 0.0,
                        background: None,
                        bar_color: None,
                        radius: 0.0,
                        font: None,
                        size: None,
                        line_height: None,
                    },
                    SlackBlockKind::Code => EditorBlock {
                        start,
                        end,
                        indent_x: 0.0,
                        hanging_indent_x: 0.0,
                        pad_x: 10.0,
                        pad_y: 8.0,
                        margin_y: 4.0,
                        background: Some(tokens.bg_surface_hover),
                        bar_color: None,
                        radius: 8.0,
                        font: Some(FontKind::Mono),
                        size: Some(12.0),
                        line_height: Some(1.5),
                    },
                }
            })
            .collect()
    }

    pub fn editor_spans(&self, tokens: &ResolvedTokens, preedit: Option<(usize, usize)>) -> Vec<EditorSpan> {
        let mut out = Vec::new();
        let shift_start = |offset: usize| match preedit {
            Some((at, len)) if offset >= at => offset + len,
            _ => offset,
        };
        let shift_end = |offset: usize| match preedit {
            Some((at, len)) if offset > at => offset + len,
            _ => offset,
        };
        for b in &self.blocks {
            if b.kind == SlackBlockKind::Code {
                continue;
            }
            let mut at = b.start;
            while at < b.end {
                if let Some(atom) = self.atoms.iter().find(|a| a.start == at && a.end <= b.end) {
                    let m = self.marks[atom.start];
                    let is_mention = matches!(atom.kind, RichAtomKind::Mention);
                    out.push(EditorSpan {
                        start: shift_start(atom.start),
                        end: shift_end(atom.end),
                        color: tokens.accent_text,
                        background: is_mention.then_some(tokens.accent_soft),
                        font: None,
                        size: None,
                        weight: ((m & MARK_BOLD) != 0).then_some(FontWeight::SemiBold),
                        italic: (m & MARK_ITALIC) != 0,
                        strike: (m & MARK_STRIKE) != 0,
                        pad_x: if is_mention { 3.0 } else { 0.0 },
                        radius: 4.0,
                    });
                    at = atom.end;
                    continue;
                }
                let next_atom = self
                    .atoms
                    .iter()
                    .filter(|a| a.start > at && a.start < b.end)
                    .map(|a| a.start)
                    .min()
                    .unwrap_or(b.end);
                let m = self.marks[at];
                let mut end = at;
                while end < next_atom && self.marks[end] == m {
                    let ch_len = self.text[end..].chars().next().map_or(1, char::len_utf8);
                    end = (end + ch_len).min(next_atom);
                }
                if m != 0 {
                    let span = if (m & MARK_CODE) != 0 {
                        EditorSpan {
                            start: shift_start(at),
                            end: shift_end(end),
                            color: tokens.text_primary,
                            background: Some(tokens.bg_surface_hover),
                            font: Some(FontKind::Mono),
                            size: Some(12.0),
                            weight: None,
                            italic: false,
                            strike: false,
                            pad_x: 3.0,
                            radius: 4.0,
                        }
                    } else {
                        EditorSpan {
                            start: shift_start(at),
                            end: shift_end(end),
                            color: tokens.text_primary,
                            background: None,
                            font: None,
                            size: None,
                            weight: ((m & MARK_BOLD) != 0).then_some(FontWeight::SemiBold),
                            italic: (m & MARK_ITALIC) != 0,
                            strike: (m & MARK_STRIKE) != 0,
                            pad_x: 0.0,
                            radius: 4.0,
                        }
                    };
                    out.push(span);
                }
                at = end;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditCommand, EditorState, Motion};
    use crate::interaction::{Host, Interaction, MemoryClipboard};
    use roger_core::{ApproxTextMeasurer, InputEvent, KeyCode, Modifiers, Role, Size, ThemeMode};
    use roger_layout::{compute_frame, Element, LayoutStyle};

    fn people() -> Vec<SlackPerson> {
        vec![
            SlackPerson {
                id: "U1".into(),
                name: "Sam".into(),
            },
            SlackPerson {
                id: "U2".into(),
                name: "Sam Smith".into(),
            },
            SlackPerson {
                id: "U3".into(),
                name: "Zoë (ops)".into(),
            },
        ]
    }

    const ROUND_TRIP_MESSAGES: [&str; 26] = [
        "",
        "plain text",
        "*bold* _italic_ ~strike~ `code`",
        "*_bold italic_* _*italic bold*_ *_~all three~_* *outer _inner_ outer*",
        "~strike *bold* and _italic_ strike~",
        "<https://x.io|label> <https://x.io> <https://x.io/?a=1&amp;b=2|A &amp; B> <mailto:a@b.co|email>",
        "bare https://x.io/a_b?c=1&amp;d=2 and (https://y.io/(z)).",
        "<!here> <!channel|channel> <!everyone> <@U1> <@U9|Bo> <#C1|general> <#C2> <!subteam^S1|@ops>",
        "Hey @Sam Smith and @Sam, @Samuel, a@Sam, @Zoë (ops)!",
        ":rocket: :white_check_mark: :+1: Hey :wave: *team* :tada:",
        "```\ncode line 1\ncode line 2\n```",
        "```inline code```",
        "before\n```\nlet x = a < b && c > d;\n```\nafter",
        "a```x```b",
        "```a```\n\n```b```\n",
        "``` unclosed fence\n*bold*",
        "> quoted\n>tight\n&gt; entity quote\n>\n> ",
        "- one\n* two\n• three\n1. first\n12. twelfth\n  - nested",
        "&amp; &lt;b&gt; &amp;lt; & < > \"quotes\" 'single'",
        "<javascript:alert(1)> <script>alert(1)</script> <<https://x.io>> <@U_ALEX>",
        "[markdown link](https://x.io) **double** snake_case_name 2 * 3 * 4",
        "`<https://x.io>` *<https://x.io|y>* *<@U1>* `@Sam`",
        "Heads up <@U1> — *Highlights*\n• 42/42 tests :white_check_mark:\n• Ready `v2.4.1`",
        "\n\nleading and trailing\n\n",
        "```é```日本 ```語``` 😀 *é*",
        "mix > not quote\n> real quote *bold* <https://x.io|link> `code` :sparkles:",
    ];

    #[test]
    fn opening_and_leaving_without_change_preserves_every_message_byte_for_byte() {
        let p = people();
        for msg in ROUND_TRIP_MESSAGES {
            let doc = RichDoc::from_slack(msg, &p);
            assert_eq!(doc.to_mrkdwn(), msg, "round-trip failed for: {msg:?}");
            let state = EditorState::new_slack(msg, &p);
            assert_eq!(state.output_text(), msg, "state output failed for: {msg:?}");
        }
    }

    #[test]
    fn editing_one_line_keeps_untouched_blocks_byte_for_byte() {
        let p = people();
        let original = "first line\n>tight\n&gt; keep &amp; entity\n_*italic bold*_\n```\ncode\n```\n<https://x.io|label>";
        let mut doc = RichDoc::from_slack(original, &p);
        doc.replace(10..10, " edited");
        assert_eq!(
            doc.to_mrkdwn(),
            "first line edited\n>tight\n&gt; keep &amp; entity\n_*italic bold*_\n```\ncode\n```\n<https://x.io|label>"
        );
    }

    #[test]
    fn typing_inside_styles_and_after_code_or_mentions_behaves_like_slack() {
        let p = people();
        let mut doc = RichDoc::from_slack("hi *bold* `code` <@U1> end", &p);
        assert_eq!(doc.text, "hi bold code @Sam end");

        doc.replace(5..5, "X");
        assert_eq!(doc.text, "hi boXld code @Sam end");
        assert_eq!(doc.to_mrkdwn(), "hi *boXld* `code` <@U1> end");

        let after_code = doc.text.find(" @Sam").unwrap();
        doc.replace(after_code..after_code, "!");
        assert_eq!(doc.to_mrkdwn(), "hi *boXld* `code`! <@U1> end");

        let after_mention = doc.text.find(" end").unwrap();
        doc.replace(after_mention..after_mention, ",");
        assert_eq!(doc.to_mrkdwn(), "hi *boXld* `code`! <@U1>, end");
    }

    #[test]
    fn toggling_bold_italic_strike_and_undo_redo_round_trip() {
        let p = people();
        let original = "hello world <https://x.io|docs>";
        let mut state = EditorState::new_slack(original, &p);
        assert_eq!(state.text(), "hello world docs");

        state.select(6, 11);
        assert!(state.toggle_style(InlineStyle::Bold));
        assert_eq!(state.output_text(), "hello *world* <https://x.io|docs>");

        assert!(state.toggle_style(InlineStyle::Italic));
        assert_eq!(state.output_text(), "hello *_world_* <https://x.io|docs>");

        assert!(state.toggle_style(InlineStyle::Strike));
        assert_eq!(state.output_text(), "hello *_~world~_* <https://x.io|docs>");

        assert!(state.toggle_style(InlineStyle::Bold));
        assert_eq!(state.output_text(), "hello _~world~_ <https://x.io|docs>");

        state.select(12, 16);
        assert!(state.toggle_style(InlineStyle::Bold));
        assert_eq!(state.output_text(), "hello _~world~_ *<https://x.io|docs>*");

        for _ in 0..5 {
            assert!(state.undo());
        }
        assert_eq!(state.output_text(), original);
        assert!(!state.undo());

        assert!(state.redo());
        assert_eq!(state.output_text(), "hello *world* <https://x.io|docs>");
    }

    #[test]
    fn collapsed_style_toggle_applies_to_next_typed_text() {
        let mut state = EditorState::new_slack("hi ", &[]);
        state.select(3, 3);
        state.toggle_style(InlineStyle::Bold);
        state.type_text("there");
        assert_eq!(state.output_text(), "hi *there*");
    }

    #[test]
    fn enter_and_backspace_handle_quotes_lists_and_code_blocks() {
        let mut doc = RichDoc::from_slack("> quote\n```\nline1\n```", &[]);
        assert_eq!(doc.text, "quote\nline1");

        let caret = doc.insert_newline(5..5);
        assert_eq!(caret, 6);
        assert_eq!(doc.to_mrkdwn(), "> quote\n> \n```\nline1\n```");

        let caret = doc.insert_newline(6..6);
        assert_eq!(caret, 6);
        assert_eq!(doc.to_mrkdwn(), "> quote\n\n```\nline1\n```");

        let code_end = doc.text.len();
        doc.insert_newline(code_end..code_end);
        doc.replace(doc.text.len()..doc.text.len(), "line2");
        assert_eq!(doc.to_mrkdwn(), "> quote\n\n```\nline1\nline2\n```");

        assert_eq!(doc.backspace_quote_start(0..0), Some(0));
        assert_eq!(doc.to_mrkdwn(), "quote\n\n```\nline1\nline2\n```");
    }

    #[test]
    fn mentions_and_links_delete_atomically_and_escape_typed_entities() {
        let p = people();
        let mut state = EditorState::new_slack("hi <@U1> &lt;x&gt;", &p);
        assert_eq!(state.text(), "hi @Sam <x>");

        let tokens = crate::tests::sample_tokens(ThemeMode::Dark);
        let ui = Interaction::default();
        let el = Element::column(Role::Window)
            .with_style(LayoutStyle::column().w(400.0).h(200.0))
            .child(crate::slack_text_field(
                &ui,
                "m",
                "hi <@U1> &lt;x&gt;",
                &p,
                "",
                3..=10,
                false,
                &tokens,
            ));
        let frame = compute_frame(&el, Size::new(400.0, 200.0), &ApproxTextMeasurer);
        let region = frame.interaction.editor("m").unwrap();
        let geo = crate::editor::Geometry::new(state.text(), region, &ApproxTextMeasurer);

        state.select(7, 7);
        state.delete(Motion::Left, &geo);
        assert_eq!(state.text(), "hi  <x>");
        assert_eq!(state.output_text(), "hi  &lt;x>");

        state.undo();
        assert_eq!(state.output_text(), "hi <@U1> &lt;x&gt;");
    }

    #[test]
    fn interaction_handles_cmd_b_i_shift_x_copy_paste_enter_and_undo() {
        let tokens = crate::tests::sample_tokens(ThemeMode::Dark);
        let mut ui = Interaction::default();
        let mut clip = MemoryClipboard::default();
        let mut value = "Hello *world* :rocket:".to_string();
        let p = people();

        let render = |ui: &mut Interaction, value: &str| {
            ui.settle(&tokens, |ui| {
                let root = Element::column(Role::Window)
                    .with_style(LayoutStyle::column().w(400.0).h(240.0))
                    .child(crate::slack_text_field(
                        ui,
                        "slack",
                        value,
                        &p,
                        "Message text",
                        4..=12,
                        false,
                        &tokens,
                    ));
                Ok::<_, ()>(compute_frame(
                    &root,
                    Size::new(400.0, 240.0),
                    &ApproxTextMeasurer,
                ))
            })
            .unwrap()
        };

        let mut frame = render(&mut ui, &value);
        let center = frame.interaction.stop("slack").unwrap().bounds.center();
        let send = |ui: &mut Interaction,
                    frame: &mut roger_core::FrameOutput,
                    value: &mut String,
                    clip: &mut MemoryClipboard,
                    ev: InputEvent| {
            let r = ui.handle(
                &ev,
                &mut Host {
                    frame,
                    measurer: &ApproxTextMeasurer,
                    clipboard: clip,
                    now: 0.0,
                },
            );
            for a in r.actions {
                if let roger_core::UiAction::InputChanged { text, .. } = a {
                    *value = text;
                }
            }
            *frame = render(ui, value);
        };

        send(
            &mut ui,
            &mut frame,
            &mut value,
            &mut clip,
            InputEvent::PointerDown {
                point: center,
                button: roger_core::PointerButton::Primary,
                modifiers: Modifiers::default(),
            },
        );
        send(
            &mut ui,
            &mut frame,
            &mut value,
            &mut clip,
            InputEvent::PointerUp {
                point: center,
                button: roger_core::PointerButton::Primary,
            },
        );
        assert_eq!(value, "Hello *world* :rocket:");

        ui.editors.entry("slack").select(0, 5);
        frame = render(&mut ui, &value);
        send(
            &mut ui,
            &mut frame,
            &mut value,
            &mut clip,
            InputEvent::KeyDown {
                key: KeyCode::Char('b'),
                modifiers: Modifiers {
                    cmd: true,
                    ..Modifiers::default()
                },
            },
        );
        assert_eq!(value, "*Hello* *world* :rocket:");

        send(
            &mut ui,
            &mut frame,
            &mut value,
            &mut clip,
            InputEvent::KeyDown {
                key: KeyCode::Char('c'),
                modifiers: Modifiers {
                    cmd: true,
                    ..Modifiers::default()
                },
            },
        );
        assert_eq!(clip.text.as_deref(), Some("Hello"));

        ui.editors.entry("slack").select(20, 20);
        frame = render(&mut ui, &value);
        send(
            &mut ui,
            &mut frame,
            &mut value,
            &mut clip,
            InputEvent::KeyDown {
                key: KeyCode::Enter,
                modifiers: Modifiers::default(),
            },
        );
        send(
            &mut ui,
            &mut frame,
            &mut value,
            &mut clip,
            InputEvent::KeyDown {
                key: KeyCode::Char('v'),
                modifiers: Modifiers {
                    cmd: true,
                    ..Modifiers::default()
                },
            },
        );
        assert_eq!(value, "*Hello* *world* :rocket:\nHello");

        let r = ui.edit(
            EditCommand::Undo,
            &mut Host {
                frame: &frame,
                measurer: &ApproxTextMeasurer,
                clipboard: &mut clip,
                now: 0.0,
            },
        );
        for a in r.actions {
            if let roger_core::UiAction::InputChanged { text, .. } = a {
                value = text;
            }
        }
        assert_eq!(value, "*Hello* *world* :rocket:\n");
    }
}
