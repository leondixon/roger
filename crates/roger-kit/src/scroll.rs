use crate::Interaction;
use roger_core::{
    CursorKind, Point, ResolvedTokens, Role, RowWindow, ScrollAxis, ScrollRegion, Size, ThemeMode, UiAction,
};
use roger_layout::{Element, LayoutStyle, ScrollSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const THUMB_FADE_SECS: f32 = 0.25;
const PIN_THRESHOLD: f32 = 8.0;
const JUMP_THRESHOLD: f32 = 120.0;
const TOP_OVERSCAN: f32 = 120.0;
const BOTTOM_OVERSCAN: f32 = 200.0;
/// why: stands in until the first layout reports the viewport height.
const FIRST_VIEWPORT: f32 = 1000.0;
const GLIDE_RATE: f32 = 18.0;

/// why: a Fenwick tree, so a changed height costs `O(log n)` in row 10 and row 10,000 alike.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct RowHeights {
    estimate: f32,
    heights: Vec<f32>,
    sums: Vec<f64>,
}

impl RowHeights {
    fn resize(&mut self, count: usize, estimate: f32) {
        if self.estimate == estimate && self.heights.len() == count {
            return;
        }
        if self.estimate != estimate {
            self.heights.clear();
            self.estimate = estimate;
        }
        self.heights.resize(count, estimate);
        self.sums = self.heights.iter().map(|&h| f64::from(h)).collect();
        for i in 0..count {
            let parent = i | (i + 1);
            if parent < count {
                self.sums[parent] += self.sums[i];
            }
        }
    }

    fn set(&mut self, row: usize, height: f32) -> bool {
        let delta = f64::from(height) - f64::from(self.heights[row]);
        if delta.abs() < 0.01 {
            return false;
        }
        self.heights[row] = height;
        let mut i = row;
        while i < self.sums.len() {
            self.sums[i] += delta;
            i |= i + 1;
        }
        true
    }

    fn top(&self, row: usize) -> f32 {
        let known = row.min(self.sums.len());
        let mut sum = 0.0;
        let mut i = known;
        while i > 0 {
            sum += self.sums[i - 1];
            i &= i - 1;
        }
        sum as f32 + (row - known) as f32 * self.estimate
    }

    fn row_at(&self, y: f32) -> usize {
        let (mut lo, mut hi) = (0, self.heights.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.top(mid + 1) <= y {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrollState {
    offset: Point,
    viewport: Size,
    content: Size,
    pinned: bool,
    sticks: bool,
    pin_key: Option<String>,
    #[serde(default)]
    scope_key: Option<String>,
    #[serde(default)]
    left_at: HashMap<String, Point>,
    glide: Option<Point>,
    #[serde(skip)]
    followed: Option<String>,
    #[serde(default)]
    reveal: f32,
    #[serde(default)]
    natural_height: Option<f32>,
    rows: RowHeights,
}

impl Default for ScrollState {
    fn default() -> Self {
        Self {
            offset: Point::default(),
            viewport: Size::new(0.0, FIRST_VIEWPORT),
            content: Size::default(),
            pinned: true,
            sticks: false,
            pin_key: None,
            scope_key: None,
            left_at: HashMap::new(),
            glide: None,
            followed: None,
            reveal: 0.0,
            natural_height: None,
            rows: RowHeights::default(),
        }
    }
}

impl ScrollState {
    pub fn offset(&self) -> Point {
        self.offset
    }

    pub fn natural_height(&self) -> Option<f32> {
        self.natural_height
    }

    fn max(&self) -> Point {
        Point::new(
            (self.content.width - self.viewport.width).max(0.0),
            (self.content.height - self.viewport.height).max(0.0),
        )
    }

    pub fn distance_from_end(&self) -> f32 {
        self.max().y - self.offset.y
    }

    pub fn is_pinned(&self) -> bool {
        self.sticks && self.pinned
    }

    pub fn show_jump_to_end(&self) -> bool {
        !self.pinned && self.distance_from_end() > JUMP_THRESHOLD
    }

    fn clamp(&self, p: Point) -> Point {
        let max = self.max();
        Point::new(p.x.clamp(0.0, max.x), p.y.clamp(0.0, max.y))
    }

    /// why: any upward move unpins, however small; only a downward one near the end pins again.
    pub fn scroll_to(&mut self, to: Point) -> bool {
        let to = self.clamp(to);
        if to.y < self.offset.y {
            self.pinned = false;
        } else if to.y > self.offset.y && self.max().y - to.y <= PIN_THRESHOLD {
            self.pinned = true;
        }
        let moved = to != self.offset;
        self.offset = to;
        if moved {
            self.reveal = 0.85;
        }
        moved
    }

    pub fn can_scroll(&self, dx: f32, dy: f32) -> bool {
        self.clamp(Point::new(self.offset.x + dx, self.offset.y + dy)) != self.offset
    }

    pub(crate) fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.glide = None;
        self.reveal = 0.85;
        self.scroll_to(Point::new(self.offset.x + dx, self.offset.y + dy));
    }

    pub(crate) fn glide_by(&mut self, dx: f32, dy: f32) {
        let from = self.glide.unwrap_or(self.offset);
        self.reveal = 0.85;
        self.glide = Some(self.clamp(Point::new(from.x + dx, from.y + dy)));
    }

    pub(crate) fn pin(&mut self) {
        self.glide = None;
        self.pinned = true;
        self.offset.y = self.max().y;
    }

    pub(crate) fn reveal_row(&mut self, row: usize) {
        let (top, bottom) = (self.rows.top(row), self.rows.top(row + 1));
        self.reveal(top, bottom);
    }

    fn reveal(&mut self, top: f32, bottom: f32) {
        self.glide = None;
        let y = self.offset.y.max(bottom - self.viewport.height).min(top);
        self.scroll_to(Point::new(self.offset.x, y));
    }

    pub(crate) fn reveal_rect(&mut self, min: Point, max: Point) {
        self.reveal(min.y, max.y);
        let x = self.offset.x.max(max.x - self.viewport.width).min(min.x);
        self.scroll_to(Point::new(x, self.offset.y));
    }

    pub(crate) fn reveal_rect_smooth(&mut self, min: Point, max: Point, smooth: bool) -> bool {
        let y = self.offset.y.max(max.y - self.viewport.height).min(min.y);
        let x = self.offset.x.max(max.x - self.viewport.width).min(min.x);
        let target = self.clamp(Point::new(x, y));
        if target == self.offset {
            return false;
        }
        if smooth {
            self.reveal = 0.85;
            self.glide = Some(target);
            true
        } else {
            self.glide = None;
            self.scroll_to(target)
        }
    }

    pub(crate) fn start_at(&mut self, y: f32) -> bool {
        let to = self.clamp(Point::new(self.offset.x, y));
        let moved = to != self.offset;
        self.offset = to;
        moved
    }

    pub(crate) fn follow_target(&self) -> Option<&str> {
        self.followed.as_deref()
    }

    pub(crate) fn set_follow_target(&mut self, target: Option<String>) {
        self.followed = target;
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.glide.is_some()
    }

    pub(crate) fn is_fading(&self) -> bool {
        self.reveal > 0.0 && self.reveal <= THUMB_FADE_SECS
    }

    pub(crate) fn fade_starts_in(&self) -> Option<f32> {
        (self.reveal > THUMB_FADE_SECS).then_some(self.reveal - THUMB_FADE_SECS)
    }

    pub(crate) fn tick_reveal(&mut self, raw_dt: f32) {
        if self.glide.is_none() && self.reveal > 0.0 {
            self.reveal = (self.reveal - raw_dt).max(0.0);
        }
    }

    pub(crate) fn tick(&mut self, dt: f32) {
        let Some(target) = self.glide else {
            return;
        };
        let k = 1.0 - (-dt * GLIDE_RATE).exp();
        let next = Point::new(
            self.offset.x + (target.x - self.offset.x) * k,
            self.offset.y + (target.y - self.offset.y) * k,
        );
        if (target.x - next.x).abs() < 0.5 && (target.y - next.y).abs() < 0.5 {
            self.glide = None;
            self.scroll_to(target);
        } else {
            self.scroll_to(next);
        }
    }

    fn window(&self, count: usize, estimate: f32) -> std::ops::Range<usize> {
        let fallback;
        let rows = if self.rows.estimate == estimate && self.rows.heights.len() == count {
            &self.rows
        } else {
            let mut resized = self.rows.clone();
            resized.resize(count, estimate);
            fallback = resized;
            &fallback
        };
        let top = if self.is_pinned() {
            (rows.top(count) - self.viewport.height).max(0.0)
        } else {
            self.offset.y
        };
        let first = rows.row_at(top - TOP_OVERSCAN);
        let last = rows.row_at(top + self.viewport.height + BOTTOM_OVERSCAN);
        first..(last + 1).min(count)
    }

    pub(crate) fn sync(&mut self, region: &ScrollRegion) -> bool {
        let width_changed = self.viewport.width != region.bounds.width && self.viewport.width > 0.0;
        self.viewport = Size::new(region.bounds.width, region.bounds.height);
        self.content = region.content;
        self.sticks = region.pin_key.is_some();
        let prev_natural = self.natural_height;
        self.natural_height = Some(region.natural_height);
        let mut again = region.measure_height
            && prev_natural.is_none_or(|p| (p - region.natural_height).abs() > 0.5);
        if self.sticks && self.pin_key != region.pin_key {
            again |= self.pin_key.is_some() && !self.pinned;
            self.pin_key = region.pin_key.clone();
            self.pinned = true;
        }
        if self.scope_key != region.scope_key {
            let left_at = self.glide.take().unwrap_or(self.offset);
            if let Some(left) = std::mem::replace(&mut self.scope_key, region.scope_key.clone()) {
                self.left_at.insert(left, left_at);
            }
            self.reveal = 0.0;
            self.followed = None;
            self.rows = RowHeights::default();
        }

        if let Some(window) = &region.rows {
            if width_changed {
                self.rows = RowHeights::default();
            }
            self.rows.resize(window.count, window.estimate);
            let top_row = self.rows.row_at(region.offset.y);
            let into = region.offset.y - self.rows.top(top_row);
            let mut changed = false;
            let mut top_changed = false;
            for (i, &h) in window.heights.iter().enumerate() {
                let row = window.first + i;
                if self.rows.set(row, h) {
                    changed = true;
                    if row < top_row || self.is_pinned() {
                        top_changed = true;
                    }
                }
            }
            self.offset = region.offset;
            if changed {
                self.content.height = self.rows.top(window.count).max(self.viewport.height);
                // why: rows above the view turning out taller must not move what is being read.
                self.offset.y = self.rows.top(top_row) + into;
                if self.is_pinned() {
                    self.offset.y = self.max().y;
                }
                self.offset = self.clamp(self.offset);
            }
            let laid_out = window.first..window.first + window.heights.len();
            let needed = self.window_exact(window.count);
            return again || top_changed || needed.start < laid_out.start || needed.end > laid_out.end;
        }
        self.offset = region.offset;
        again
    }

    fn window_exact(&self, count: usize) -> std::ops::Range<usize> {
        if count == 0 {
            return 0..0;
        }
        let first = self.rows.row_at(self.offset.y);
        let last = self.rows.row_at(self.offset.y + self.viewport.height - 1.0);
        first..(last + 1).min(count)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollSnapshot {
    pub offset: Point,
    pub pinned: bool,
    pub pin_key: Option<String>,
    pub scope_key: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scrolls(pub(crate) HashMap<String, ScrollState>);

impl Scrolls {
    pub fn get(&self, id: &str) -> Option<&ScrollState> {
        self.0.get(id)
    }

    pub fn snapshot(&self) -> HashMap<String, ScrollSnapshot> {
        self.0
            .iter()
            .filter(|(_, state)| state.offset.x > 0.0 || state.offset.y > 0.0 || !state.pinned)
            .map(|(id, state)| {
                (
                    id.clone(),
                    ScrollSnapshot {
                        offset: state.offset,
                        pinned: state.pinned,
                        pin_key: state.pin_key.clone(),
                        scope_key: state.scope_key.clone(),
                    },
                )
            })
            .collect()
    }

    pub fn apply_snapshot(&mut self, snap: &HashMap<String, ScrollSnapshot>) -> usize {
        let mut remaining = 0;
        for (id, saved) in snap {
            let Some(state) = self.0.get_mut(id) else {
                remaining += 1;
                continue;
            };
            if state.content.height <= 0.0 && state.content.width <= 0.0 {
                remaining += 1;
                continue;
            }
            if saved.scope_key.is_some() && state.scope_key != saved.scope_key {
                continue;
            }
            state.glide = None;
            state.pinned = saved.pinned;
            if state.sticks && saved.pinned {
                state.offset.y = state.max().y;
            } else {
                state.offset = state.clamp(saved.offset);
            }
        }
        remaining
    }

    pub(crate) fn entry(&mut self, id: &str) -> &mut ScrollState {
        self.0.entry(id.to_string()).or_default()
    }

    pub(crate) fn clear_absent(&mut self, regions: &[ScrollRegion]) {
        const MAX_IDLE_ROW_HEIGHTS: usize = 256;
        const MAX_SCROLL_STATES: usize = 64;
        for (id, state) in &mut self.0 {
            if !regions.iter().any(|r| r.id == *id) {
                state.natural_height = None;
                if state.rows.heights.len() > MAX_IDLE_ROW_HEIGHTS {
                    state.rows = RowHeights::default();
                }
            }
        }
        if self.0.len() > MAX_SCROLL_STATES {
            self.0
                .retain(|id, _| regions.iter().any(|r| r.id == *id));
        }
    }
}

fn dragged_thumb(tokens: &ResolvedTokens) -> roger_core::Color {
    match tokens.theme {
        ThemeMode::Dark => roger_core::Color::WHITE.with_alpha(0.22),
        ThemeMode::Light => roger_core::Color::BLACK.with_alpha(0.28),
    }
}

fn resting_thumb(tokens: &ResolvedTokens, fade: f32) -> roger_core::Color {
    match tokens.theme {
        ThemeMode::Dark => roger_core::Color::WHITE.with_alpha(0.14 * fade),
        ThemeMode::Light => roger_core::Color::BLACK.with_alpha(0.18 * fade),
    }
}

/// why: it only scrolls when its style bounds the height.
pub fn scroll_area(ui: &Interaction, id: &str, tokens: &ResolvedTokens) -> Element {
    let state = ui.scroll.get(id);
    let dragging = ui.is_scroll_active(id);
    let reveal = state.map_or(0.0, |s| s.reveal);
    let ink = if dragging {
        dragged_thumb(tokens)
    } else if reveal > 0.0 {
        resting_thumb(tokens, (reveal / THUMB_FADE_SECS).clamp(0.0, 1.0))
    } else {
        roger_core::Color::TRANSPARENT
    };
    Element::column(Role::Region)
        .with_test_id(id)
        .with_style(LayoutStyle::column().min_h(0.0).clip())
        .with_scroll(ScrollSpec {
            axis: ScrollAxis::Vertical,
            offset: state.map_or(Point::default(), |s| s.offset),
            pinned: false,
            pin_key: None,
            scope_key: None,
            start_at: None,
            follow: None,
            follow_smooth: false,
            measure_height: false,
            on_pull: None,
            thumb: ink,
            rows: None,
        })
}

pub fn quiet_scroll_area(ui: &Interaction, id: &str, tokens: &ResolvedTokens) -> Element {
    let mut area = scroll_area(ui, id, tokens);
    let active = ui.is_scroll_active(id) || ui.scroll.get(id).is_some_and(ScrollState::is_moving);
    if !active {
        spec_mut(&mut area).thumb = roger_core::Color::TRANSPARENT;
    }
    area
}

pub fn steady_scrollbar(mut area: Element, ui: &Interaction, tokens: &ResolvedTokens) -> Element {
    let id = area.test_id.clone().unwrap_or_default();
    spec_mut(&mut area).thumb = if ui.is_scroll_active(&id) {
        dragged_thumb(tokens)
    } else {
        resting_thumb(tokens, 1.0)
    };
    area
}

fn spec_mut(area: &mut Element) -> &mut ScrollSpec {
    area.interact_mut()
        .scroll
        .as_mut()
        .expect("called on a scroll area")
}

pub fn pull_to_refresh(mut area: Element, action: UiAction) -> Element {
    spec_mut(&mut area).on_pull = Some(action);
    area
}

pub fn scroll_axis(mut area: Element, axis: ScrollAxis) -> Element {
    spec_mut(&mut area).axis = axis;
    area
}

pub fn scroll_scope(mut area: Element, ui: &Interaction, scope_key: impl Into<String>) -> Element {
    let id = area.test_id.clone().unwrap_or_default();
    let key = scope_key.into();
    let changed = ui
        .scroll
        .get(&id)
        .is_some_and(|s| s.scope_key.as_ref() != Some(&key));
    let spec = spec_mut(&mut area);
    if changed {
        spec.offset = Point::default();
        spec.thumb = roger_core::Color::TRANSPARENT;
    }
    spec.scope_key = Some(key);
    area
}

/// why: a scope seen before reopens where it was left; `start_at` places only a new one.
pub fn scroll_memory(
    area: Element,
    ui: &Interaction,
    scope_key: impl Into<String>,
    start_at: Option<&str>,
) -> Element {
    let key = scope_key.into();
    let id = area.test_id.clone().unwrap_or_default();
    let state = ui.scroll.get(&id);
    let changed = state.is_some_and(|s| s.scope_key.as_ref() != Some(&key));
    let left_at = state.and_then(|s| s.left_at.get(&key)).copied();
    let mut area = scroll_scope(area, ui, key);
    if changed {
        let spec = spec_mut(&mut area);
        match left_at {
            Some(offset) => spec.offset = offset,
            None => spec.start_at = start_at.map(str::to_string),
        }
    }
    area
}

pub fn scroll_into_view(mut area: Element, child_id: impl Into<String>) -> Element {
    let spec = spec_mut(&mut area);
    spec.follow = Some(child_id.into());
    spec.follow_smooth = false;
    area
}

pub fn scroll_into_view_smooth(mut area: Element, child_id: impl Into<String>) -> Element {
    let spec = spec_mut(&mut area);
    spec.follow = Some(child_id.into());
    spec.follow_smooth = true;
    area
}

const PAN: &str = "pan:";

pub fn pannable(content: Element, scroll_id: &str) -> Element {
    content
        .draggable(format!("{PAN}{scroll_id}"))
        .with_cursor(CursorKind::Grab)
}

pub(crate) fn pan_target(payload: &str) -> Option<&str> {
    payload.strip_prefix(PAN)
}

pub fn stick_to_end(mut area: Element, ui: &Interaction, pin_key: impl Into<String>) -> Element {
    let id = area.test_id.clone().unwrap_or_default();
    let key = pin_key.into();
    let state = ui.scroll.get(&id);
    let spec = spec_mut(&mut area);
    spec.pinned = state.is_none_or(|s| s.pinned || s.pin_key.as_ref() != Some(&key));
    spec.pin_key = Some(key);
    area
}

/// why: don't put a `gap` on the list, which row heights leave out; pad the rows instead.
pub fn virtual_list(
    ui: &Interaction,
    id: &str,
    count: usize,
    estimate: f32,
    tokens: &ResolvedTokens,
    row: impl Fn(usize) -> Element,
) -> Element {
    virtual_list_around(ui, id, count, estimate, None, tokens, row)
}

pub fn virtual_list_around(
    ui: &Interaction,
    id: &str,
    count: usize,
    estimate: f32,
    focus_row: Option<usize>,
    tokens: &ResolvedTokens,
    row: impl Fn(usize) -> Element,
) -> Element {
    let fresh = ScrollState::default();
    let state = ui.scroll.get(id).unwrap_or(&fresh);
    let mut window = state.window(count, estimate);
    if let Some(target) = focus_row.filter(|&r| r < count && !window.contains(&r)) {
        window = target.saturating_sub(4)..(target + 8).min(count);
    }
    let spacer =
        |h: f32| Element::container(Role::Region).with_style(LayoutStyle::default().h(h.max(0.0)));
    let known = &state.rows;
    let (top, total) = if known.estimate == estimate {
        (
            (known.top(window.start), known.top(window.end)),
            known.top(count.min(known.heights.len()))
                + count.saturating_sub(known.heights.len()) as f32 * estimate,
        )
    } else {
        (
            (window.start as f32 * estimate, window.end as f32 * estimate),
            count as f32 * estimate,
        )
    };
    let mut list = scroll_area(ui, id, tokens).with_role(Role::List);
    spec_mut(&mut list).rows = Some(RowWindow {
        first: window.start,
        count,
        estimate,
        heights: Vec::new(),
    });
    list.child(spacer(top.0))
        .children(window.map(row))
        .child(spacer(total - top.1))
}

pub fn quiet_virtual_list(
    ui: &Interaction,
    id: &str,
    count: usize,
    estimate: f32,
    tokens: &ResolvedTokens,
    row: impl Fn(usize) -> Element,
) -> Element {
    let mut list = virtual_list(ui, id, count, estimate, tokens, row);
    let active = ui.is_scroll_active(id) || ui.scroll.get(id).is_some_and(ScrollState::is_moving);
    if !active {
        spec_mut(&mut list).thumb = roger_core::Color::TRANSPARENT;
    }
    list
}
