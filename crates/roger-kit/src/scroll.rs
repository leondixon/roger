//! Scroll containers and virtualized lists. [`Scrolls`] keeps each container's position by id;
//! [`scroll_area`] and [`virtual_list`] draw one frame of it. Use an id per content (for example
//! `chat:{id}`) and every chat remembers its own position.
//!
//! ```ignore
//! scroll_area(ctx.ui, "log", tokens)
//!     .with_style(LayoutStyle::column().grow(1.0).min_h(0.0).gap(8.0))
//!     .children(rows);
//!
//! // Chat: stays at the end while streaming, and jumps there when `newest_sent_id` changes.
//! stick_to_end(scroll_area(ctx.ui, "chat:42", tokens), ctx.ui, newest_sent_id);
//!
//! virtual_list(ctx.ui, "threads", threads.len(), 32.0, tokens, |i| thread_row(&threads[i]));
//! ```

use crate::Interaction;
use roger_core::{
    Point, ResolvedTokens, Role, RowWindow, ScrollAxis, ScrollRegion, Size, ThemeMode,
};
use roger_layout::{Element, LayoutStyle, ScrollSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Scrolling down to within this distance of the end sticks to it again.
const PIN_THRESHOLD: f32 = 8.0;
/// Distance from the end at which a "jump to latest" button is worth showing.
const JUMP_THRESHOLD: f32 = 120.0;
const OVERSCAN: f32 = 240.0;
/// Stands in for the viewport height until the first layout reports it.
const FIRST_VIEWPORT: f32 = 1000.0;
const GLIDE_RATE: f32 = 18.0;

/// Row heights with prefix sums in `O(log n)` (a Fenwick tree), so a changed height costs the
/// same in row 10 and row 10,000.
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
    glide: Option<Point>,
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
            glide: None,
            rows: RowHeights::default(),
        }
    }
}

impl ScrollState {
    pub fn offset(&self) -> Point {
        self.offset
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

    /// Any upward move unpins, however small; only a downward one near the end pins again.
    pub fn scroll_to(&mut self, to: Point) -> bool {
        let to = self.clamp(to);
        if to.y < self.offset.y {
            self.pinned = false;
        } else if to.y > self.offset.y && self.max().y - to.y <= PIN_THRESHOLD {
            self.pinned = true;
        }
        let moved = to != self.offset;
        self.offset = to;
        moved
    }

    pub fn can_scroll(&self, dx: f32, dy: f32) -> bool {
        self.clamp(Point::new(self.offset.x + dx, self.offset.y + dy)) != self.offset
    }

    pub(crate) fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.glide = None;
        self.scroll_to(Point::new(self.offset.x + dx, self.offset.y + dy));
    }

    /// Moves smoothly; repeated notches add up instead of restarting.
    pub(crate) fn glide_by(&mut self, dx: f32, dy: f32) {
        let from = self.glide.unwrap_or(self.offset);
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

    pub(crate) fn is_moving(&self) -> bool {
        self.glide.is_some()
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
        let first = rows.row_at(top - OVERSCAN);
        let last = rows.row_at(top + self.viewport.height + OVERSCAN);
        first..(last + 1).min(count)
    }

    /// Takes in what layout found; true when the frame must be laid out again.
    pub(crate) fn sync(&mut self, region: &ScrollRegion) -> bool {
        let width_changed = self.viewport.width != region.bounds.width && self.viewport.width > 0.0;
        self.viewport = Size::new(region.bounds.width, region.bounds.height);
        self.content = region.content;
        self.sticks = region.pin_key.is_some();
        let mut again = false;
        if self.sticks && self.pin_key != region.pin_key {
            again = self.pin_key.is_some() && !self.pinned;
            self.pin_key = region.pin_key.clone();
            self.pinned = true;
        }

        if let Some(window) = &region.rows {
            if width_changed {
                self.rows = RowHeights::default();
            }
            self.rows.resize(window.count, window.estimate);
            let top_row = self.rows.row_at(region.offset.y);
            let into = region.offset.y - self.rows.top(top_row);
            let mut changed = false;
            for (i, &h) in window.heights.iter().enumerate() {
                changed |= self.rows.set(window.first + i, h);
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
            return again || changed || needed.start < laid_out.start || needed.end > laid_out.end;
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
pub struct Scrolls(pub(crate) HashMap<String, ScrollState>);

impl Scrolls {
    pub fn get(&self, id: &str) -> Option<&ScrollState> {
        self.0.get(id)
    }

    pub(crate) fn entry(&mut self, id: &str) -> &mut ScrollState {
        self.0.entry(id.to_string()).or_default()
    }
}

/// A vertically scrolling column. Give it a bounded height through its style.
pub fn scroll_area(ui: &Interaction, id: &str, tokens: &ResolvedTokens) -> Element {
    let state = ui.scroll.get(id);
    let hovered = ui.is_scroll_active(id);
    let ink = match (tokens.theme, hovered) {
        (ThemeMode::Dark, false) => roger_core::Color::WHITE.with_alpha(0.12),
        (ThemeMode::Dark, true) => roger_core::Color::WHITE.with_alpha(0.22),
        (ThemeMode::Light, false) => roger_core::Color::BLACK.with_alpha(0.16),
        (ThemeMode::Light, true) => roger_core::Color::BLACK.with_alpha(0.28),
    };
    Element::column(Role::Region)
        .with_test_id(id)
        .with_style(LayoutStyle::column().min_h(0.0).clip())
        .with_scroll(ScrollSpec {
            axis: ScrollAxis::Vertical,
            offset: state.map_or(Point::default(), |s| s.offset),
            pinned: false,
            pin_key: None,
            thumb: ink,
            rows: None,
        })
}

fn spec_mut(area: &mut Element) -> &mut ScrollSpec {
    area.interact_mut()
        .scroll
        .as_mut()
        .expect("called on a scroll area")
}

pub fn scroll_axis(mut area: Element, axis: ScrollAxis) -> Element {
    spec_mut(&mut area).axis = axis;
    area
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

/// Lays out only the rows near the viewport. Rows can have any height; `estimate` is used until
/// a row has been seen. Don't put a `gap` on the list, pad the rows instead.
pub fn virtual_list(
    ui: &Interaction,
    id: &str,
    count: usize,
    estimate: f32,
    tokens: &ResolvedTokens,
    row: impl Fn(usize) -> Element,
) -> Element {
    let fresh = ScrollState::default();
    let state = ui.scroll.get(id).unwrap_or(&fresh);
    let window = state.window(count, estimate);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn state(content: f32, viewport: f32) -> ScrollState {
        ScrollState {
            content: Size::new(100.0, content),
            viewport: Size::new(100.0, viewport),
            sticks: true,
            offset: Point::new(0.0, content - viewport),
            ..ScrollState::default()
        }
    }

    #[test]
    fn small_upward_scroll_unpins_and_returning_pins_again() {
        let mut s = state(1000.0, 500.0);
        s.scroll_by(0.0, -4.0);
        assert!(!s.is_pinned());
        s.scroll_by(0.0, 2.0);
        assert!(s.is_pinned());
        s.scroll_by(0.0, -200.0);
        assert!(s.show_jump_to_end());
        s.pin();
        assert_eq!(s.offset().y, 500.0);
    }

    #[test]
    fn wheel_notches_add_up_while_gliding() {
        let mut s = state(1000.0, 500.0);
        s.scroll_by(0.0, -500.0);
        s.glide_by(0.0, 60.0);
        s.tick(0.016);
        assert!(s.offset().y > 0.0 && s.offset().y < 60.0);
        s.glide_by(0.0, 60.0);
        for _ in 0..60 {
            s.tick(0.016);
        }
        assert_eq!(s.offset().y, 120.0);
        assert!(!s.is_moving());
    }

    #[test]
    fn row_heights_find_rows_and_tops() {
        let mut rows = RowHeights::default();
        rows.resize(10_000, 20.0);
        assert_eq!(rows.top(10_000), 200_000.0);
        rows.set(3, 100.0);
        rows.set(9_000, 60.0);
        assert_eq!(rows.top(4), 160.0);
        assert_eq!(rows.top(10_000), 200_120.0);
        assert_eq!(rows.row_at(159.0), 3);
        assert_eq!(rows.row_at(160.0), 4);
        rows.resize(10_001, 20.0);
        assert_eq!(rows.top(10_001), 200_140.0);
    }
}
