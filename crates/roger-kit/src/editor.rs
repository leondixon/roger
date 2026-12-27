use crate::rich_edit::{InlineStyle, RichDoc};
use crate::Interaction;
use roger_core::{
    EditorLine, EditorRegion, EditorSpan, FontKind, KeyCode, Modifiers, Point, ResolvedTokens,
    Secrecy, SubmitKey, TextAlign, TextMeasurer, TextStyle, UiAction,
};
use roger_layout::editor::{drawn_offsets, line_align_offset, line_of, wrap_lines, x_in_line};
use roger_layout::{EditorSpec, Element, LayoutStyle};
use roger_text::select::{offset_at_clusters, x_at_clusters};
use roger_text::slack_mrkdwn::SlackPerson;
use roger_text::{scan_composer_tokens, ComposerTokenKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use unicode_segmentation::UnicodeSegmentation;

const MAX_UNDO: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    ParagraphStart,
    ParagraphEnd,
    Up,
    Down,
    PageUp,
    PageDown,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    Move {
        motion: Motion,
        extend: bool,
    },
    Delete(Motion),
    Newline,
    Submit,
    DeleteSelection,
    SelectAll,
    Copy,
    Cut,
    Paste,
    PasteText,
    Undo,
    Redo,
    ToggleStyle(InlineStyle),
    /// why: as on macOS, Ctrl+K and Ctrl+Y use their own buffer and not the clipboard.
    Kill,
    Yank,
    Transpose,
}

pub fn command_for_key(key: KeyCode, m: Modifiers, region: &EditorRegion) -> Option<EditCommand> {
    use EditCommand as C;
    use Motion as M;
    let go = |motion| {
        Some(C::Move {
            motion,
            extend: m.shift,
        })
    };
    if m.ctrl && !m.cmd && !m.alt {
        return match key {
            KeyCode::Char(c) => match c.to_ascii_lowercase() {
                'a' => go(M::ParagraphStart),
                'e' => go(M::ParagraphEnd),
                'b' => go(M::Left),
                'f' => go(M::Right),
                'p' => go(M::Up),
                'n' => go(M::Down),
                'h' => Some(C::Delete(M::Left)),
                'd' => Some(C::Delete(M::Right)),
                'k' => Some(C::Kill),
                'y' => Some(C::Yank),
                't' => Some(C::Transpose),
                _ => None,
            },
            _ => None,
        };
    }
    match key {
        KeyCode::Left if m.cmd => go(M::LineStart),
        KeyCode::Left if m.alt => go(M::WordLeft),
        KeyCode::Left => go(M::Left),
        KeyCode::Right if m.cmd => go(M::LineEnd),
        KeyCode::Right if m.alt => go(M::WordRight),
        KeyCode::Right => go(M::Right),
        KeyCode::Up if m.cmd => go(M::Start),
        KeyCode::Up if m.alt => go(M::ParagraphStart),
        KeyCode::Up => go(M::Up),
        KeyCode::Down if m.cmd => go(M::End),
        KeyCode::Down if m.alt => go(M::ParagraphEnd),
        KeyCode::Down => go(M::Down),
        KeyCode::Home => go(M::LineStart),
        KeyCode::End => go(M::LineEnd),
        KeyCode::PageUp => go(M::PageUp),
        KeyCode::PageDown => go(M::PageDown),
        KeyCode::Backspace if m.cmd => Some(C::Delete(M::LineStart)),
        KeyCode::Backspace if m.alt => Some(C::Delete(M::WordLeft)),
        KeyCode::Backspace => Some(C::Delete(M::Left)),
        KeyCode::Delete if m.alt => Some(C::Delete(M::WordRight)),
        KeyCode::Delete => Some(C::Delete(M::Right)),
        KeyCode::Enter => {
            let submits = match region.submit_key {
                _ if !region.multiline => true,
                SubmitKey::Enter => !m.shift && !m.alt,
                SubmitKey::CmdEnter => m.cmd,
            };
            if submits && region.on_submit.is_some() {
                Some(C::Submit)
            } else if region.multiline {
                Some(C::Newline)
            } else {
                None
            }
        }
        KeyCode::Char(c) if m.cmd && !m.alt => match (c.to_ascii_lowercase(), m.shift) {
            ('a', false) => Some(C::SelectAll),
            ('c', false) => Some(C::Copy),
            ('x', false) => Some(C::Cut),
            ('v', _) => Some(C::Paste),
            ('z', false) => Some(C::Undo),
            ('z', true) => Some(C::Redo),
            ('b', false) if region.supports_formatting => Some(C::ToggleStyle(InlineStyle::Bold)),
            ('i', false) if region.supports_formatting => Some(C::ToggleStyle(InlineStyle::Italic)),
            ('x', true) if region.supports_formatting => Some(C::ToggleStyle(InlineStyle::Strike)),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Type,
    Backspace,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
    before: (usize, usize),
    kind: EditKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Preedit {
    text: String,
    cursor: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RichEdit {
    doc: RichDoc,
    before: (usize, usize),
    kind: EditKind,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditorState {
    text: String,
    anchor: usize,
    head: usize,
    upstream: bool,
    goal_x: Option<f32>,
    pub(crate) scroll: Point,
    pub(crate) reveal: bool,
    preedit: Option<Preedit>,
    pub(crate) dismissed_trigger: Option<usize>,
    pub(crate) active_at: f64,
    #[serde(skip)]
    undo: Vec<Edit>,
    #[serde(skip)]
    redo: Vec<Edit>,
    #[serde(skip)]
    sealed: bool,
    #[serde(skip)]
    killed: String,
    #[serde(skip)]
    rich: Option<RichDoc>,
    #[serde(skip)]
    rich_undo: Vec<RichEdit>,
    #[serde(skip)]
    rich_redo: Vec<RichEdit>,
}

impl EditorState {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            anchor: text.len(),
            head: text.len(),
            text,
            reveal: true,
            ..Self::default()
        }
    }

    pub fn new_slack(mrkdwn: &str, people: &[SlackPerson]) -> Self {
        let doc = RichDoc::from_slack(mrkdwn, people);
        let len = doc.text.len();
        Self {
            anchor: len,
            head: len,
            text: doc.text.clone(),
            reveal: true,
            rich: Some(doc),
            ..Self::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn output_text(&self) -> &str {
        self.rich
            .as_ref()
            .map_or(self.text.as_str(), |doc| doc.source_mrkdwn.as_str())
    }

    pub fn is_rich(&self) -> bool {
        self.rich.is_some()
    }

    pub fn caret(&self) -> usize {
        self.head
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn is_composing(&self) -> bool {
        self.preedit.is_some()
    }

    pub fn can_undo(&self) -> bool {
        if self.rich.is_some() {
            !self.rich_undo.is_empty()
        } else {
            !self.undo.is_empty()
        }
    }

    pub fn can_redo(&self) -> bool {
        if self.rich.is_some() {
            !self.rich_redo.is_empty()
        } else {
            !self.redo.is_empty()
        }
    }

    fn floor_grapheme(&self, offset: usize) -> usize {
        let offset = offset.min(self.text.len());
        self.text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .take_while(|&i| i <= offset)
            .last()
            .filter(|_| offset < self.text.len())
            .unwrap_or(offset)
    }

    pub fn select(&mut self, anchor: usize, head: usize) {
        let mut a = self.floor_grapheme(anchor);
        let mut h = self.floor_grapheme(head);
        if let Some(doc) = &mut self.rich {
            doc.pending_marks = None;
            if a == h {
                a = doc.snap_offset(a, false);
                h = a;
            } else {
                let lo = a.min(h);
                let hi = a.max(h);
                let expanded = doc.expand_range_for_atoms(lo..hi);
                if a <= h {
                    a = expanded.start;
                    h = expanded.end;
                } else {
                    a = expanded.end;
                    h = expanded.start;
                }
            }
        }
        self.anchor = a;
        self.head = h;
        self.upstream = false;
        self.goal_x = None;
        self.sealed = true;
        self.reveal = true;
    }

    pub fn select_all(&mut self) {
        self.select(0, self.text.len());
    }

    fn push_rich_undo(&mut self, before_doc: RichDoc, before: (usize, usize), kind: EditKind) {
        let sealed = std::mem::take(&mut self.sealed);
        self.rich_redo.clear();
        if !sealed && matches!(kind, EditKind::Type | EditKind::Backspace) {
            if let Some(last) = self.rich_undo.last() {
                if last.kind == kind {
                    return;
                }
            }
        }
        if self.rich_undo.len() == MAX_UNDO {
            self.rich_undo.remove(0);
        }
        self.rich_undo.push(RichEdit {
            doc: before_doc,
            before,
            kind,
        });
    }

    fn apply(&mut self, range: Range<usize>, inserted: &str, kind: EditKind) {
        if range.is_empty() && inserted.is_empty() {
            return;
        }
        if self.rich.is_some() {
            let before = (self.anchor, self.head);
            let before_doc = self.rich.as_ref().unwrap().clone();
            let caret = self.rich.as_mut().unwrap().replace(range, inserted);
            self.text = self.rich.as_ref().unwrap().text.clone();
            self.anchor = caret;
            self.head = caret;
            self.upstream = false;
            self.goal_x = None;
            self.reveal = true;
            let split_word = kind == EditKind::Type
                && inserted.chars().all(char::is_whitespace)
                && !inserted.is_empty();
            self.push_rich_undo(before_doc, before, kind);
            if split_word {
                self.sealed = true;
            }
            return;
        }
        let edit = Edit {
            at: range.start,
            removed: self.text[range.clone()].to_string(),
            inserted: inserted.to_string(),
            before: (self.anchor, self.head),
            kind,
        };
        self.text.replace_range(range.clone(), inserted);
        self.anchor = range.start + inserted.len();
        self.head = self.anchor;
        self.upstream = false;
        self.goal_x = None;
        self.reveal = true;
        self.redo.clear();

        let sealed = std::mem::take(&mut self.sealed);
        if let Some(last) = self.undo.last_mut().filter(|l| !sealed && l.kind == kind) {
            let next_word = last.inserted.ends_with(char::is_whitespace)
                && !inserted.starts_with(char::is_whitespace);
            match kind {
                EditKind::Type
                    if edit.removed.is_empty()
                        && last.at + last.inserted.len() == edit.at
                        && !next_word =>
                {
                    last.inserted.push_str(inserted);
                    return;
                }
                EditKind::Backspace if edit.at + edit.removed.len() == last.at => {
                    last.at = edit.at;
                    last.removed.insert_str(0, &edit.removed);
                    return;
                }
                _ => {}
            }
        }
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(edit);
    }

    pub fn type_text(&mut self, text: &str) {
        self.apply(self.selection(), text, EditKind::Type);
    }

    pub fn insert(&mut self, text: &str) {
        self.replace(self.selection(), text);
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let start = self.floor_grapheme(range.start);
        let end = self.floor_grapheme(range.end).max(start);
        self.apply(start..end, text, EditKind::Other);
        self.sealed = true;
    }

    pub fn insert_newline(&mut self) {
        if self.rich.is_none() {
            self.insert("\n");
            return;
        }
        let range = self.selection();
        let before = (self.anchor, self.head);
        let before_doc = self.rich.as_ref().unwrap().clone();
        let caret = self.rich.as_mut().unwrap().insert_newline(range);
        self.text = self.rich.as_ref().unwrap().text.clone();
        self.anchor = caret;
        self.head = caret;
        self.upstream = false;
        self.goal_x = None;
        self.reveal = true;
        self.push_rich_undo(before_doc, before, EditKind::Other);
        self.sealed = true;
    }

    pub fn toggle_style(&mut self, style: InlineStyle) -> bool {
        if self.rich.is_none() {
            return false;
        }
        let range = self.selection();
        if range.is_empty() {
            self.rich.as_mut().unwrap().toggle_style(range, style);
            return false;
        }
        let before = (self.anchor, self.head);
        let before_doc = self.rich.as_ref().unwrap().clone();
        let changed = self.rich.as_mut().unwrap().toggle_style(range, style);
        if changed {
            self.push_rich_undo(before_doc, before, EditKind::Other);
            self.sealed = true;
            self.reveal = true;
        }
        changed
    }

    pub fn refresh_on_blur(&mut self) -> bool {
        let Some(doc) = &mut self.rich else {
            return false;
        };
        if !doc.refresh_if_dirty() {
            return false;
        }
        self.text = doc.text.clone();
        self.anchor = self.anchor.min(self.text.len());
        self.head = self.head.min(self.text.len());
        self.anchor = self.floor_grapheme(self.anchor);
        self.head = self.floor_grapheme(self.head);
        self.sealed = true;
        true
    }

    pub fn undo(&mut self) -> bool {
        if self.rich.is_some() {
            let Some(prev) = self.rich_undo.pop() else {
                return false;
            };
            let cur_doc = self.rich.replace(prev.doc).unwrap();
            let cur_sel = (self.anchor, self.head);
            self.text = self.rich.as_ref().unwrap().text.clone();
            (self.anchor, self.head) = prev.before;
            self.after_history();
            self.rich_redo.push(RichEdit {
                doc: cur_doc,
                before: cur_sel,
                kind: EditKind::Other,
            });
            return true;
        }
        let Some(edit) = self.undo.pop() else {
            return false;
        };
        self.text
            .replace_range(edit.at..edit.at + edit.inserted.len(), &edit.removed);
        (self.anchor, self.head) = edit.before;
        self.after_history();
        self.redo.push(edit);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.rich.is_some() {
            let Some(next) = self.rich_redo.pop() else {
                return false;
            };
            let cur_doc = self.rich.replace(next.doc).unwrap();
            let cur_sel = (self.anchor, self.head);
            self.text = self.rich.as_ref().unwrap().text.clone();
            (self.anchor, self.head) = next.before;
            self.after_history();
            self.rich_undo.push(RichEdit {
                doc: cur_doc,
                before: cur_sel,
                kind: EditKind::Other,
            });
            return true;
        }
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        self.text
            .replace_range(edit.at..edit.at + edit.removed.len(), &edit.inserted);
        self.anchor = edit.at + edit.inserted.len();
        self.head = self.anchor;
        self.after_history();
        self.undo.push(edit);
        true
    }

    fn after_history(&mut self) {
        self.sealed = true;
        self.goal_x = None;
        self.upstream = false;
        self.reveal = true;
    }

    pub fn set_preedit(&mut self, text: String, cursor: Option<(usize, usize)>) {
        self.reveal = true;
        if text.is_empty() {
            self.preedit = None;
            return;
        }
        if self.preedit.is_none() && !self.selection().is_empty() {
            self.apply(self.selection(), "", EditKind::Other);
            self.sealed = true;
        }
        let end = cursor.map_or(text.len(), |c| c.1.min(text.len()));
        let cursor = (0..=end)
            .rev()
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(0);
        self.preedit = Some(Preedit { text, cursor });
    }

    pub fn commit_ime(&mut self, text: &str) {
        self.preedit = None;
        self.apply(self.selection(), text, EditKind::Other);
        self.sealed = true;
    }

    /// why: macOS keeps the composition as plain text when a field loses focus.
    pub fn finish_composition(&mut self) -> bool {
        match self.preedit.take() {
            Some(p) => {
                self.commit_ime(&p.text);
                true
            }
            None => false,
        }
    }

    fn display(&self) -> (String, (usize, usize), Option<(usize, usize)>) {
        match &self.preedit {
            None => (self.text.clone(), (self.anchor, self.head), None),
            Some(p) => {
                let mut text = self.text.clone();
                text.insert_str(self.head, &p.text);
                let caret = self.head + p.cursor;
                (
                    text,
                    (caret, caret),
                    Some((self.head, self.head + p.text.len())),
                )
            }
        }
    }

    fn prev_grapheme(&self, at: usize) -> usize {
        self.text[..at]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_grapheme(&self, at: usize) -> usize {
        self.text[at..]
            .graphemes(true)
            .next()
            .map_or(at, |g| at + g.len())
    }

    fn word_at(&self, at: usize) -> Range<usize> {
        self.text
            .split_word_bound_indices()
            .map(|(i, w)| i..i + w.len())
            .find(|r| at < r.end)
            .unwrap_or_else(|| {
                let start = self
                    .text
                    .split_word_bound_indices()
                    .next_back()
                    .map_or(0, |(i, _)| i);
                start..self.text.len()
            })
    }

    fn paragraph_at(&self, at: usize) -> Range<usize> {
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |i| at + i);
        start..end
    }

    fn destination(&mut self, motion: Motion, geo: &Geometry<'_>) -> (usize, bool) {
        let at = self.head;
        let is_word = |w: &str| w.chars().any(char::is_alphanumeric);
        let (dest, upstream) = match motion {
            Motion::Left => {
                let prev = self.prev_grapheme(at);
                let next = self
                    .rich
                    .as_ref()
                    .map_or(prev, |doc| doc.step_left(at, prev));
                (next, false)
            }
            Motion::Right => {
                let next_g = self.next_grapheme(at);
                let next = self
                    .rich
                    .as_ref()
                    .map_or(next_g, |doc| doc.step_right(at, next_g));
                (next, false)
            }
            Motion::WordLeft => (
                self.text[..at]
                    .split_word_bound_indices()
                    .rev()
                    .find(|(_, w)| is_word(w))
                    .map_or(0, |(i, _)| i),
                false,
            ),
            Motion::WordRight => (
                self.text[at..]
                    .split_word_bound_indices()
                    .find(|(_, w)| is_word(w))
                    .map_or(self.text.len(), |(i, w)| at + i + w.len()),
                false,
            ),
            Motion::ParagraphStart => (self.paragraph_at(at).start, false),
            Motion::ParagraphEnd => (self.paragraph_at(at).end, false),
            Motion::Start => (0, false),
            Motion::End => (self.text.len(), false),
            Motion::LineStart => (geo.line(at, self.upstream).start, false),
            Motion::LineEnd => {
                let line = geo.line(at, self.upstream);
                (line.end, line.wrapped)
            }
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown => {
                let current = line_of(&geo.lines, at, self.upstream);
                let page = ((geo.region.viewport.height / geo.region.line_height) as usize).max(1);
                let target = match motion {
                    Motion::Up => current.checked_sub(1),
                    Motion::Down => Some(current + 1),
                    Motion::PageUp => (current > 0).then(|| current.saturating_sub(page)),
                    _ => Some((current + page).min(geo.lines.len() - 1)).filter(|&t| t > current),
                };
                let up = matches!(motion, Motion::Up | Motion::PageUp);
                match target.filter(|&t| t < geo.lines.len()) {
                    None if up => (0, false),
                    None => (self.text.len(), false),
                    Some(target_idx) => {
                        let goal = self.goal_x.unwrap_or_else(|| geo.x_for_offset(current, at));
                        let hit = geo.offset_in_line_idx(target_idx, goal);
                        self.goal_x = Some(goal);
                        hit
                    }
                }
            }
        };
        let snapped = self.rich.as_ref().map_or(dest, |doc| {
            let left = matches!(motion, Motion::Left | Motion::WordLeft | Motion::LineStart);
            doc.snap_offset(dest, left)
        });
        (snapped, upstream)
    }

    pub fn move_caret(&mut self, motion: Motion, extend: bool, geo: &Geometry<'_>) {
        if let Some(doc) = &mut self.rich {
            doc.pending_marks = None;
        }
        let selection = self.selection();
        self.sealed = true;
        self.reveal = true;
        if !extend && !selection.is_empty() && matches!(motion, Motion::Left | Motion::Right) {
            self.head = if motion == Motion::Left {
                selection.start
            } else {
                selection.end
            };
            self.anchor = self.head;
            self.goal_x = None;
            return;
        }
        let keep_goal = matches!(
            motion,
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown
        );
        if !keep_goal {
            self.goal_x = None;
        }
        (self.head, self.upstream) = self.destination(motion, geo);
        if !extend {
            self.anchor = self.head;
        } else if let Some(doc) = &self.rich {
            let lo = self.anchor.min(self.head);
            let hi = self.anchor.max(self.head);
            let expanded = doc.expand_range_for_atoms(lo..hi);
            if self.anchor <= self.head {
                self.anchor = expanded.start;
                self.head = expanded.end;
            } else {
                self.anchor = expanded.end;
                self.head = expanded.start;
            }
        }
    }

    pub fn delete(&mut self, motion: Motion, geo: &Geometry<'_>) {
        let mut range = self.selection();
        if range.is_empty() && self.rich.is_some() {
            if motion == Motion::Left {
                let before = (self.anchor, self.head);
                let before_doc = self.rich.as_ref().unwrap().clone();
                if let Some(caret) = self
                    .rich
                    .as_mut()
                    .unwrap()
                    .backspace_quote_start(self.head..self.head)
                {
                    self.text = self.rich.as_ref().unwrap().text.clone();
                    self.anchor = caret;
                    self.head = caret;
                    self.upstream = false;
                    self.goal_x = None;
                    self.reveal = true;
                    self.push_rich_undo(before_doc, before, EditKind::Other);
                    self.sealed = true;
                    return;
                }
                if let Some(atom_range) = self.rich.as_ref().unwrap().atom_ending_at(self.head) {
                    self.apply(atom_range, "", EditKind::Other);
                    self.sealed = true;
                    return;
                }
            } else if motion == Motion::Right {
                if let Some(atom_range) = self.rich.as_ref().unwrap().atom_starting_at(self.head) {
                    self.apply(atom_range, "", EditKind::Other);
                    self.sealed = true;
                    return;
                }
            }
        }
        let kind = if range.is_empty() && motion == Motion::Left {
            EditKind::Backspace
        } else {
            EditKind::Other
        };
        if range.is_empty() {
            let (to, _) = self.destination(motion, geo);
            range = to.min(self.head)..to.max(self.head);
            if range.is_empty() && motion == Motion::LineStart {
                range = self.prev_grapheme(self.head)..self.head;
            }
        }
        self.apply(range, "", kind);
    }

    pub fn kill_to_paragraph_end(&mut self) {
        let mut range = self.head..self.paragraph_at(self.head).end;
        if range.is_empty() {
            range.end = self.next_grapheme(self.head);
        }
        self.killed = self.text[range.clone()].to_string();
        self.apply(range, "", EditKind::Other);
    }

    pub fn yank(&mut self) {
        let text = self.killed.clone();
        self.insert(&text);
    }

    pub fn transpose(&mut self) {
        let end = self.next_grapheme(self.head);
        let mid = if end == self.head {
            self.prev_grapheme(self.head)
        } else {
            self.head
        };
        let start = self.prev_grapheme(mid);
        if start < mid && mid < end {
            let swapped = format!("{}{}", &self.text[mid..end], &self.text[start..mid]);
            self.replace(start..end, &swapped);
        }
    }

    pub fn point(
        &mut self,
        point: Point,
        clicks: u32,
        from: Option<Range<usize>>,
        geo: &Geometry<'_>,
    ) -> Range<usize> {
        let (at, upstream) = geo.offset_at(point);
        let unit = match clicks {
            0 | 1 => at..at,
            2 => self.word_at(at),
            _ => self.paragraph_at(at),
        };
        let origin = from.unwrap_or_else(|| unit.clone());
        if unit.start < origin.start {
            self.select(origin.end, unit.start);
        } else {
            self.select(origin.start, unit.end.max(origin.end));
        }
        self.upstream = upstream && clicks <= 1;
        origin
    }

    pub fn trigger(&self, trigger: char) -> Option<Trigger<'_>> {
        if !self.selection().is_empty() || self.is_composing() {
            return None;
        }
        let start = self.text[..self.head]
            .rfind(char::is_whitespace)
            .map_or(0, |i| self.next_grapheme(i));
        let query = self.text[start..self.head].strip_prefix(trigger)?;
        (self.dismissed_trigger != Some(start)).then_some(Trigger {
            range: (start, self.head),
            query,
        })
    }

    pub(crate) fn dismiss_trigger(&mut self) {
        self.dismissed_trigger = Some(
            self.text[..self.head]
                .rfind(char::is_whitespace)
                .map_or(0, |i| self.next_grapheme(i)),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trigger<'a> {
    pub range: (usize, usize),
    pub query: &'a str,
}

/// why: measured from the current text, which may be newer than the last frame.
pub struct Geometry<'a> {
    region: &'a EditorRegion,
    measurer: &'a dyn TextMeasurer,
    text: String,
    lines: Vec<EditorLine>,
    use_visual: bool,
}

impl<'a> Geometry<'a> {
    pub fn new(text: &str, region: &'a EditorRegion, measurer: &'a dyn TextMeasurer) -> Self {
        if !region.visual_lines.is_empty() && region.display_text == text {
            let lines = region
                .visual_lines
                .iter()
                .map(|vl| EditorLine {
                    start: vl.start,
                    end: vl.end,
                    wrapped: vl.wrapped,
                })
                .collect();
            return Self {
                region,
                measurer,
                text: text.to_string(),
                lines,
                use_visual: true,
            };
        }
        let width = region
            .multiline
            .then(|| (region.viewport.width - 2.0).max(1.0));
        // why: the wrap cache is keyed by the style the layout used, which allows wrapping.
        let style = TextStyle {
            wrap: true,
            ..region.style.clone()
        };
        Self {
            region,
            measurer,
            text: text.to_string(),
            lines: wrap_lines(text, &style, width, measurer),
            use_visual: false,
        }
    }

    fn line(&self, offset: usize, upstream: bool) -> EditorLine {
        self.lines[line_of(&self.lines, offset, upstream)]
    }

    fn x_for_offset(&self, line_idx: usize, offset: usize) -> f32 {
        if self.use_visual {
            let vl = &self.region.visual_lines[line_idx];
            return vl.x + x_at_clusters(&vl.clusters, &(vl.start..vl.end), offset);
        }
        let cur = self.lines[line_idx];
        let cur_run = &self.text[cur.start..cur.end];
        let cur_xs = drawn_offsets(
            cur_run,
            &self.region.style,
            self.region.masked,
            self.measurer,
        );
        let align_x = line_align_offset(
            *cur_xs.last().unwrap_or(&0.0),
            self.region.viewport.width,
            self.region.style.align,
        );
        align_x + x_in_line(&self.text, cur, offset, &self.region.style, self.measurer)
    }

    fn offset_in_line_idx(&self, line_idx: usize, x: f32) -> (usize, bool) {
        if self.use_visual {
            let vl = &self.region.visual_lines[line_idx];
            let at = offset_at_clusters(&vl.clusters, &(vl.start..vl.end), &self.text, x - vl.x);
            return (at, vl.wrapped && at == vl.end);
        }
        let line = self.lines[line_idx];
        let run = &self.text[line.start..line.end];
        let xs = drawn_offsets(run, &self.region.style, self.region.masked, self.measurer);
        let align_x = line_align_offset(
            *xs.last().unwrap_or(&0.0),
            self.region.viewport.width,
            self.region.style.align,
        );
        let local_x = x - align_x;
        let mut best = (f32::INFINITY, line.start);
        let mut chars = 0;
        for (i, g) in run.grapheme_indices(true).chain([(run.len(), "")]) {
            let distance = (xs[chars] - local_x).abs();
            if distance < best.0 {
                best = (distance, line.start + i);
            }
            chars += g.chars().count();
        }
        (best.1, line.wrapped && best.1 == line.end)
    }

    pub(crate) fn offset_at(&self, p: Point) -> (usize, bool) {
        let r = self.region;
        let x = p.x - r.viewport.x + r.scroll.x;
        let y = p.y - r.viewport.y + r.scroll.y;
        if self.use_visual {
            let idx = r
                .visual_lines
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let dist = |vl: &roger_core::EditorVisualLine| {
                        (vl.y - y).max(y - (vl.y + vl.height)).max(0.0)
                    };
                    dist(a).total_cmp(&dist(b))
                })
                .map_or(0, |(i, _)| i);
            return self.offset_in_line_idx(idx, x);
        }
        let row = (y / r.line_height).floor();
        let idx = (row.max(0.0) as usize).min(self.lines.len() - 1);
        self.offset_in_line_idx(idx, x)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Editors(pub(crate) HashMap<String, EditorState>);

impl Editors {
    pub fn get(&self, id: &str) -> Option<&EditorState> {
        self.0.get(id)
    }

    pub fn text(&self, id: &str) -> &str {
        self.get(id).map_or("", EditorState::text)
    }

    pub fn output_text(&self, id: &str) -> &str {
        self.get(id).map_or("", EditorState::output_text)
    }

    pub(crate) fn entry(&mut self, id: &str) -> &mut EditorState {
        self.0.entry(id.to_string()).or_default()
    }

    pub(crate) fn sync(&mut self, regions: &[EditorRegion]) {
        self.0.retain(|id, _| regions.iter().any(|r| r.id == *id));
        for region in regions {
            let state = self.entry(&region.id);
            if region.supports_formatting {
                let people: Vec<SlackPerson> = region
                    .slack_people
                    .iter()
                    .map(|(id, name)| SlackPerson {
                        id: id.clone(),
                        name: name.clone(),
                    })
                    .collect();
                if let Some(value) = region.value.as_deref() {
                    if state
                        .rich
                        .as_ref()
                        .is_none_or(|doc| !doc.matches_source(value, &people))
                    {
                        *state = EditorState::new_slack(value, &people);
                    }
                }
            } else if state.rich.is_some() {
                *state = EditorState::new(region.value.clone().unwrap_or_default());
            } else if let Some(value) = region.value.as_ref().filter(|v| **v != state.text) {
                *state = EditorState::new(value.clone());
            }
            state.scroll = region.scroll;
            state.reveal = false;
            if state
                .dismissed_trigger
                .is_some_and(|start| start > state.head)
            {
                state.dismissed_trigger = None;
            }
        }
    }
}

pub struct FieldProps<'a> {
    pub value: Option<&'a str>,
    pub placeholder: &'a str,
    pub font: FontKind,
    pub size: f32,
    pub align: TextAlign,
    pub lines: RangeInclusive<usize>,
    pub submit_key: SubmitKey,
    pub on_submit: Option<UiAction>,
    pub spans: Vec<EditorSpan>,
    pub catch_all: bool,
    pub secrecy: Secrecy,
    pub spellcheck: bool,
}

impl Default for FieldProps<'_> {
    fn default() -> Self {
        Self {
            value: None,
            placeholder: "",
            font: FontKind::Sans,
            size: 13.0,
            align: TextAlign::Left,
            lines: 1..=1,
            submit_key: SubmitKey::Enter,
            on_submit: None,
            spans: Vec::new(),
            catch_all: false,
            secrecy: Secrecy::Open,
            spellcheck: false,
        }
    }
}

pub fn text_field(
    ui: &Interaction,
    id: &str,
    props: FieldProps<'_>,
    tokens: &ResolvedTokens,
) -> Element {
    let fresh;
    let state = match (ui.editors.get(id), props.value) {
        (Some(state), None) if !state.is_rich() => state,
        (Some(state), Some(value)) if !state.is_rich() && state.text == value => state,
        (_, value) => {
            fresh = EditorState::new(value.unwrap_or_default());
            &fresh
        }
    };
    let (text, selection, marked) = state.display();
    // why: spans were computed on the committed text and would be shifted by composed text.
    let spans = if marked.is_none() {
        props.spans
    } else {
        Vec::new()
    };
    let spellcheck = props.spellcheck && props.secrecy == Secrecy::Open;
    let misspelled = match spellcheck && marked.is_none() {
        true => ui.misspelled(id, &text).to_vec(),
        false => Vec::new(),
    };
    Element::editor(
        id,
        EditorSpec {
            spellcheck,
            misspelled,
            misspelled_color: tokens.danger,
            value: props.value.map(str::to_string),
            text,
            placeholder: props.placeholder.to_string(),
            style: TextStyle {
                font: if props.font.is_explicit_tracking() {
                    props.font
                } else {
                    props.font.normal()
                },
                size: props.size,
                line_height: tokens.line_height,
                color: tokens.text_primary,
                align: props.align,
                ..TextStyle::default()
            },
            placeholder_color: tokens.text_muted,
            selection_color: tokens.accent_color.with_alpha(0.35),
            caret_color: tokens.accent_color,
            spans,
            blocks: Vec::new(),
            supports_formatting: false,
            slack_people: Vec::new(),
            selection,
            upstream: state.upstream,
            marked,
            focused: ui.is_focused(id) && ui.window_active(),
            scroll: state.scroll,
            reveal_caret: state.reveal,
            multiline: *props.lines.end() > 1,
            min_lines: *props.lines.start(),
            max_lines: *props.lines.end(),
            submit_key: props.submit_key,
            on_submit: props.on_submit,
            catch_all: props.catch_all,
            secrecy: props.secrecy,
        },
    )
    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
}

#[allow(clippy::too_many_arguments)]
pub fn slack_text_field(
    ui: &Interaction,
    id: &str,
    value: &str,
    people: &[SlackPerson],
    placeholder: &str,
    lines: RangeInclusive<usize>,
    disabled: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fresh;
    let state = match ui.editors.get(id) {
        Some(state)
            if state
                .rich
                .as_ref()
                .is_some_and(|doc| doc.matches_source(value, people)) =>
        {
            state
        }
        _ => {
            fresh = EditorState::new_slack(value, people);
            &fresh
        }
    };
    let (text, selection, marked) = state.display();
    let preedit = marked.map(|(a, b)| (a, b.saturating_sub(a)));
    let doc = state.rich.as_ref().unwrap();
    let spans = doc.editor_spans(tokens, preedit);
    let blocks = doc.editor_blocks(tokens, preedit);
    let misspelled = match marked.is_none() && !disabled {
        true => ui.misspelled(id, &text).to_vec(),
        false => Vec::new(),
    };
    let mut el = Element::editor(
        id,
        EditorSpec {
            spellcheck: !disabled,
            misspelled,
            misspelled_color: tokens.danger,
            value: Some(value.to_string()),
            text,
            placeholder: placeholder.to_string(),
            style: TextStyle {
                font: FontKind::Sans,
                size: 14.0,
                line_height: 1.55,
                color: tokens.text_primary,
                align: TextAlign::Left,
                ..TextStyle::default()
            },
            placeholder_color: tokens.text_muted,
            selection_color: tokens.accent_color.with_alpha(0.35),
            caret_color: tokens.accent_color,
            spans,
            blocks,
            supports_formatting: true,
            slack_people: people
                .iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect(),
            selection,
            upstream: state.upstream,
            marked,
            focused: !disabled && ui.is_focused(id) && ui.window_active(),
            scroll: state.scroll,
            reveal_caret: state.reveal,
            multiline: true,
            min_lines: *lines.start(),
            max_lines: *lines.end(),
            submit_key: SubmitKey::CmdEnter,
            on_submit: None,
            catch_all: false,
            secrecy: Secrecy::Open,
        },
    )
    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0));
    if disabled {
        el = el.with_disabled(true).with_focusable(false);
    }
    el
}

pub fn composer_spans(text: &str, tokens: &ResolvedTokens) -> Vec<EditorSpan> {
    scan_composer_tokens(text)
        .into_iter()
        .filter(|t| t.kind != ComposerTokenKind::Quote)
        .map(|t| EditorSpan::highlight(t.start, t.end, tokens.accent_text, Some(tokens.accent_soft)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{ApproxTextMeasurer, NodeId, Rect, Size};

    fn region(chars_wide: f32) -> EditorRegion {
        let style = TextStyle::default();
        EditorRegion {
            id: "e".into(),
            node: NodeId(1),
            value: None,
            viewport: Rect::new(0.0, 0.0, chars_wide * style.size * 0.54 + 2.5, 60.0),
            scroll: Point::default(),
            content: Size::default(),
            line_height: 20.0,
            lines: Vec::new(),
            display_text: String::new(),
            selection: (0, 0),
            style,
            multiline: true,
            submit_key: SubmitKey::Enter,
            on_submit: None,
            catch_all: false,
            masked: false,
            spellcheck: false,
            supports_formatting: false,
            visual_lines: Vec::new(),
            slack_people: Vec::new(),
            caret: Rect::default(),
            caret_command: None,
        }
    }

    fn go(s: &mut EditorState, r: &EditorRegion, motion: Motion, extend: bool) {
        let text = s.text().to_string();
        s.move_caret(
            motion,
            extend,
            &Geometry::new(&text, r, &ApproxTextMeasurer),
        );
    }

    fn del(s: &mut EditorState, r: &EditorRegion, motion: Motion) {
        let text = s.text().to_string();
        s.delete(motion, &Geometry::new(&text, r, &ApproxTextMeasurer));
    }

    #[test]
    fn edits_whole_graphemes() {
        let r = region(80.0);
        let mut s = EditorState::new("a👨‍👩‍👧‍👦e\u{301}🇯🇵");
        del(&mut s, &r, Motion::Left);
        assert_eq!(s.text(), "a👨‍👩‍👧‍👦e\u{301}");
        go(&mut s, &r, Motion::Left, false);
        del(&mut s, &r, Motion::Left);
        assert_eq!(s.text(), "ae\u{301}");
        del(&mut s, &r, Motion::Right);
        assert_eq!(s.text(), "a");
    }

    #[test]
    fn selecting_inside_a_grapheme_snaps_to_its_start() {
        let mut s = EditorState::new("x👍🏽y");
        s.select(3, 5);
        assert_eq!(s.selection(), 1..1);
    }

    #[test]
    fn undo_groups_typing_by_word_and_redo_restores() {
        let mut s = EditorState::default();
        for c in ["h", "i", " ", "y", "o", "u"] {
            s.type_text(c);
        }
        assert!(s.undo());
        assert_eq!(s.text(), "hi ");
        assert!(s.undo());
        assert_eq!(s.text(), "");
        assert!(!s.undo());
        s.redo();
        s.redo();
        assert_eq!((s.text(), s.caret()), ("hi you", 6));
        s.undo();
        s.type_text("!");
        assert!(!s.redo());
        assert_eq!(s.text(), "hi !");
    }

    #[test]
    fn undo_restores_a_replaced_selection() {
        let mut s = EditorState::new("one two");
        s.select(4, 7);
        s.type_text("x");
        assert_eq!(s.text(), "one x");
        s.undo();
        assert_eq!((s.text(), s.selected_text()), ("one two", "two"));
    }

    #[test]
    fn japanese_composition_only_touches_the_text_on_commit() {
        let mut s = EditorState::new("前後");
        s.select(3, 3);
        s.set_preedit("にほん".into(), Some((9, 9)));
        assert_eq!(s.text(), "前後");
        let (shown, caret, marked) = s.display();
        assert_eq!(shown, "前にほん後");
        assert_eq!((caret.1, marked), (12, Some((3, 12))));
        s.set_preedit("日本".into(), Some((0, 3)));
        assert_eq!(s.display().1 .1, 6);
        s.commit_ime("日本");
        assert_eq!((s.text(), s.caret()), ("前日本後", 9));
        assert!(!s.is_composing());
        s.undo();
        assert_eq!(s.text(), "前後");
    }

    #[test]
    fn cancelling_composition_restores_nothing_and_blur_keeps_it() {
        let mut s = EditorState::new("a");
        s.set_preedit("か".into(), None);
        s.set_preedit(String::new(), None);
        assert_eq!(s.display().0, "a");
        s.set_preedit("か".into(), None);
        assert!(s.finish_composition());
        assert_eq!(s.text(), "aか");
    }

    #[test]
    fn moves_by_word_line_and_document() {
        let r = region(80.0);
        let mut s = EditorState::new("fix the_bug, now\nsecond");
        s.select(0, 0);
        go(&mut s, &r, Motion::WordRight, false);
        go(&mut s, &r, Motion::WordRight, false);
        assert_eq!(s.caret(), 11);
        go(&mut s, &r, Motion::WordLeft, true);
        assert_eq!(s.selected_text(), "the_bug");
        go(&mut s, &r, Motion::LineEnd, false);
        assert_eq!(s.caret(), 16);
        go(&mut s, &r, Motion::End, false);
        assert_eq!(s.caret(), 23);
    }

    #[test]
    fn vertical_moves_keep_the_column_across_short_lines() {
        let r = region(80.0);
        let mut s = EditorState::new("abcdef\nab\nabcdef");
        s.select(5, 5);
        go(&mut s, &r, Motion::Down, false);
        assert_eq!(s.caret(), 9);
        go(&mut s, &r, Motion::Down, false);
        assert_eq!(s.caret(), 15);
        go(&mut s, &r, Motion::Down, false);
        assert_eq!(s.caret(), 16);
    }

    #[test]
    fn end_of_a_wrapped_line_stays_on_that_line() {
        let r = region(3.0);
        let mut s = EditorState::new("abcdef");
        s.select(1, 1);
        go(&mut s, &r, Motion::LineEnd, false);
        assert_eq!((s.caret(), s.upstream), (3, true));
        go(&mut s, &r, Motion::LineStart, false);
        assert_eq!(s.caret(), 0);
    }

    #[test]
    fn clicks_select_words_and_paragraphs_and_dragging_extends() {
        let r = region(80.0);
        let mut s = EditorState::new("one two three\nfour");
        let text = s.text().to_string();
        let geo = Geometry::new(&text, &r, &ApproxTextMeasurer);
        let char_w = 13.0 * 0.54;
        let word = s.point(Point::new(char_w * 5.0, 5.0), 2, None, &geo);
        assert_eq!(s.selected_text(), "two");
        s.point(Point::new(char_w * 1.0, 5.0), 2, Some(word), &geo);
        assert_eq!(s.selected_text(), "one two");
        s.point(Point::new(char_w, 25.0), 3, None, &geo);
        assert_eq!(s.selected_text(), "four");
    }

    #[test]
    fn finds_the_trigger_word_until_dismissed() {
        let mut s = EditorState::new("run /pla");
        let t = s.trigger('/').unwrap();
        assert_eq!((t.range, t.query), ((4, 8), "pla"));
        assert!(s.trigger('@').is_none());
        s.dismiss_trigger();
        assert!(s.trigger('/').is_none());
    }

    #[test]
    fn kill_yank_and_transpose() {
        let mut s = EditorState::new("abc def");
        s.select(3, 3);
        s.kill_to_paragraph_end();
        s.select(0, 0);
        s.yank();
        assert_eq!(s.text(), " defabc");
        s.select(7, 7);
        s.transpose();
        assert_eq!(s.text(), " defacb");
    }

    #[test]
    fn right_aligned_field_hits_text_at_right_edge() {
        let mut r = region(20.0);
        r.style.align = TextAlign::Right;
        r.style.font = FontKind::Mono;
        let mut s = EditorState::new("42");
        let text = s.text().to_string();
        let geo = Geometry::new(&text, &r, &ApproxTextMeasurer);
        s.point(Point::new(r.viewport.width - 2.0, 5.0), 1, None, &geo);
        assert_eq!(s.caret(), 2);
        s.point(Point::new(2.0, 5.0), 1, None, &geo);
        assert_eq!(s.caret(), 0);
    }
}
