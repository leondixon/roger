//! why: the only interaction state kept between frames; views read it and never change it.

use crate::dnd::{DragState, Dragging, DRAG_THRESHOLD};
use crate::editor::{
    command_for_key, EditCommand, EditorCaretSnapshot, EditorState, Editors, Geometry,
};
use crate::focus;
use crate::motion::Motions;
use crate::popover::{
    Popovers, DOCK_HOVER_CLEAR_DELAY, PREVIEW_CLOSE_DELAY, PREVIEW_DELAY, TOOLTIP_DELAY,
};
use crate::scroll::{pan_target, ScrollSnapshot, Scrolls};
use crate::selection::{on_link, press_target, PageSelection, Selected, SelectionContext};
use roger_core::{
    Anchor, AnchorTo, Color, CursorKind, DragEvent, DragPhase, EditorRegion, FocusState, FocusStop, FrameOutput,
    HitRegion, ImeEvent, InputEvent, KeyCode, LayerKind, Modifiers, NativeAction, NodeId, PageExit, PaintCommand, Point,
    PointerButton, ResolvedTokens, Role, ScrollAxis, TextMeasurer, UiAction, UiCommand,
};
use roger_text::select::SelectionMap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::Range;

const DOUBLE_CLICK_SECS: f64 = 0.5;
const DOUBLE_CLICK_DISTANCE: f32 = 5.0;
const SETTLE_SECS: f64 = 0.5;
const WHEEL_ZOOM_RATE: f32 = 0.0025;
const BLINK_SECS: f64 = 0.53;
/// why: a pause this long starts a new wheel gesture, which may pick another container.
const WHEEL_LATCH_SECS: f64 = 0.15;
/// why: layout can reveal something that needs another layout; it settles in two or three passes.
const MAX_PASSES: usize = 5;
pub const PULL_THRESHOLD: f32 = 64.0;

pub trait Clipboard {
    fn read_text(&mut self) -> Option<String>;
    /// why: only asked for when the focused element takes files, and then preferred over text.
    fn read_files(&mut self) -> Vec<String>;
    fn write_text(&mut self, text: &str);
}

#[derive(Debug, Clone, Default)]
pub struct MemoryClipboard {
    pub text: Option<String>,
    pub files: Vec<String>,
}

impl Clipboard for MemoryClipboard {
    fn read_text(&mut self) -> Option<String> {
        self.text.clone()
    }

    fn read_files(&mut self) -> Vec<String> {
        self.files.clone()
    }

    fn write_text(&mut self, text: &str) {
        *self = Self {
            text: Some(text.to_string()),
            files: Vec::new(),
        };
    }
}

pub struct Host<'a> {
    pub frame: &'a FrameOutput,
    pub measurer: &'a dyn TextMeasurer,
    pub clipboard: &'a mut dyn Clipboard,
    pub now: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    pub actions: Vec<UiAction>,
    pub handled: bool,
    pub hover_changed: bool,
    pub repaint: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KitSnapshot {
    pub focused_test_id: Option<String>,
    pub text_focused: bool,
    pub scrolls: HashMap<String, ScrollSnapshot>,
    pub editors: HashMap<String, EditorCaretSnapshot>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditState {
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_selection: bool,
    pub has_text: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Capture {
    Press {
        id: Option<String>,
        action: Option<UiAction>,
        origin: Point,
        drag: Option<(String, String)>,
        double: Option<UiAction>,
    },
    Drag,
    Pan {
        scroll: String,
        from: Point,
        origin: Point,
    },
    Text,
    Select {
        editor: String,
        clicks: u32,
        origin: Range<usize>,
    },
    Thumb {
        scroll: String,
        vertical: bool,
        grab: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Click {
    at: f64,
    point: Point,
    count: u32,
    target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Spelling {
    text: String,
    misspelled: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Guarded {
    key: String,
    changed_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct HoverPreview {
    anchor: String,
    leave_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DockHover {
    task_id: String,
    leave_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Pull {
    scroll: String,
    distance: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Interaction {
    pub focus: FocusState,
    pub editors: Editors,
    pub scroll: Scrolls,
    pub popovers: Popovers,
    pub drag: DragState,
    pub motion: Motions,
    #[serde(default)]
    pub pressed_test_id: Option<String>,
    now: f64,
    advanced_at: f64,
    keyboard: bool,
    text_focused: bool,
    window_inactive: bool,
    pointer: Option<Point>,
    capture: Option<Capture>,
    last_click: Option<Click>,
    guards: HashMap<String, Guarded>,
    spelling: HashMap<String, Spelling>,
    wheel: Option<(f64, String)>,
    #[serde(default)]
    pull: Option<Pull>,
    hovered_at: f64,
    tooltip_done: bool,
    active_preview: Option<HoverPreview>,
    dock_hover: Option<DockHover>,
    fresh_popover: Option<String>,
    returns: Vec<(String, Option<String>)>,
    // why: a focus request made after closing one has to replace where it would return focus.
    closed: Vec<String>,
    reveal: Option<String>,
    reveal_text: Option<(String, Vec<String>)>,
    queued: Vec<UiAction>,
    wants_frame: bool,
    selection: PageSelection,
    repaint_only: bool,
}

impl Interaction {
    pub fn with_focus(focused: Option<&str>, hovered: Option<&str>) -> Self {
        Self {
            motion: Motions::still(),
            keyboard: focused.is_some(),
            focus: FocusState {
                focused_test_id: focused.map(str::to_string),
                hovered_test_id: hovered.map(str::to_string),
            },
            ..Self::default()
        }
    }

    fn has_focus(&self, id: &str) -> bool {
        self.focus.focused_test_id.as_deref() == Some(id)
    }

    pub fn is_focused(&self, id: &str) -> bool {
        self.has_focus(id) && (self.text_focused || self.keyboard)
    }

    pub fn is_hovered(&self, id: &str) -> bool {
        self.focus.hovered_test_id.as_deref() == Some(id)
    }

    pub fn is_pressed(&self, id: &str) -> bool {
        self.pressed_test_id.as_deref() == Some(id)
    }

    /// why: a view must not mark focus itself while the frame draws the ring.
    pub fn shows_ring(&self) -> bool {
        self.keyboard && !self.text_focused && self.window_active()
    }

    pub fn shows_text_focus(&self) -> bool {
        self.text_focused && self.window_active()
    }

    pub fn window_active(&self) -> bool {
        !self.window_inactive
    }

    pub fn pull_distance(&self, scroll: &str) -> f32 {
        self.pull
            .as_ref()
            .filter(|pull| pull.scroll == scroll)
            .map_or(0.0, |pull| pull.distance)
    }

    pub fn pointer(&self) -> Option<Point> {
        self.pointer
    }

    pub(crate) fn is_scroll_active(&self, id: &str) -> bool {
        matches!(&self.capture, Some(Capture::Thumb { scroll, .. }) if scroll == id)
    }

    fn focused_editor<'f>(&self, frame: &'f FrameOutput) -> Option<&'f EditorRegion> {
        frame
            .interaction
            .editor(self.focus.focused_test_id.as_deref()?)
    }

    pub fn ime_area(&self, frame: &FrameOutput) -> Option<roger_core::Rect> {
        self.focused_editor(frame).map(|e| e.caret)
    }

    pub fn is_composing(&self) -> bool {
        self.focus
            .focused_test_id
            .as_deref()
            .and_then(|id| self.editors.get(id))
            .is_some_and(EditorState::is_composing)
    }

    pub fn has_active_capture(&self) -> bool {
        self.capture.is_some()
            || self.pressed_test_id.is_some()
            || self.drag.current.is_some()
    }

    pub fn capture_snapshot(&self) -> KitSnapshot {
        KitSnapshot {
            focused_test_id: self.focus.focused_test_id.clone(),
            text_focused: self.text_focused,
            scrolls: self.scroll.snapshot(),
            editors: self.editors.snapshot_carets(),
        }
    }

    pub fn restore_focus(&mut self, snap: &KitSnapshot) {
        if snap.focused_test_id.is_some() {
            self.focus.focused_test_id = snap.focused_test_id.clone();
            self.text_focused = snap.text_focused;
        }
    }

    pub fn apply_caret_snapshot(&mut self, snap: &KitSnapshot) -> usize {
        self.editors.apply_caret_snapshot(&snap.editors)
    }

    pub fn restore_focus_and_carets(&mut self, snap: &KitSnapshot) {
        self.restore_focus(snap);
        let _ = self.apply_caret_snapshot(snap);
    }

    pub fn apply_scroll_snapshot(&mut self, snap: &KitSnapshot) -> usize {
        self.scroll.apply_snapshot(&snap.scrolls)
    }

    pub fn selection(&self) -> Option<&Selected> {
        self.selection.shown()
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection.text()
    }

    pub fn selection_context(
        &self,
        max_before: usize,
        max_after: usize,
    ) -> Option<SelectionContext> {
        self.selection.context(max_before, max_after)
    }

    pub fn edit_state(&self, frame: &FrameOutput) -> Option<EditState> {
        let Some(region) = self.focused_editor(frame) else {
            return self.selection.has_region().then(|| EditState {
                has_selection: self.selection.has_text(),
                has_text: true,
                ..EditState::default()
            });
        };
        let state = self.editors.get(&region.id)?;
        (!state.is_composing()).then(|| EditState {
            can_undo: state.can_undo(),
            can_redo: state.can_redo(),
            has_selection: !state.selection().is_empty(),
            has_text: !state.text().is_empty(),
        })
    }

    pub fn advance(&mut self, now: f64) -> bool {
        let raw_dt = (now - self.advanced_at).max(0.0) as f32;
        let dt = raw_dt.clamp(0.0, 0.05);
        let moving = self.is_animating();
        self.now = now;
        self.advanced_at = now;
        self.motion.tick(now);
        for state in self.scroll.0.values_mut() {
            state.tick(dt);
            state.tick_reveal(raw_dt);
        }
        for (id, x, y) in self.selection.autoscroll() {
            self.scroll.entry(id).scroll_by(x * dt, y * dt);
        }
        self.wants_frame = false;
        moving
    }

    pub fn is_animating(&self) -> bool {
        self.wants_frame
            || self.motion.is_animating()
            || self
                .scroll
                .0
                .values()
                .any(|s| s.is_moving() || s.is_fading())
            || !self.selection.autoscroll().is_empty()
    }

    pub fn next_blink(&self, frame: &FrameOutput) -> Option<f64> {
        let origin = self.blink_origin(frame)?;
        let phase = ((self.now - origin) / BLINK_SECS).floor() + 1.0;
        Some(origin + phase * BLINK_SECS)
    }

    pub fn next_tooltip(&self, frame: &FrameOutput) -> Option<f64> {
        let mut next: Option<f64> = None;
        let mut consider = |at: f64| {
            if at > self.now {
                next = Some(next.map_or(at, |cur| cur.min(at)));
            }
        };
        for wait in self.scroll.0.values().filter_map(|s| s.fade_starts_in()) {
            consider(self.now + f64::from(wait));
        }
        if self.focus.hovered_test_id.is_some() {
            consider(self.hovered_at + PREVIEW_DELAY);
        }
        if let Some(leave_at) = self.active_preview.as_ref().and_then(|p| p.leave_at) {
            consider(leave_at + PREVIEW_CLOSE_DELAY);
        }
        if let Some(leave_at) = self.dock_hover.as_ref().and_then(|h| h.leave_at) {
            consider(leave_at + DOCK_HOVER_CLEAR_DELAY);
        }
        if self.pending_tooltip(frame).is_some() {
            consider(self.hovered_at + TOOLTIP_DELAY);
        }
        next
    }

    pub fn previews(&self, test_id: &str) -> bool {
        if let Some(preview) = &self.active_preview {
            if preview.anchor == test_id {
                return preview
                    .leave_at
                    .is_none_or(|at| self.now < at + PREVIEW_CLOSE_DELAY);
            }
        }
        !self.tooltip_done
            && self.focus.hovered_test_id.as_deref() == Some(test_id)
            && self.now >= self.hovered_at + PREVIEW_DELAY
    }

    pub fn active_preview_anchor(&self) -> Option<&str> {
        let preview = self.active_preview.as_ref()?;
        preview
            .leave_at
            .is_none_or(|at| self.now < at + PREVIEW_CLOSE_DELAY)
            .then_some(preview.anchor.as_str())
    }

    pub fn hovered_dock_task(&self) -> Option<&str> {
        if let Some(id) = self
            .focus
            .hovered_test_id
            .as_deref()
            .and_then(dock_row_task_id)
        {
            return Some(id);
        }
        let hover = self.dock_hover.as_ref()?;
        hover
            .leave_at
            .is_none_or(|at| self.now < at + DOCK_HOVER_CLEAR_DELAY)
            .then_some(hover.task_id.as_str())
    }

    fn blink_origin(&self, frame: &FrameOutput) -> Option<f64> {
        let region = self.focused_editor(frame)?;
        region.caret_command?;
        self.editors.get(&region.id).map(|s| s.active_at)
    }

    pub fn blink(&self, frame: &mut FrameOutput, tokens: &ResolvedTokens) -> bool {
        let Some(origin) = self.blink_origin(frame) else {
            return false;
        };
        let on = ((self.now - origin) / BLINK_SECS) as i64 % 2 == 0;
        let command = self.focused_editor(frame).and_then(|r| r.caret_command);
        let Some(PaintCommand::Rect { fill, .. }) =
            command.and_then(|i| frame.paint_list.commands.get_mut(i))
        else {
            return false;
        };
        let want = tokens.accent_color.with_alpha(if on { 1.0 } else { 0.0 });
        std::mem::replace(fill, want) != want
    }

    fn pending_tooltip(&self, frame: &FrameOutput) -> Option<(String, String)> {
        if self.tooltip_done
            || self.popovers.tooltip.is_some()
            || self.capture.is_some()
            || self.active_preview.is_some()
        {
            return None;
        }
        let hit = frame.hit_test(self.pointer?)?;
        let region = frame.interaction.gesture_at(hit, |g| g.tooltip.is_some())?;
        Some((region.id.clone(), region.gestures.tooltip.clone()?))
    }

    pub fn settle<E>(
        &mut self,
        tokens: &ResolvedTokens,
        render: impl FnMut(&Self) -> Result<FrameOutput, E>,
    ) -> Result<FrameOutput, E> {
        self.settle_frame(tokens, None, render)
    }

    pub fn settle_with_text<E>(
        &mut self,
        tokens: &ResolvedTokens,
        measurer: &dyn TextMeasurer,
        render: impl FnMut(&Self) -> Result<FrameOutput, E>,
    ) -> Result<FrameOutput, E> {
        let mut frame = self.settle_frame(tokens, Some(measurer), render)?;
        self.selection
            .paint(&mut frame, measurer, selection_color(tokens));
        Ok(frame)
    }

    pub fn repaint_selection(
        &mut self,
        frame: &mut FrameOutput,
        tokens: &ResolvedTokens,
        measurer: &dyn TextMeasurer,
    ) {
        self.selection.strip(frame);
        self.selection
            .paint(frame, measurer, selection_color(tokens));
    }

    fn settle_frame<E>(
        &mut self,
        tokens: &ResolvedTokens,
        measurer: Option<&dyn TextMeasurer>,
        mut render: impl FnMut(&Self) -> Result<FrameOutput, E>,
    ) -> Result<FrameOutput, E> {
        // why: the frame these positions were in is being replaced.
        self.selection.forget_paint();
        let mut frame = render(self)?;
        for _ in 1..MAX_PASSES {
            let moved = measurer
                .is_some_and(|m| self.selection.refresh(self.pointer, &frame, m));
            let synced = self.sync(&frame);
            let found = measurer.is_some_and(|m| self.reveal_passage(&frame, m));
            if !(synced | moved | found) {
                break;
            }
            frame = render(self)?;
        }
        if let Some(id) = self.focus.focused_test_id.clone() {
            if let Some(node) = frame
                .ui_tree
                .nodes
                .iter_mut()
                .find(|n| n.test_id.as_deref() == Some(&id))
            {
                node.focused = true;
            }
            let role = frame.interaction.stop(&id).map(|s| s.role);
            if let Some(role) = role {
                // why: focus can be asked for before the field is first drawn.
                self.text_focused = role == Role::TextBox;
            }
            // why: a menu highlights the focused item itself.
            let in_menu = role == Some(Role::MenuItem);
            if self.shows_ring() && !in_menu {
                focus::paint_ring(&mut frame, &id, tokens);
            }
        }
        self.blink(&mut frame, tokens);
        self.watch_guards(&frame);
        Ok(frame)
    }

    fn watch_guards(&mut self, frame: &FrameOutput) {
        for guard in &frame.interaction.press_guards {
            let seen = self
                .guards
                .entry(guard.id.clone())
                .or_insert_with(|| Guarded {
                    key: guard.key.clone(),
                    changed_at: None,
                });
            if seen.key != guard.key {
                seen.key.clone_from(&guard.key);
                seen.changed_at = Some(self.now);
            }
        }
    }

    pub fn is_settling(&self, now: f64) -> bool {
        self.guards.keys().any(|id| self.settles(id, now))
    }

    fn settles(&self, guard_id: &str, now: f64) -> bool {
        let changed = self.guards.get(guard_id).and_then(|g| g.changed_at);
        changed.is_some_and(|at| now - at < SETTLE_SECS)
    }

    /// why: checking belongs to the system, so the app asks it about the text of each field named
    /// here and hands the answer back.
    pub fn unchecked_spelling<'f>(&self, frame: &'f FrameOutput) -> Vec<(&'f str, &'f str)> {
        frame
            .interaction
            .editors
            .iter()
            .filter(|e| e.spellcheck)
            .filter(|e| {
                let checked = self.spelling.get(&e.id);
                checked.is_none_or(|c| c.text != e.display_text)
            })
            .map(|e| (e.id.as_str(), e.display_text.as_str()))
            .collect()
    }

    pub fn unchecked_live_spelling<'a>(&'a self, frame: &FrameOutput) -> Vec<(String, &'a str)> {
        frame
            .interaction
            .editors
            .iter()
            .filter(|e| e.spellcheck)
            .filter_map(|e| {
                let editor = self.editors.get(&e.id)?;
                let text = editor.text();
                let checked = self.spelling.get(&e.id);
                checked
                    .is_none_or(|c| c.text != text)
                    .then(|| (e.id.clone(), text))
            })
            .collect()
    }

    pub fn set_misspelled(&mut self, id: &str, text: &str, misspelled: Vec<(usize, usize)>) {
        let text = text.to_string();
        self.spelling
            .insert(id.to_string(), Spelling { text, misspelled });
    }

    pub fn misspelled(&self, id: &str, text: &str) -> &[(usize, usize)] {
        match self.spelling.get(id) {
            Some(checked) if checked.text == text => &checked.misspelled,
            _ => &[],
        }
    }

    pub fn forget_spelling(&mut self) {
        self.spelling.clear();
    }

    pub fn misspelling_at(
        &self,
        frame: &FrameOutput,
        measurer: &dyn TextMeasurer,
        p: Point,
    ) -> Option<(String, Range<usize>)> {
        let hit = frame.hit_test(p).filter(|h| h.focusable)?;
        let id = hit.test_id.as_deref()?;
        let region = frame.interaction.editor(id)?;
        if !region.spellcheck || self.editors.get(id).is_some_and(EditorState::is_composing) {
            return None;
        }
        let text = &region.display_text;
        let geo = Geometry::new(text, region, measurer);
        let &(start, end) = self
            .misspelled(id, text)
            .iter()
            .find(|&&(from, to)| geo.range_contains(from..to, p))?;
        Some((id.to_string(), start..end))
    }

    pub fn take_actions(&mut self) -> Vec<UiAction> {
        std::mem::take(&mut self.queued)
    }

    fn sync(&mut self, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let mut again = self.motion.sync(&f.motions);
        self.editors.sync(&f.editors);
        for region in &f.scrolls {
            let state = self.scroll.entry(&region.id);
            again |= state.sync(region);
            let start = region
                .start_at
                .as_deref()
                .and_then(|id| frame.ui_tree.find_by_test_id(id))
                .filter(|n| region.span.contains(n.id));
            if let Some(node) = start {
                again |= state.start_at(node.bounds.y - region.bounds.y + region.offset.y);
            }
            match region.follow.as_deref() {
                Some(child_id) if state.follow_target() != Some(child_id) => {
                    if let Some(node) = frame
                        .ui_tree
                        .find_by_test_id(child_id)
                        .filter(|n| region.span.contains(n.id) && region.span.first != n.id.0)
                    {
                        state.set_follow_target(Some(child_id.to_string()));
                        let x = node.bounds.x - region.bounds.x + region.offset.x;
                        let y = node.bounds.y - region.bounds.y + region.offset.y;
                        let smooth = region.follow_smooth && !self.motion.reduced;
                        let moved = state.reveal_rect_smooth(
                            Point::new(x, y),
                            Point::new(x + node.bounds.width, y + node.bounds.height),
                            smooth,
                        );
                        if moved {
                            if smooth {
                                self.wants_frame = true;
                            } else {
                                again = true;
                            }
                        }
                    }
                }
                None => state.set_follow_target(None),
                _ => {}
            }
        }
        self.scroll.clear_absent(&f.scrolls);

        let open_before = self.popovers.open.len();
        self.popovers
            .open
            .retain(|(id, _)| frame.ui_tree.find_by_test_id(id).is_some());
        again |= self.popovers.open.len() != open_before;

        again |= self.sync_layers(frame);
        if let Some(id) = self.fresh_popover.take() {
            let target = f
                .layers
                .iter()
                .find(|l| l.id == id)
                .and_then(|l| l.autofocus.as_deref())
                .and_then(|name| f.stop(name))
                .or_else(|| {
                    frame.ui_tree.find_by_test_id(&id).and_then(|panel| {
                        let last = last_descendant(frame, panel.id);
                        f.stops
                            .iter()
                            .find(|s| s.node.0 >= panel.id.0 && s.node.0 <= last)
                    })
                });
            if let Some(stop) = target.filter(|s| !self.has_focus(&s.id)) {
                self.set_focus(frame, &stop.id);
                again = true;
            }
        }
        if let Some(id) = self.focus.focused_test_id.as_deref() {
            if let Some(stop) = f.stop(id) {
                let is_text = stop.role == Role::TextBox;
                if self.text_focused != is_text {
                    self.text_focused = is_text;
                    again = true;
                }
            }
        }

        let list = completion_list(frame);
        let keep = self
            .popovers
            .highlighted
            .as_ref()
            .is_some_and(|h| list.iter().any(|s| s == h));
        if !keep {
            let next = list.first().map(|s| s.to_string());
            again |= next != self.popovers.highlighted;
            self.popovers.highlighted = next;
        }

        if let Some(id) = self.reveal.take() {
            again |= self.reveal_node(frame, &id);
        }

        if self.capture.is_none() {
            if let Some(point) = self.pointer {
                let hovered = frame.hit_test(point).and_then(|h| h.test_id.clone());
                if hovered != self.focus.hovered_test_id {
                    self.set_hovered(hovered);
                    self.wants_frame = true;
                }
            }
            again |= self.sync_hover_preview(frame);
            again |= self.sync_dock_hover();
            if self.now >= self.hovered_at + TOOLTIP_DELAY {
                if let Some(tip) = self.pending_tooltip(frame) {
                    self.popovers.tooltip = Some(tip);
                    again = true;
                }
            }
        }
        again
    }

    fn sync_hover_preview(&mut self, frame: &FrameOutput) -> bool {
        let mut changed = false;
        if let Some(hovered) = self.focus.hovered_test_id.as_deref() {
            let preview_id = format!("{hovered}-preview");
            if self.now >= self.hovered_at + PREVIEW_DELAY
                && frame.ui_tree.find_by_test_id(&preview_id).is_some()
            {
                let same = self
                    .active_preview
                    .as_ref()
                    .is_some_and(|p| p.anchor == hovered);
                if !same {
                    self.active_preview = Some(HoverPreview {
                        anchor: hovered.to_string(),
                        leave_at: None,
                    });
                    self.popovers.tooltip = None;
                    changed = true;
                }
            }
        }
        let Some(mut preview) = self.active_preview.clone() else {
            return changed;
        };
        let panel_id = format!("{}-preview", preview.anchor);
        let hit = self.pointer.and_then(|pt| frame.hit_test(pt));
        let on_anchor = self.focus.hovered_test_id.as_deref() == Some(preview.anchor.as_str());
        let on_panel = hit.is_some_and(|h| {
            frame
                .interaction
                .layers
                .iter()
                .any(|l| l.id == panel_id && l.span.contains(h.node_id))
        });
        if on_anchor || on_panel {
            if preview.leave_at.is_some() {
                preview.leave_at = None;
                self.active_preview = Some(preview);
            }
        } else if let Some(leave_at) = preview.leave_at {
            if self.now >= leave_at + PREVIEW_CLOSE_DELAY {
                self.active_preview = None;
                changed = true;
            }
        } else {
            preview.leave_at = Some(self.now);
            self.active_preview = Some(preview);
        }
        changed
    }

    fn sync_dock_hover(&mut self) -> bool {
        let current = self.focus.hovered_test_id.as_deref();
        if let Some(task_id) = current.and_then(dock_row_task_id) {
            let changed = self
                .dock_hover
                .as_ref()
                .is_none_or(|h| h.task_id != task_id || h.leave_at.is_some());
            self.dock_hover = Some(DockHover {
                task_id: task_id.to_string(),
                leave_at: None,
            });
            return changed;
        }
        if current.is_some_and(|id| id.starts_with("orbit-bot-") || id.starts_with("orbit-card-")) {
            return self.dock_hover.take().is_some();
        }
        let Some(mut hover) = self.dock_hover.clone() else {
            return false;
        };
        if let Some(leave_at) = hover.leave_at {
            if self.now >= leave_at + DOCK_HOVER_CLEAR_DELAY {
                self.dock_hover = None;
                return true;
            }
        } else {
            hover.leave_at = Some(self.now);
            self.dock_hover = Some(hover);
        }
        false
    }

    fn set_hovered(&mut self, id: Option<String>) {
        self.focus.hovered_test_id = id;
        self.hovered_at = self.now;
        self.tooltip_done = false;
        self.popovers.tooltip = None;
    }

    fn sync_layers(&mut self, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let before = self.focus.focused_test_id.clone();
        while let Some((id, _)) = self.returns.last() {
            if f.layers.iter().any(|l| l.takes_focus && l.id == *id) {
                break;
            }
            let (_, back) = self.returns.pop().expect("just looked at it");
            match back.filter(|b| f.stop(b).is_some()) {
                Some(back) => self.set_focus(frame, &back),
                None => self.focus.focused_test_id = None,
            }
        }
        self.closed.clear();
        for layer in f.layers.iter().filter(|l| l.takes_focus) {
            if self.returns.iter().any(|(id, _)| *id == layer.id) {
                continue;
            }
            self.returns
                .push((layer.id.clone(), self.focus.focused_test_id.clone()));
            let first = layer.autofocus.clone().or_else(|| {
                f.stops
                    .iter()
                    .find(|s| layer.span.contains(s.node))
                    .map(|s| s.id.clone())
            });
            match first {
                Some(id) => self.set_focus(frame, &id),
                None => self.focus.focused_test_id = None,
            }
        }
        if let (Some(layer), Some(id)) = (focus::trap(f), self.focus.focused_test_id.clone()) {
            let lost = f.stop(&id).is_none_or(|s| !focus::within(f, layer, s.node));
            if lost {
                match focus::stops(f).first() {
                    Some(stop) => {
                        let id = stop.id.clone();
                        self.set_focus(frame, &id);
                    }
                    None => self.focus.focused_test_id = None,
                }
            }
        }
        self.focus.focused_test_id != before
    }

    fn set_focus(&mut self, frame: &FrameOutput, id: &str) {
        if self.has_focus(id) {
            return;
        }
        self.leave_editor();
        self.focus.focused_test_id = Some(id.to_string());
        self.touch(id);
        let stop = frame.interaction.stop(id);
        self.text_focused = stop.is_some_and(|s| s.role == Role::TextBox);
        if self.text_focused {
            self.selection.clear();
        }
        // why: the state has to know which field is typed into, and the shell which page.
        let runs_on_focus = |s: &&FocusStop| matches!(s.role, Role::TextBox | Role::WebPage);
        self.queued
            .extend(stop.filter(runs_on_focus).and_then(|s| s.action.clone()));
    }

    /// why: the window system can take a press over, for example to move the window.
    pub fn cancel_pointer(&mut self) {
        self.cancel_drag();
        self.capture = None;
        self.pressed_test_id = None;
        self.selection.release();
    }

    fn blur_text(&mut self) -> bool {
        if !self.text_focused {
            return false;
        }
        self.leave_editor();
        self.focus.focused_test_id = None;
        self.text_focused = false;
        true
    }

    fn finish_editor_composition(&mut self) {
        let Some(id) = self.focus.focused_test_id.clone() else {
            return;
        };
        if let Some(state) = self.editors.0.get_mut(&id) {
            if state.finish_composition() {
                let text = state.output_text().to_string();
                self.queued.push(UiAction::InputChanged { id, text });
            }
        }
    }

    fn leave_editor(&mut self) {
        self.finish_editor_composition();
        let Some(id) = self.focus.focused_test_id.clone() else {
            return;
        };
        if let Some(state) = self.editors.0.get_mut(&id) {
            if state.refresh_on_blur() {
                self.wants_frame = true;
            }
        }
    }

    fn touch(&mut self, id: &str) {
        let now = self.now;
        if let Some(state) = self.editors.0.get_mut(id) {
            state.active_at = now;
            state.reveal = true;
        }
    }

    fn reveal_node(&mut self, frame: &FrameOutput, id: &str) -> bool {
        let Some(node) = frame.ui_tree.find_by_test_id(id) else {
            return false;
        };
        let mut b = node.bounds;
        let mut moved = false;
        // why: inner containers are pushed before the ones around them.
        for region in frame
            .interaction
            .scrolls
            .iter()
            .filter(|s| s.span.contains(node.id) && s.span.first != node.id.0)
        {
            const MARGIN: f32 = 6.0;
            let state = self.scroll.entry(&region.id);
            let from = state.offset();
            let x = b.x - region.bounds.x + region.offset.x;
            let y = b.y - region.bounds.y + region.offset.y;
            state.reveal_rect(
                Point::new(x - MARGIN, y - MARGIN),
                Point::new(x + b.width + MARGIN, y + b.height + MARGIN),
            );
            let to = state.offset();
            b.x -= to.x - from.x;
            b.y -= to.y - from.y;
            moved |= to != from;
        }
        moved
    }

    pub fn pending_reveal_texts(&self, region: &str) -> Option<&[String]> {
        let (id, texts) = self.reveal_text.as_ref()?;
        (id == region).then_some(texts.as_slice())
    }

    fn reveal_passage(&mut self, frame: &FrameOutput, measurer: &dyn TextMeasurer) -> bool {
        let Some((id, texts)) = self.reveal_text.take() else {
            return false;
        };
        let regions = &frame.interaction.text_regions;
        let Some(passage) = regions.iter().find(|r| r.id == id) else {
            return false;
        };
        let (from, to) = passage.commands;
        let map = SelectionMap::collect(&frame.paint_list, measurer, |i, _| {
            (from..to).contains(&i)
        });
        let tidy = |text: &str| {
            let words: Vec<&str> = text.split_whitespace().collect();
            words.join(" ").to_lowercase()
        };
        fn strip_quote(text: &str) -> &str {
            let trimmed = text.trim();
            let trimmed = trimmed
                .strip_prefix('“')
                .and_then(|rest| rest.strip_suffix('”'))
                .unwrap_or(trimmed);
            trimmed
                .trim_end_matches('…')
                .trim_end_matches("...")
                .trim()
        }
        let is_quoted_block = |text: &str| {
            let trimmed = text.trim();
            trimmed.starts_with('“') && trimmed.ends_with('”')
        };
        let needles: Vec<String> = texts
            .iter()
            .map(|text| tidy(strip_quote(text.trim().lines().next().unwrap_or_default())))
            .filter(|needle| !needle.is_empty())
            .collect();
        let matched = needles
            .iter()
            .find_map(|needle| {
                map.blocks()
                    .find(|b| !is_quoted_block(b.text) && tidy(b.text).contains(needle))
            })
            .or_else(|| {
                needles
                    .iter()
                    .find_map(|needle| map.blocks().find(|b| tidy(b.text).contains(needle)))
            });
        let Some(block) = matched else {
            return false;
        };
        let mut y = block.origin.y;
        let mut moved = false;
        let node = frame
            .interaction
            .texts
            .iter()
            .find(|t| t.key == block.key)
            .map(|t| NodeId(t.span.first))
            .unwrap_or(NodeId(passage.span.first));
        for region in frame.interaction.scrolls.iter().filter(|s| s.span.contains(node)) {
            let state = self.scroll.entry(&region.id);
            let from = state.offset();
            let middle = y - region.bounds.y + region.offset.y;
            let half = region.bounds.height / 2.0 - 1.0;
            state.reveal_rect(
                Point::new(from.x, middle - half),
                Point::new(from.x, middle + half),
            );
            y -= state.offset().y - from.y;
            moved |= state.offset() != from;
        }
        moved
    }

    pub fn handle(&mut self, event: &InputEvent, host: &mut Host<'_>) -> Response {
        self.now = host.now;
        let hovered = self.focus.hovered_test_id.clone();
        let pressed = self.pressed_test_id.clone();
        let handled = match event {
            InputEvent::PointerMove(p) => self.pointer_moved(*p, host),
            InputEvent::PointerDown {
                point,
                button,
                modifiers,
            } => {
                self.keyboard = false;
                self.pointer = Some(*point);
                self.pointer_down(*point, *button, *modifiers, host)
            }
            InputEvent::PointerUp {
                point,
                button: PointerButton::Primary,
            } => {
                self.pointer = Some(*point);
                self.pointer_up(*point, host.frame)
            }
            InputEvent::PointerUp { .. } => {
                self.pressed_test_id = None;
                false
            }
            InputEvent::Resize(_) => false,
            InputEvent::PointerLeave => {
                self.pointer = None;
                self.pressed_test_id = None;
                self.set_hovered(None);
                true
            }
            InputEvent::Scroll {
                delta_x,
                delta_y,
                precise,
                modifiers,
            } => {
                let zooming = modifiers.cmd || modifiers.ctrl;
                (zooming && self.wheel_zoomed(*delta_y, host.frame))
                    || self.pulled(*delta_x, *delta_y)
                    || self.scrolled(*delta_x, *delta_y, *precise, host.frame)
            }
            InputEvent::PanStart(point) => {
                self.pan_started(*point, host.frame);
                true
            }
            InputEvent::PanEnd { cancelled } => {
                self.pan_ended(*cancelled, host.frame);
                true
            }
            InputEvent::KeyDown { key, modifiers } => self.key_down(*key, *modifiers, host),
            InputEvent::TextInput(text) => self.text_input(text, host.frame),
            InputEvent::Ime(event) => self.ime(event, host.frame),
            InputEvent::FilesHover { point } => {
                self.drag.over = file_target(host.frame, *point)
                    .or_else(|| self.focused_file_target(host.frame));
                self.drag.over.is_some()
            }
            InputEvent::FilesDrop { point, paths } => {
                self.drag.over = None;
                let target = file_target(host.frame, *point)
                    .or_else(|| self.focused_file_target(host.frame));
                match target {
                    Some(target) => {
                        self.queued.push(UiAction::DropFiles {
                            target,
                            paths: paths.clone(),
                        });
                        true
                    }
                    None => false,
                }
            }
            InputEvent::FilesLeave => {
                self.drag.over = None;
                true
            }
            InputEvent::PageEntered { surface_id } => self.page_entered(surface_id, host.frame),
            InputEvent::PageLeft { surface_id, exit } => {
                self.page_left(surface_id, *exit, host.frame)
            }
            InputEvent::WindowFocus(active) => {
                self.window_inactive = !active;
                if !active {
                    self.leave_editor();
                    self.cancel_pointer();
                }
                true
            }
        };
        Response {
            actions: self.take_actions(),
            handled: handled || pressed != self.pressed_test_id,
            hover_changed: hovered != self.focus.hovered_test_id,
            repaint: std::mem::take(&mut self.repaint_only),
        }
    }

    pub fn edit(&mut self, command: EditCommand, host: &mut Host<'_>) -> Response {
        self.now = host.now;
        let handled = if self.is_composing() {
            true
        } else if let Some(region) = self.focused_editor(host.frame) {
            self.edit_field(command, region, host)
        } else {
            match command {
                EditCommand::Copy => self.copy_selection(host),
                EditCommand::SelectAll => self.selection.select_all(host.frame, host.measurer),
                EditCommand::Paste | EditCommand::PasteText => self.paste(command, host),
                _ => false,
            }
        };
        Response {
            actions: self.take_actions(),
            handled,
            hover_changed: false,
            repaint: false,
        }
    }

    fn run(&mut self, action: UiAction, frame: &FrameOutput) {
        match action {
            UiAction::Ui(command) => self.command(command, frame),
            other => self.queued.push(other),
        }
    }

    pub fn command(&mut self, command: UiCommand, frame: &FrameOutput) {
        match command {
            UiCommand::OpenPopover { id, anchor } => self.open_popover(id, anchor, frame),
            UiCommand::TogglePopover { id, anchor } => {
                let same_anchor = match (self.popovers.anchor(&id), &anchor) {
                    (Some(Anchor::Node(current)), AnchorTo::Node(next)) => current == next,
                    (Some(_), AnchorTo::Pointer) => true,
                    _ => false,
                };
                if same_anchor {
                    self.close_popover(&id);
                } else {
                    self.open_popover(id, anchor, frame);
                }
            }
            UiCommand::ClosePopover { id } => self.close_popover(&id),
            UiCommand::Focus { id } => {
                // why: a popover closed along with this request must not hand focus back over it.
                for (layer, back) in &mut self.returns {
                    if self.closed.contains(layer) {
                        *back = Some(id.clone());
                    }
                }
                self.set_focus(frame, &id);
                self.reveal = Some(id);
            }
            UiCommand::ScrollIntoView { id } => self.reveal = Some(id),
            UiCommand::ScrollToText { region, texts } => {
                self.reveal_text = Some((region, texts));
            }
            UiCommand::ScrollToEnd { id } => self.scroll.entry(&id).pin(),
            UiCommand::ScrollToRow { id, row } => self.scroll.entry(&id).reveal_row(row),
            UiCommand::InsertText { id, text, range } => {
                let state = self.editors.entry(&id);
                let range = range.map_or(state.selection(), |(a, b)| a..b);
                state.replace(range, &text);
                self.edited(&id);
            }
            UiCommand::DismissTrigger { id } => self.editors.entry(&id).dismiss_trigger(),
            UiCommand::ClearSelection => self.selection.clear(),
        }
    }

    fn open_popover(&mut self, id: String, anchor: AnchorTo, frame: &FrameOutput) {
        let (anchor, from) = match anchor {
            AnchorTo::Node(node) => {
                let from = frame.ui_tree.find_by_test_id(&node).map(|n| n.id);
                (Anchor::Node(node), from)
            }
            AnchorTo::Pointer => {
                let at = self.pointer.unwrap_or_default();
                (Anchor::Point(at), frame.hit_test(at).map(|h| h.node_id))
            }
        };
        let f = &frame.interaction;
        self.popovers.open.retain(|(open, _)| {
            from.is_some_and(|node| {
                f.layers
                    .iter()
                    .any(|l| l.id == *open && focus::within(f, l, node))
            })
        });
        self.fresh_popover = Some(id.clone());
        self.popovers.tooltip = None;
        self.popovers.open.push((id, anchor));
    }

    fn close_popover(&mut self, id: &str) {
        if let Some(i) = self.popovers.open.iter().position(|(o, _)| o == id) {
            let closed = self.popovers.open.drain(i..);
            self.closed.extend(closed.map(|(id, _)| id));
        }
    }

    fn edited(&mut self, id: &str) {
        self.touch(id);
        let text = self.editors.output_text(id).to_string();
        self.queued.push(UiAction::InputChanged {
            id: id.to_string(),
            text,
        });
    }

    fn pointer_moved(&mut self, p: Point, host: &mut Host<'_>) -> bool {
        self.pointer = Some(p);
        match self.capture.clone() {
            None => {
                let next = host.frame.hit_test(p).and_then(|h| h.test_id.clone());
                if next != self.focus.hovered_test_id {
                    self.set_hovered(next);
                }
                false
            }
            Some(Capture::Select {
                editor,
                clicks,
                origin,
            }) => self
                .point_in_editor(&editor, p, clicks, Some(origin), host)
                .is_some(),
            Some(Capture::Thumb {
                scroll,
                vertical,
                grab,
            }) => {
                let Some(region) = host.frame.interaction.scroll(&scroll) else {
                    return false;
                };
                let (max, b) = (region.max_offset(), region.bounds);
                let state = self.scroll.entry(&scroll);
                let mut to = state.offset();
                if vertical {
                    let len = region.thumb_v.map_or(0.0, |t| t.height);
                    to.y = (p.y - grab - b.y) / (b.height - len).max(1.0) * max.y;
                } else {
                    let len = region.thumb_h.map_or(0.0, |t| t.width);
                    to.x = (p.x - grab - b.x) / (b.width - len).max(1.0) * max.x;
                }
                state.scroll_to(to)
            }
            Some(Capture::Press {
                id: press_id,
                drag: Some((id, payload)),
                origin,
                ..
            }) => {
                if (p.x - origin.x).hypot(p.y - origin.y) < DRAG_THRESHOLD {
                    let still_over = press_id.as_deref().is_some_and(|want| {
                        press_target(host.frame, p).and_then(|h| h.test_id.as_deref()) == Some(want)
                    });
                    if !still_over {
                        self.pressed_test_id = None;
                    }
                    return false;
                }
                self.pressed_test_id = None;
                if let Some(scroll) = pan_target(&payload) {
                    let scroll = scroll.to_string();
                    let from = self.scroll.entry(&scroll).offset();
                    self.capture = Some(Capture::Pan {
                        scroll,
                        from,
                        origin,
                    });
                    return self.pan(p);
                }
                self.capture = Some(Capture::Drag);
                self.drag.current = Some(Dragging {
                    id,
                    payload,
                    origin,
                });
                self.report_drag(DragPhase::Start, p);
                self.drag_over(host.frame, p);
                true
            }
            Some(Capture::Press {
                id: None,
                action: Some(_),
                origin,
                ..
            }) if (p.x - origin.x).hypot(p.y - origin.y) >= DRAG_THRESHOLD
                && on_link(host.frame, origin) =>
            {
                // why: a drag that starts on a link must not open it.
                self.capture = None;
                self.pressed_test_id = None;
                false
            }
            Some(Capture::Press { id, .. }) => {
                let still_over = id.as_deref().is_some_and(|want| {
                    press_target(host.frame, p).and_then(|h| h.test_id.as_deref()) == Some(want)
                });
                if !still_over {
                    self.pressed_test_id = None;
                }
                false
            }
            Some(Capture::Pan { .. }) => self.pan(p),
            Some(Capture::Text) => {
                self.selection
                    .drag(p, host.frame, host.measurer, &self.scroll);
                self.repaint_only = true;
                true
            }
            Some(Capture::Drag) => {
                self.report_drag(DragPhase::Move, p);
                self.drag_over(host.frame, p);
                true
            }
        }
    }

    fn pan(&mut self, p: Point) -> bool {
        let Some(Capture::Pan {
            scroll,
            from,
            origin,
        }) = &self.capture
        else {
            return false;
        };
        let to = Point::new(from.x - (p.x - origin.x), from.y - (p.y - origin.y));
        self.scroll.entry(scroll).scroll_to(to)
    }

    fn report_drag(&mut self, phase: DragPhase, p: Point) {
        if let Some(d) = &self.drag.current {
            self.queued.push(UiAction::Drag(DragEvent {
                id: d.id.clone(),
                phase,
                x: p.x.round() as i32,
                y: p.y.round() as i32,
                dx: (p.x - d.origin.x).round() as i32,
                dy: (p.y - d.origin.y).round() as i32,
            }));
        }
    }

    fn drag_over(&mut self, frame: &FrameOutput, p: Point) {
        self.drag.over = self.drag.payload().and_then(|payload| {
            let hit = frame.hit_test(p)?;
            frame
                .interaction
                .gesture_at(hit, |g| {
                    g.accepts.as_ref().is_some_and(|a| payload.starts_with(a))
                })
                .map(|g| g.id.clone())
        });
    }

    fn cancel_drag(&mut self) -> bool {
        if self.drag.current.is_none() {
            return false;
        }
        self.report_drag(DragPhase::Cancel, self.pointer.unwrap_or_default());
        self.drag = DragState::default();
        self.capture = None;
        true
    }

    fn point_in_editor(
        &mut self,
        id: &str,
        p: Point,
        clicks: u32,
        from: Option<Range<usize>>,
        host: &Host<'_>,
    ) -> Option<Range<usize>> {
        let region = host.frame.interaction.editor(id)?;
        self.touch(id);
        let state = self.editors.entry(id);
        let text = state.text().to_string();
        Some(state.point(
            p,
            clicks,
            from,
            &Geometry::new(&text, region, host.measurer),
        ))
    }

    /// why: a popover's own button is left alone, because that button toggles it.
    fn dismiss_outside(&mut self, hit: Option<&HitRegion>, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let mut closed = false;
        for layer in f.layers.iter().rev() {
            if layer.kind != LayerKind::Popover {
                continue;
            }
            let inside = hit.is_some_and(|h| focus::within(f, layer, h.node_id));
            let on_anchor = match &layer.anchor {
                Some(Anchor::Node(id)) => hit.is_some_and(|h| {
                    frame.ui_tree.find_by_test_id(id).is_some_and(|n| {
                        h.node_id.0 >= n.id.0 && h.node_id.0 <= last_descendant(frame, n.id)
                    })
                }),
                _ => false,
            };
            if inside || on_anchor {
                break;
            }
            if let Some(action) = layer.dismiss.clone() {
                // why: the press decides where focus goes next, so it must not be returned.
                if layer.takes_focus {
                    self.returns.retain(|(id, _)| *id != layer.id);
                    if self
                        .focus
                        .focused_test_id
                        .as_deref()
                        .and_then(|id| f.stop(id))
                        .is_some_and(|s| focus::within(f, layer, s.node))
                    {
                        self.leave_editor();
                        self.focus.focused_test_id = None;
                        self.text_focused = false;
                    }
                }
                self.run(action, frame);
                closed = true;
            }
        }
        closed
    }

    fn pointer_down(
        &mut self,
        p: Point,
        button: PointerButton,
        modifiers: Modifiers,
        host: &mut Host<'_>,
    ) -> bool {
        self.pressed_test_id = None;
        let frame = host.frame;
        let hit = press_target(frame, p);
        self.popovers.tooltip = None;
        self.tooltip_done = true;
        if let Some(preview) = &self.active_preview {
            let panel_id = format!("{}-preview", preview.anchor);
            let inside = hit.is_some_and(|h| {
                frame
                    .interaction
                    .layers
                    .iter()
                    .any(|l| l.id == panel_id && l.span.contains(h.node_id))
            });
            if !inside {
                self.active_preview = None;
            }
        }
        let dismissed = self.dismiss_outside(hit, frame);

        if button == PointerButton::Secondary {
            let action = hit
                .and_then(|h| frame.interaction.gesture_at(h, |g| g.on_context.is_some()))
                .and_then(|g| g.gestures.on_context.clone());
            let found = action.is_some();
            if let Some(action) = action {
                self.run(action, frame);
            } else if let Some(id) = hit
                .filter(|h| h.focusable)
                .and_then(|h| h.test_id.as_deref())
            {
                self.aim_at_text(id, p, host);
            }
            return found || dismissed;
        }

        let target = hit.and_then(|h| h.test_id.clone());
        let previous = self.last_click.take().filter(|c| {
            self.now - c.at <= DOUBLE_CLICK_SECS
                && (p.x - c.point.x).hypot(p.y - c.point.y) <= DOUBLE_CLICK_DISTANCE
        });
        let count = previous.as_ref().map_or(1, |c| c.count + 1);
        let moved_under_the_pointer = previous.is_some_and(|c| c.target != target);
        self.last_click = Some(Click {
            at: self.now,
            point: p,
            count,
            target,
        });
        let guard = hit.and_then(|h| {
            let guards = &frame.interaction.press_guards;
            guards.iter().find(|g| g.span.contains(h.node_id))
        });
        if guard.is_some_and(|g| moved_under_the_pointer || self.settles(&g.id, self.now)) {
            return true;
        }

        let in_overlay = hit.is_some_and(|h| {
            let f = &frame.interaction;
            f.layers
                .iter()
                .any(|l| l.kind != LayerKind::Modal && focus::within(f, l, h.node_id))
        });
        let in_passive_overlay = hit.is_some_and(|h| {
            let f = &frame.interaction;
            f.layers.iter().any(|l| {
                !l.takes_focus && l.kind != LayerKind::Modal && focus::within(f, l, h.node_id)
            })
        });
        let Some(hit) = hit else {
            self.selection.clear();
            let blurred = self.blur_text();
            return dismissed || blurred;
        };
        if let Some(capture) = grab_thumb(frame, hit, p) {
            self.capture = Some(capture);
            return true;
        }

        let gestures =
            |wants: fn(&roger_core::Gestures) -> bool| frame.interaction.gesture_at(hit, wants);
        let double = gestures(|g| g.on_double_click.is_some())
            .and_then(|g| g.gestures.on_double_click.clone())
            .filter(|_| count == 2);

        let took_focus = if let Some(id) = hit.test_id.as_deref().filter(|_| hit.focusable) {
            let was_focused = self.has_focus(id);
            self.set_focus(frame, id);
            if let Some(region) = frame.interaction.editor(id) {
                self.selection.clear();
                self.finish_editor_composition();
                if modifiers.cmd && count == 1 && !region.cmd_actions.is_empty() {
                    let text = self.editors.entry(id).text().to_string();
                    let (offset, _) = Geometry::new(&text, region, host.measurer).offset_at(p);
                    if let Some(found) = region
                        .cmd_actions
                        .iter()
                        .find(|a| a.start <= offset && offset < a.end)
                    {
                        self.run(found.action.clone(), frame);
                        return true;
                    }
                }
                let from = (modifiers.shift && was_focused).then(|| {
                    let s = self.editors.entry(id);
                    let selection = s.selection();
                    let fixed = if s.caret() == selection.end {
                        selection.start
                    } else {
                        selection.end
                    };
                    fixed..fixed
                });
                if let Some(origin) = self.point_in_editor(id, p, count, from, host) {
                    self.capture = Some(Capture::Select {
                        editor: id.to_string(),
                        clicks: count,
                        origin,
                    });
                }
                return true;
            }
            true
        } else {
            false
        };

        let cmd_clicked = modifiers
            .cmd
            .then(|| {
                hit.cmd_action.clone().or_else(|| {
                    gestures(|g| g.on_cmd_click.is_some())
                        .and_then(|g| g.gestures.on_cmd_click.clone())
                })
            })
            .flatten();
        let shifted = modifiers
            .shift
            .then(|| gestures(|g| g.on_shift_click.is_some()))
            .flatten()
            .and_then(|g| g.gestures.on_shift_click.clone());
        let drag = gestures(|g| g.drag.is_some())
            .map(|g| (g.id.clone(), g.gestures.drag.clone().unwrap_or_default()))
            .filter(|(_, payload)| {
                pan_target(payload).is_none_or(|scroll| {
                    let overflows = frame.interaction.scroll(scroll).is_some_and(|region| {
                        let max = region.max_offset();
                        max.x > 0.0 || max.y > 0.0
                    });
                    hit.action.is_none() && overflows
                })
            });
        let wanted = hit.action.is_some()
            || cmd_clicked.is_some()
            || hit.focusable
            || drag.is_some()
            || double.is_some();
        if !wanted
            && self
                .selection
                .press(p, hit, count, modifiers.shift, frame, host.measurer)
        {
            self.blur_text();
            self.capture = Some(Capture::Text);
            return true;
        }
        // why: a selection's own toolbar and menus must be able to act on it.
        if !in_overlay {
            self.selection.clear();
        }
        let focuses_current = matches!(
            hit.action.as_ref(),
            Some(UiAction::Ui(UiCommand::Focus { id })) if self.has_focus(id)
        ) || matches!(hit.action.as_ref(), Some(UiAction::FocusInput(_)));
        let blurred = !took_focus && !in_passive_overlay && !focuses_current && self.blur_text();
        self.pressed_test_id = hit.test_id.clone();
        self.capture = Some(Capture::Press {
            id: hit.test_id.clone(),
            action: cmd_clicked.or(shifted).or_else(|| hit.action.clone()),
            origin: p,
            drag,
            double,
        });
        wanted || dismissed || blurred
    }

    /// why: a context menu acts on the selection, so that has to be what is under the pointer.
    fn aim_at_text(&mut self, id: &str, p: Point, host: &Host<'_>) {
        if host.frame.interaction.editor(id).is_none() {
            return;
        }
        self.set_focus(host.frame, id);
        let selection = self.editors.entry(id).selection();
        self.point_in_editor(id, p, 1, None, host);
        let state = self.editors.entry(id);
        if selection.contains(&state.caret()) {
            state.select(selection.start, selection.end);
        }
    }

    fn pointer_up(&mut self, p: Point, frame: &FrameOutput) -> bool {
        self.pressed_test_id = None;
        match self.capture.take() {
            None => false,
            Some(Capture::Select { .. } | Capture::Thumb { .. } | Capture::Pan { .. }) => true,
            Some(Capture::Text) => {
                self.selection.release();
                true
            }
            Some(Capture::Drag) => {
                self.drag_over(frame, p);
                self.report_drag(DragPhase::End, p);
                let drag = std::mem::take(&mut self.drag);
                if let (Some(d), Some(target)) = (drag.current, drag.over) {
                    self.queued.push(UiAction::Drop {
                        target,
                        payload: d.payload,
                    });
                }
                true
            }
            Some(Capture::Press {
                id, action, double, ..
            }) => {
                // why: content can move between press and release, so compare identity, not
                // position in the tree.
                let same = press_target(frame, p).is_some_and(|h| match &id {
                    Some(id) => h.test_id.as_ref() == Some(id),
                    None => {
                        h.test_id.is_none()
                            && (h.action == action
                                || h.cmd_action == action
                                || frame
                                    .interaction
                                    .gesture_at(h, |g| g.on_cmd_click.is_some())
                                    .and_then(|g| g.gestures.on_cmd_click.as_ref())
                                    == action.as_ref()
                                || frame
                                    .interaction
                                    .gesture_at(h, |g| g.on_shift_click.is_some())
                                    .and_then(|g| g.gestures.on_shift_click.as_ref())
                                    == action.as_ref())
                    }
                });
                if !same {
                    return true;
                }
                let is_text = id
                    .as_deref()
                    .and_then(|id| frame.interaction.stop(id))
                    .is_some_and(|s| s.role == Role::TextBox);
                let ran = action.is_some() || double.is_some();
                if let Some(action) = action.filter(|_| !is_text) {
                    self.activate(action, id.as_deref(), frame);
                }
                if let Some(double) = double {
                    self.run(double, frame);
                }
                ran
            }
        }
    }

    fn activate(&mut self, action: UiAction, id: Option<&str>, frame: &FrameOutput) {
        let node = id.and_then(|id| frame.ui_tree.find_by_test_id(id));
        if let Some(item) = node.filter(|n| n.role == Role::MenuItem) {
            let f = &frame.interaction;
            let root = self.popovers.open.iter().find(|(open, _)| {
                f.layers
                    .iter()
                    .any(|l| l.id == *open && focus::within(f, l, item.id))
            });
            let opens_submenu = matches!(
                action,
                UiAction::Ui(UiCommand::OpenPopover { .. } | UiCommand::TogglePopover { .. })
            );
            if let Some((root, _)) = root.cloned().filter(|_| !opens_submenu) {
                self.close_popover(&root);
            }
        }
        self.run(action, frame);
    }

    fn wheel_zoomed(&mut self, dy: f32, frame: &FrameOutput) -> bool {
        let Some(pointer) = self.pointer else {
            return false;
        };
        let zoomable = frame
            .hit_test(pointer)
            .and_then(|hit| frame.interaction.gesture_at(hit, |g| g.zooms))
            .and_then(|region| {
                let regions = &frame.hit_regions;
                regions
                    .iter()
                    .find(|r| r.test_id.as_deref() == Some(&region.id))
            });
        let Some(zoomable) = zoomable else {
            return false;
        };
        let center = zoomable.bounds.center();
        self.queued.push(UiAction::WheelZoom {
            factor: (-dy * WHEEL_ZOOM_RATE).exp(),
            from_center: Point::new(pointer.x - center.x, pointer.y - center.y),
        });
        true
    }

    fn pan_started(&mut self, point: Point, frame: &FrameOutput) {
        self.pull = frame.hit_test(point).and_then(|hit| {
            let region = frame
                .interaction
                .scrolls
                .iter()
                .find(|region| region.span.contains(hit.node_id))?;
            (region.on_pull.is_some() && region.offset.y <= 0.0).then(|| Pull {
                scroll: region.id.clone(),
                distance: 0.0,
            })
        });
    }

    fn pulled(&mut self, dx: f32, dy: f32) -> bool {
        let Some(pull) = self.pull.as_mut() else {
            return false;
        };
        if pull.distance == 0.0 && (dy >= 0.0 || dx.abs() > dy.abs()) {
            self.pull = None;
            return false;
        }
        pull.distance = (pull.distance - dy).max(0.0);
        true
    }

    fn pan_ended(&mut self, cancelled: bool, frame: &FrameOutput) {
        let Some(pull) = self.pull.take() else {
            return;
        };
        if cancelled || pull.distance < PULL_THRESHOLD {
            return;
        }
        let action = frame
            .interaction
            .scroll(&pull.scroll)
            .and_then(|region| region.on_pull.clone());
        self.queued.extend(action);
    }

    fn scrolled(&mut self, dx: f32, dy: f32, precise: bool, frame: &FrameOutput) -> bool {
        let Some(hit) = self.pointer.and_then(|p| frame.hit_test(p)) else {
            return false;
        };
        let latched = self
            .wheel
            .take()
            .filter(|(at, _)| self.now - at < WHEEL_LATCH_SECS)
            .map(|(_, id)| id);
        // why: a gesture and its momentum stay with the container they started in, so reaching
        // the end of a list doesn't suddenly move the page behind it.
        let target = match latched {
            Some(id) => Some(id),
            None => {
                if let Some(editor) = hit
                    .test_id
                    .as_deref()
                    .and_then(|id| frame.interaction.editor(id))
                    .filter(|e| e.content.height > e.viewport.height + 0.5)
                {
                    Some(editor.id.clone())
                } else {
                    let around = || {
                        frame
                            .interaction
                            .scrolls
                            .iter()
                            .filter(|s| s.span.contains(hit.node_id))
                    };
                    around()
                        .find(|s| self.scroll.get(&s.id).is_some_and(|s| s.can_scroll(dx, dy)))
                        .or_else(|| around().next())
                        .map(|s| s.id.clone())
                }
            }
        };
        let Some(id) = target else {
            return false;
        };
        self.wheel = Some((self.now, id.clone()));
        if let Some(editor) = frame.interaction.editor(&id) {
            let state = self.editors.entry(&id);
            state.scroll.y = (state.scroll.y + dy).clamp(
                0.0,
                (editor.content.height - editor.viewport.height).max(0.0),
            );
            state.reveal = false;
            return true;
        }
        let sideways = dx == 0.0
            && frame
                .interaction
                .scroll(&id)
                .is_some_and(|region| region.axis == ScrollAxis::Horizontal);
        let (dx, dy) = if sideways { (dy, 0.0) } else { (dx, dy) };
        let smooth = !precise && !self.motion.reduced;
        let state = self.scroll.entry(&id);
        if smooth {
            state.glide_by(dx, dy);
        } else {
            state.scroll_by(dx, dy);
        }
        true
    }

    fn key_down(&mut self, key: KeyCode, m: Modifiers, host: &mut Host<'_>) -> bool {
        let frame = host.frame;
        if self.is_composing() {
            return true;
        }
        if matches!(key, KeyCode::Enter | KeyCode::Char(' ')) && self.focus_settles(frame) {
            return true;
        }
        if key == KeyCode::Escape && self.cancel_drag() {
            return true;
        }
        if key != KeyCode::Tab {
            if let Some(id) = self.capturing(frame) {
                self.queued.push(UiAction::KeyCaptured {
                    id,
                    key,
                    modifiers: m,
                });
                return true;
            }
        }
        if key == KeyCode::Escape && self.popovers.open.is_empty() && self.selection.has_text() {
            let dragging = matches!(self.capture, Some(Capture::Text));
            let seen = dragging || self.selection.shown().is_some();
            self.selection.clear();
            if dragging {
                self.capture = None;
            }
            if seen {
                return true;
            }
        }
        if self.completion_key(key, m, frame) {
            return true;
        }
        if key == KeyCode::Escape {
            if self.active_preview.take().is_some() {
                self.tooltip_done = true;
                return true;
            }
            return self.escape(frame);
        }
        if key == KeyCode::Tab && !m.cmd && !m.ctrl && !m.alt {
            self.tab(!m.shift, frame);
            return true;
        }
        if let Some(region) = self.focused_editor(frame) {
            return match command_for_key(key, m, region) {
                Some(command) => self.edit_field(command, region, host),
                None => false,
            };
        }
        if m == (Modifiers { cmd: true, ..Modifiers::default() }) {
            match key {
                KeyCode::Char('v' | 'V') => return self.paste(EditCommand::Paste, host),
                KeyCode::Char('c' | 'C') if self.copy_selection(host) => return true,
                KeyCode::Char('a' | 'A')
                    if self.selection.select_all(host.frame, host.measurer) =>
                {
                    return true
                }
                _ => {}
            }
        }
        let trapped = focus::trap(&frame.interaction).is_some() && !self.text_focused;
        self.stop_key(key, m, frame) || (trapped && !m.cmd && !matches!(key, KeyCode::Char(_)))
    }

    fn focus_settles(&self, frame: &FrameOutput) -> bool {
        let focused = self.focus.focused_test_id.as_deref();
        let Some(stop) = focused.and_then(|id| frame.interaction.stop(id)) else {
            return false;
        };
        let guards = &frame.interaction.press_guards;
        guards
            .iter()
            .any(|g| g.span.contains(stop.node) && self.settles(&g.id, self.now))
    }

    fn capturing(&self, frame: &FrameOutput) -> Option<String> {
        let focused = self.focus.focused_test_id.as_deref()?;
        let captures = &frame.interaction.key_captures;
        captures.iter().find(|id| *id == focused).cloned()
    }

    fn tab(&mut self, forward: bool, frame: &FrameOutput) {
        self.keyboard = true;
        let stops = focus::stops(&frame.interaction);
        let next = focus::step(&stops, self.focus.focused_test_id.as_deref(), forward)
            .map(|s| s.id.clone());
        if let Some(id) = next {
            self.set_focus(frame, &id);
            if self.editors.get(&id).is_some_and(|e| {
                frame.interaction.editor(&id).is_some_and(|r| !r.multiline) && !e.text().is_empty()
            }) {
                self.editors.entry(&id).select_all();
            }
            self.reveal = Some(id);
        }
    }

    pub fn focused_page<'f>(&self, frame: &'f FrameOutput) -> Option<&'f str> {
        page_of(frame.interaction.stop(self.focus.focused_test_id.as_deref()?)?)
    }

    fn page_entered(&mut self, surface: &str, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let Some(stop) = f.stops.iter().find(|s| page_of(s) == Some(surface)) else {
            return false;
        };
        // why: the click that entered the page never reached the canvas.
        let hit = frame.hit_regions.iter().find(|h| h.node_id == stop.node);
        self.dismiss_outside(hit, frame);
        if !self.has_focus(&stop.id) {
            self.keyboard = false;
            self.set_focus(frame, &stop.id);
        }
        true
    }

    fn page_left(&mut self, surface: &str, exit: PageExit, frame: &FrameOutput) -> bool {
        // why: focus has already moved on when the application took the keyboard back.
        if self.focused_page(frame) != Some(surface) {
            return false;
        }
        match exit {
            PageExit::Next => self.tab(true, frame),
            PageExit::Previous => self.tab(false, frame),
            PageExit::Escape => self.keyboard = true,
            PageExit::Other => return false,
        }
        true
    }

    fn escape(&mut self, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let trap = focus::trap(f);
        match f.escapes.last() {
            Some(stop) if trap.is_none_or(|t| focus::within(f, t, stop.node)) => {
                self.keyboard = true;
                self.run(stop.action.clone(), frame);
                true
            }
            _ => trap.is_some(),
        }
    }

    fn completion_key(&mut self, key: KeyCode, m: Modifiers, frame: &FrameOutput) -> bool {
        if m != Modifiers::default() || self.focused_editor(frame).is_none() {
            return false;
        }
        let list = completion_list(frame);
        if list.is_empty() {
            return false;
        }
        let at = self
            .popovers
            .highlighted
            .as_deref()
            .and_then(|h| list.iter().position(|s| *s == h))
            .unwrap_or(0);
        match key {
            KeyCode::Down | KeyCode::Up => {
                let n = list.len();
                let next = if key == KeyCode::Down {
                    at + 1
                } else {
                    at + n - 1
                } % n;
                self.popovers.highlighted = Some(list[next].to_string());
                self.reveal = self.popovers.highlighted.clone();
                true
            }
            KeyCode::Enter | KeyCode::Tab => {
                if let Some(action) = frame
                    .interaction
                    .stop(list[at])
                    .and_then(|s| s.action.clone())
                {
                    self.run(action, frame);
                }
                true
            }
            _ => false,
        }
    }

    fn stop_key(&mut self, key: KeyCode, m: Modifiers, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let Some(stop) = self
            .focus
            .focused_test_id
            .as_deref()
            .and_then(|id| f.stop(id))
        else {
            return false;
        };
        if stop.role == Role::TextBox || m.cmd || m.ctrl || m.alt {
            return false;
        }
        if matches!(key, KeyCode::Enter | KeyCode::Char(' ')) {
            self.keyboard = true;
            if let Some(action) = stop.action.clone() {
                self.activate(action, Some(&stop.id), frame);
            }
            return true;
        }
        if let Some(group) = f.groups.iter().find(|g| g.span.contains(stop.node)) {
            let members: Vec<_> = f
                .stops
                .iter()
                .filter(|s| group.span.contains(s.node))
                .collect();
            let next = match (key, group.horizontal) {
                (KeyCode::Right, true) | (KeyCode::Down, false) => {
                    focus::step(&members, Some(&stop.id), true)
                }
                (KeyCode::Left, true) | (KeyCode::Up, false) => {
                    focus::step(&members, Some(&stop.id), false)
                }
                (KeyCode::Home, _) => members.first().copied(),
                (KeyCode::End, _) => members.last().copied(),
                _ => None,
            };
            if let Some(next) = next {
                self.keyboard = true;
                self.set_focus(frame, &next.id);
                self.reveal = Some(next.id.clone());
                return true;
            }
        }
        let Some(region) = f.scrolls.iter().find(|s| s.span.contains(stop.node)) else {
            return false;
        };
        let page = region.bounds.height * 0.9;
        let dy = match key {
            KeyCode::PageDown => page,
            KeyCode::PageUp => -page,
            KeyCode::Home => -region.content.height,
            KeyCode::End => region.content.height,
            _ => return false,
        };
        self.scroll.entry(&region.id).scroll_by(0.0, dy);
        true
    }

    fn edit_field(
        &mut self,
        command: EditCommand,
        region: &EditorRegion,
        host: &mut Host<'_>,
    ) -> bool {
        let id = region.id.as_str();
        self.keyboard = true;
        self.touch(id);
        let state = self.editors.entry(id);
        let text = state.text().to_string();
        let before_output = state.output_text().to_string();
        let geo = Geometry::new(&text, region, host.measurer);
        match command {
            EditCommand::Move { motion, extend } => state.move_caret(motion, extend, &geo),
            EditCommand::Delete(motion) => state.delete(motion, &geo),
            EditCommand::DeleteSelection => state.insert(""),
            EditCommand::Newline => state.insert_newline(),
            EditCommand::Submit => self.queued.extend(region.on_submit.clone()),
            EditCommand::SelectAll => state.select_all(),
            EditCommand::Copy | EditCommand::Cut if region.masked => {}
            EditCommand::Copy | EditCommand::Cut => {
                if !state.selection().is_empty() {
                    host.clipboard.write_text(state.selected_text());
                    if command == EditCommand::Cut {
                        state.insert("");
                    }
                }
            }
            EditCommand::Paste | EditCommand::PasteText => return self.paste(command, host),
            EditCommand::Undo => {
                state.undo();
            }
            EditCommand::Redo => {
                state.redo();
            }
            EditCommand::ToggleStyle(style) => {
                state.toggle_style(style);
            }
            EditCommand::Kill => state.kill_to_paragraph_end(),
            EditCommand::Yank => state.yank(),
            EditCommand::Transpose => state.transpose(),
        }
        if self.editors.output_text(id) != before_output {
            self.edited(id);
        }
        true
    }

    fn copy_selection(&mut self, host: &mut Host<'_>) -> bool {
        let text = self.selection.text();
        if let Some(text) = &text {
            host.clipboard.write_text(text);
        }
        text.is_some()
    }

    fn paste(&mut self, command: EditCommand, host: &mut Host<'_>) -> bool {
        let frame = host.frame;
        let f = &frame.interaction;
        if let Some(target) = self
            .focused_file_target(frame)
            .filter(|_| command == EditCommand::Paste)
        {
            let paths = host.clipboard.read_files();
            if !paths.is_empty() {
                self.queued.push(UiAction::DropFiles { target, paths });
                return true;
            }
        }
        let is_plain_box = self
            .focus
            .focused_test_id
            .as_deref()
            .and_then(|id| f.stop(id))
            .is_some_and(|s| s.role == Role::TextBox && f.editor(&s.id).is_none());
        if is_plain_box {
            return false;
        }
        let Some(id) = self.typing_target(frame) else {
            return focus::trap(f).is_some();
        };
        if let Some(text) = host.clipboard.read_text().filter(|text| !text.is_empty()) {
            let multiline = f.editor(&id).is_some_and(|e| e.multiline);
            self.editors.entry(&id).insert(&clean(&text, multiline));
            self.edited(&id);
        }
        true
    }

    fn focused_file_target(&self, frame: &FrameOutput) -> Option<String> {
        let f = &frame.interaction;
        let node = match self.focus.focused_test_id.as_deref() {
            Some(id) if f.stop(id).is_some_and(|s| s.role == Role::TextBox) => f.stop(id)?.node,
            _ => self.catch_all(frame)?.node,
        };
        f.gestures
            .iter()
            .rev()
            .find(|g| g.span.contains(node) && g.gestures.accepts_files)
            .map(|g| g.id.clone())
    }

    fn catch_all<'f>(&self, frame: &'f FrameOutput) -> Option<&'f EditorRegion> {
        let f = &frame.interaction;
        let trap = focus::trap(f);
        f.editors
            .iter()
            .find(|e| e.catch_all && trap.is_none_or(|t| focus::within(f, t, e.node)))
    }

    fn typing_target(&mut self, frame: &FrameOutput) -> Option<String> {
        if let Some(region) = self.focused_editor(frame) {
            return Some(region.id.clone());
        }
        let id = self.catch_all(frame)?.id.clone();
        self.set_focus(frame, &id);
        Some(id)
    }

    fn text_input(&mut self, text: &str, frame: &FrameOutput) -> bool {
        let f = &frame.interaction;
        let focused = self
            .focus
            .focused_test_id
            .as_deref()
            .and_then(|id| f.stop(id));
        if let Some(stop) = focused.filter(|s| s.role == Role::MenuItem) {
            let members = focus::stops(f);
            let at = members.iter().position(|s| s.id == stop.id).unwrap_or(0);
            let wanted = text.to_lowercase();
            let next = (1..=members.len())
                .map(|i| members[(at + i) % members.len()])
                .find(|s| {
                    frame
                        .ui_tree
                        .get(s.node)
                        .is_some_and(|n| n.label.to_lowercase().starts_with(&wanted))
                })
                .map(|s| s.id.clone());
            if let Some(id) = next {
                self.set_focus(frame, &id);
                self.reveal = Some(id);
            }
            return true;
        }
        if focused.is_some_and(|s| s.role == Role::TextBox && f.editor(&s.id).is_none()) {
            return false;
        }
        let Some(id) = self.typing_target(frame) else {
            return focus::trap(f).is_some();
        };
        let multiline = f.editor(&id).is_some_and(|e| e.multiline);
        self.editors.entry(&id).type_text(&clean(text, multiline));
        self.edited(&id);
        true
    }

    fn ime(&mut self, event: &ImeEvent, frame: &FrameOutput) -> bool {
        let Some(region) = self.focused_editor(frame) else {
            return false;
        };
        let id = region.id.clone();
        self.touch(&id);
        let state = self.editors.entry(&id);
        let before = state.text().to_string();
        match event {
            ImeEvent::Preedit { text, cursor } => state.set_preedit(text.clone(), *cursor),
            ImeEvent::Commit(text) => state.commit_ime(text),
        }
        if self.editors.text(&id) != before {
            self.edited(&id);
        }
        true
    }

    pub fn press(&mut self, id: &str, frame: &FrameOutput) {
        let Some(stop) = frame.interaction.stop(id) else {
            if let Some(action) = frame.action_for_test_id(id).cloned() {
                self.activate(action, Some(id), frame);
            }
            return;
        };
        self.set_focus(frame, id);
        if stop.role != Role::TextBox {
            if let Some(action) = stop.action.clone() {
                self.activate(action, Some(id), frame);
            }
        }
    }

    pub fn select_text(&mut self, id: &str, anchor: usize, head: usize, frame: &FrameOutput) {
        self.set_focus(frame, id);
        self.editors.entry(id).select(anchor, head);
    }
}

fn selection_color(tokens: &ResolvedTokens) -> Color {
    tokens.accent_color.with_alpha(0.32)
}

fn clean(text: &str, multiline: bool) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if multiline {
        text
    } else {
        text.replace('\n', " ")
    }
}

fn page_of(stop: &FocusStop) -> Option<&str> {
    match &stop.action {
        Some(UiAction::Native(NativeAction::EnterPage { surface_id })) => Some(surface_id),
        _ => None,
    }
}

fn file_target(frame: &FrameOutput, p: Point) -> Option<String> {
    let hit = frame.hit_test(p)?;
    frame
        .interaction
        .gesture_at(hit, |g| g.accepts_files)
        .map(|g| g.id.clone())
}

fn grab_thumb(frame: &FrameOutput, hit: &HitRegion, p: Point) -> Option<Capture> {
    // why: the reach eases a grab on blank space. Over a control it would take the control's click.
    let reach: f32 = if hit.action.is_some() { 0.0 } else { 3.0 };
    frame
        .interaction
        .scrolls
        .iter()
        .rev() // why: an outer container's bar is painted over the inner one's
        .filter(|s| s.span.contains(hit.node_id))
        .find_map(|s| {
            let on = |t: roger_core::Rect| {
                p.x >= t.x - reach && p.x <= t.right() + reach && p.y >= t.y && p.y <= t.bottom()
            };
            if let Some(t) = s.thumb_v.filter(|&t| on(t)) {
                return Some(Capture::Thumb {
                    scroll: s.id.clone(),
                    vertical: true,
                    grab: p.y - t.y,
                });
            }
            s.thumb_h.filter(|&t| on(t)).map(|t| Capture::Thumb {
                scroll: s.id.clone(),
                vertical: false,
                grab: p.x - t.x,
            })
        })
}

fn completion_list(frame: &FrameOutput) -> Vec<&str> {
    let f = &frame.interaction;
    let layer = f
        .layers
        .iter()
        .rev()
        .find(|l| l.kind == LayerKind::Popover)
        .filter(|l| !l.takes_focus);
    match layer {
        Some(layer) => f
            .stops
            .iter()
            .filter(|s| layer.span.contains(s.node))
            .map(|s| s.id.as_str())
            .collect(),
        None => Vec::new(),
    }
}

fn last_descendant(frame: &FrameOutput, id: NodeId) -> u64 {
    let mut last = id;
    while let Some(child) = frame.ui_tree.get(last).and_then(|n| n.children.last()) {
        last = *child;
    }
    last.0
}

fn dock_row_task_id(id: &str) -> Option<&str> {
    for prefix in [
        "task-row-",
        "task-start-",
        "task-resume-",
        "task-end-",
        "task-cancel-merge-",
        "task-merge-",
        "blocked-why-",
        "blocked-start-",
        "task-dismiss-",
        "task-show-",
        "task-fold-",
    ] {
        if let Some(rest) = id.strip_prefix(prefix) {
            return Some(rest);
        }
    }
    None
}

pub fn cursor_at(frame: &FrameOutput, p: Point) -> CursorKind {
    frame.hit_test(p).map(|h| h.cursor).unwrap_or_default()
}

#[cfg(test)]
#[path = "interaction_tests.rs"]
mod tests;
