use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Distance from bottom (px) at or below which non-upward scrolling re-pins.
/// Matches Roger's `src/lib/stickToBottom.ts`.
pub const DEFAULT_PIN_THRESHOLD: f32 = 8.0;
/// Distance from bottom (px) beyond which the "Jump to bottom" pill shows while unpinned.
pub const DEFAULT_PILL_THRESHOLD: f32 = 120.0;
const MAX_SAVED_POSITIONS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProgrammaticScrollMode {
    #[default]
    Auto,
    Smooth,
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedScrollPosition {
    pub scroll_top: f32,
    pub pinned: bool,
}

/// Intent-aware stick-to-bottom controller for streaming chat transcripts.
///
/// Mirrors Roger's `createStickToBottomController`:
/// - Unpins immediately on upward user intent (wheel up or upward drag).
/// - Does NOT re-pin on upward scroll even within `pin_threshold`.
/// - Unpins if user scrolls upward during continuous auto-scroll tokens (overlay scrollbar drag).
/// - Ignores content growth while unpinned, updating only `show_jump_pill`.
/// - Persists per-scope scroll positions so switching chats restores position instead of forcing bottom.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StickToBottomState {
    pub scope_key: Option<String>,
    pub scroll_top: f32,
    pub scroll_height: f32,
    pub client_height: f32,
    pub pinned: bool,
    pub show_jump_pill: bool,
    pub is_programmatic: bool,
    pub programmatic_mode: ProgrammaticScrollMode,
    pub last_scroll_top: f32,
    pub last_user_message_id: Option<String>,
    pub pin_threshold: f32,
    pub pill_threshold: f32,
    #[serde(default)]
    pub saved_positions: HashMap<String, SavedScrollPosition>,
    #[serde(default)]
    saved_order: Vec<String>,
}

impl Default for StickToBottomState {
    fn default() -> Self {
        Self {
            scope_key: None,
            scroll_top: 0.0,
            scroll_height: 0.0,
            client_height: 0.0,
            pinned: true,
            show_jump_pill: false,
            is_programmatic: false,
            programmatic_mode: ProgrammaticScrollMode::Auto,
            last_scroll_top: 0.0,
            last_user_message_id: None,
            pin_threshold: DEFAULT_PIN_THRESHOLD,
            pill_threshold: DEFAULT_PILL_THRESHOLD,
            saved_positions: HashMap::new(),
            saved_order: Vec::new(),
        }
    }
}

impl StickToBottomState {
    pub fn max_scroll_top(&self) -> f32 {
        (self.scroll_height - self.client_height).max(0.0)
    }

    pub fn distance_from_bottom(&self) -> f32 {
        (self.scroll_height - self.client_height - self.scroll_top).max(0.0)
    }

    pub fn save_current_position(&mut self) {
        let Some(key) = self.scope_key.clone().filter(|k| !k.is_empty()) else {
            return;
        };
        let pos = SavedScrollPosition {
            scroll_top: self.scroll_top.max(0.0),
            pinned: self.pinned,
        };
        if !self.saved_positions.contains_key(&key) {
            self.saved_order.push(key.clone());
            while self.saved_order.len() > MAX_SAVED_POSITIONS {
                let evicted = self.saved_order.remove(0);
                self.saved_positions.remove(&evicted);
            }
        }
        self.saved_positions.insert(key, pos);
    }

    pub fn clear_programmatic_scroll(&mut self) {
        self.is_programmatic = false;
        self.programmatic_mode = ProgrammaticScrollMode::Auto;
    }

    pub fn unpin(&mut self) {
        self.clear_programmatic_scroll();
        self.pinned = false;
        let dist = self.distance_from_bottom();
        self.show_jump_pill = dist > self.pill_threshold;
        self.save_current_position();
    }

    /// Handles a user mouse-wheel delta (`delta_y < 0` scrolls upward).
    pub fn on_wheel(&mut self, delta_y: f32) {
        if delta_y < 0.0 {
            self.clear_programmatic_scroll();
            let next_top = (self.scroll_top + delta_y).clamp(0.0, self.max_scroll_top());
            self.scroll_top = next_top;
            // why: preserve pre-wheel `last_scroll_top` so a trailing `on_scroll(next_top)` event
            // still sees `scrolled_up == true` and does not re-pin inside `pin_threshold`.
            let dist = self.distance_from_bottom();
            self.pinned = false;
            self.show_jump_pill = dist > self.pill_threshold;
            self.save_current_position();
        } else if delta_y > 0.0 {
            let next_top = (self.scroll_top + delta_y).clamp(0.0, self.max_scroll_top());
            self.on_scroll(next_top);
        }
    }

    /// Handles a scroll position update (e.g. scrollbar drag, touch scroll, wheel down).
    pub fn on_scroll(&mut self, current_top: f32) {
        let clamped = current_top.clamp(0.0, self.max_scroll_top());
        self.scroll_top = clamped;
        let dist = self.distance_from_bottom();

        if self.is_programmatic {
            if self.pinned
                && self.programmatic_mode == ProgrammaticScrollMode::Auto
                && clamped < self.last_scroll_top - 1.0
                && dist > self.pin_threshold
            {
                self.clear_programmatic_scroll();
                self.last_scroll_top = clamped;
                self.pinned = false;
                self.show_jump_pill = dist > self.pill_threshold;
                self.save_current_position();
                return;
            }
            self.last_scroll_top = clamped;
            return;
        }

        let scrolled_up = clamped < self.last_scroll_top - 1.0;
        self.last_scroll_top = clamped;

        if scrolled_up && self.pinned {
            self.pinned = false;
            self.show_jump_pill = dist > self.pill_threshold;
            self.save_current_position();
            return;
        }

        if !self.pinned && !scrolled_up && dist <= self.pin_threshold {
            self.pinned = true;
            self.show_jump_pill = false;
            self.save_current_position();
            return;
        }

        if !self.pinned {
            self.show_jump_pill = dist > self.pill_threshold;
            self.save_current_position();
        }
    }

    pub fn pin(&mut self, smooth: bool) {
        self.pinned = true;
        self.show_jump_pill = false;
        self.is_programmatic = true;
        self.programmatic_mode = if smooth {
            ProgrammaticScrollMode::Smooth
        } else {
            ProgrammaticScrollMode::Auto
        };
        let target = self.max_scroll_top();
        self.scroll_top = target;
        self.last_scroll_top = target;
        self.save_current_position();
    }

    pub fn notify_content_changed(&mut self, scroll_height: f32, client_height: f32) {
        self.scroll_height = scroll_height.max(0.0);
        self.client_height = client_height.max(0.0);
        if self.pinned {
            self.is_programmatic = true;
            self.programmatic_mode = ProgrammaticScrollMode::Auto;
            let target = self.max_scroll_top();
            self.scroll_top = target;
            self.last_scroll_top = target;
            self.show_jump_pill = false;
        } else {
            let max_top = self.max_scroll_top();
            if self.scroll_top > max_top {
                self.scroll_top = max_top;
                self.last_scroll_top = max_top;
            }
            self.show_jump_pill = self.distance_from_bottom() > self.pill_threshold;
        }
        self.save_current_position();
    }

    pub fn restore_or_pin(&mut self, key: &str, scroll_height: f32, client_height: f32) {
        self.scope_key = Some(key.to_string());
        self.scroll_height = scroll_height.max(0.0);
        self.client_height = client_height.max(0.0);
        if let Some(saved) = self.saved_positions.get(key).copied() {
            if saved.pinned {
                self.pin(false);
            } else {
                self.clear_programmatic_scroll();
                self.is_programmatic = true;
                self.programmatic_mode = ProgrammaticScrollMode::Restore;
                let clamped = saved.scroll_top.clamp(0.0, self.max_scroll_top());
                self.scroll_top = clamped;
                self.last_scroll_top = clamped;
                let dist = self.distance_from_bottom();
                let is_pinned = dist <= self.pin_threshold;
                self.pinned = is_pinned;
                self.show_jump_pill = !is_pinned && dist > self.pill_threshold;
                self.save_current_position();
            }
        } else {
            self.pin(false);
        }
    }

    /// Mirrors the reactive effect in DecisionChatPane / PlanReplyPane / SideChatPane:
    /// - On scope change: restore saved position or pin to bottom.
    /// - On a new user message ID: force-pin immediately (`smooth = false`).
    /// - Otherwise (e.g. streaming assistant tokens): only advance if already pinned.
    pub fn on_transcript_updated(
        &mut self,
        scope_key: &str,
        latest_user_message_id: Option<&str>,
        scroll_height: f32,
        client_height: f32,
    ) {
        if self.scope_key.as_deref() != Some(scope_key) {
            self.last_user_message_id = latest_user_message_id.map(ToString::to_string);
            self.restore_or_pin(scope_key, scroll_height, client_height);
            return;
        }

        let next_user = latest_user_message_id;
        if next_user.is_none() {
            self.last_user_message_id = None;
        } else if next_user != self.last_user_message_id.as_deref() {
            self.last_user_message_id = next_user.map(ToString::to_string);
            self.scroll_height = scroll_height.max(0.0);
            self.client_height = client_height.max(0.0);
            self.pin(false);
            return;
        }

        self.notify_content_changed(scroll_height, client_height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_repin_on_upward_scroll_within_pin_threshold_and_ignores_growth_while_unpinned() {
        let mut s = StickToBottomState::default();
        s.restore_or_pin("chat-1", 1000.0, 500.0);
        assert!(s.pinned);
        assert_eq!(s.scroll_top, 500.0);

        s.on_wheel(-4.0);
        assert!(!s.pinned);
        assert_eq!(s.scroll_top, 496.0);

        s.on_scroll(496.0);
        assert!(!s.pinned);

        s.notify_content_changed(1400.0, 500.0);
        assert_eq!(s.scroll_top, 496.0);
        assert!(!s.pinned);
        assert!(s.show_jump_pill);

        // User scrolls back within pinThreshold (8px) moving downward -> re-pins
        s.on_scroll(895.0);
        assert!(s.pinned);
        assert!(!s.show_jump_pill);

        s.notify_content_changed(1600.0, 500.0);
        assert_eq!(s.scroll_top, 1100.0);
    }

    #[test]
    fn unpins_on_upward_scroll_during_continuous_auto_scroll_tokens() {
        let mut s = StickToBottomState::default();
        s.restore_or_pin("chat-2", 1000.0, 500.0);
        s.notify_content_changed(1200.0, 500.0);
        assert!(s.pinned);
        assert_eq!(s.scroll_top, 700.0);

        // Overlay scrollbar drag upward while programmatic auto-scroll is active
        s.on_scroll(320.0);
        assert!(!s.pinned);
        assert!(s.show_jump_pill);

        s.notify_content_changed(1500.0, 500.0);
        assert_eq!(s.scroll_top, 320.0);
        assert!(!s.pinned);
    }

    #[test]
    fn pins_on_new_user_message_but_not_streaming_tokens_and_restores_per_scope() {
        let mut s = StickToBottomState::default();
        s.on_transcript_updated("tab-a", Some("u1"), 1000.0, 400.0);
        assert_eq!(s.scroll_top, 600.0);

        s.on_wheel(-250.0);
        assert!(!s.pinned);
        assert_eq!(s.scroll_top, 350.0);

        // Streaming token grows height with same user message id -> stays scrolled up
        s.on_transcript_updated("tab-a", Some("u1"), 1300.0, 400.0);
        assert_eq!(s.scroll_top, 350.0);
        assert!(!s.pinned);

        // Switching to tab-b pins to bottom, returning to tab-a restores 350
        s.on_transcript_updated("tab-b", Some("b1"), 800.0, 400.0);
        assert_eq!(s.scroll_top, 400.0);
        s.on_transcript_updated("tab-a", Some("u1"), 1300.0, 400.0);
        assert_eq!(s.scroll_top, 350.0);
        assert!(!s.pinned);

        // New user message forces pin to bottom
        s.on_transcript_updated("tab-a", Some("u2"), 1500.0, 400.0);
        assert_eq!(s.scroll_top, 1100.0);
        assert!(s.pinned);
        assert!(!s.show_jump_pill);
    }
}
