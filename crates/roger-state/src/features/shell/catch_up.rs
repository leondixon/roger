use super::ToastAction;
use crate::logic::threads::catch_up::{
    format_catch_up_line, summarize_catch_up, AWAY_THRESHOLD_MS,
};
use crate::AppState;
use roger_core::{CanvasMode, CardsAction, ToastVariant};

const TOUCH_INTERVAL_MS: i64 = 60_000;

impl AppState {
    pub(crate) fn queue_catch_up(&mut self) {
        self.features.shell.catch_up_pending = true;
        if self.now_ms > 0 {
            self.evaluate_catch_up(0, 0);
        }
    }

    pub(crate) fn evaluate_catch_up(&mut self, previous_now_ms: i64, elapsed_ms: i64) -> bool {
        if self.now_ms <= 0 || self.connection.is_demo() {
            return false;
        }
        let slept_away = previous_now_ms > 0 && elapsed_ms >= AWAY_THRESHOLD_MS;
        let pending = std::mem::take(&mut self.features.shell.catch_up_pending);
        if pending || slept_away {
            let since = if slept_away {
                Some(previous_now_ms)
            } else {
                self.prefs.last_active_at_ms
            };
            let announced = since.is_some_and(|since_ms| self.announce_catch_up(since_ms));
            let now = self.now_ms;
            self.features.shell.catch_up_checked = true;
            self.features.shell.last_touch_ms = now;
            self.edit_prefs(|prefs| prefs.last_active_at_ms = Some(now));
            return announced;
        }
        if self.features.shell.catch_up_checked
            && self.connection.is_connected()
            && self.now_ms - self.features.shell.last_touch_ms >= TOUCH_INTERVAL_MS
        {
            let now = self.now_ms;
            self.features.shell.last_touch_ms = now;
            self.edit_prefs(|prefs| prefs.last_active_at_ms = Some(now));
        }
        false
    }

    fn announce_catch_up(&mut self, since_ms: i64) -> bool {
        let tasks: Vec<_> = self.every_task().collect();
        let cards = self.deck_cards();
        let Some(summary) = summarize_catch_up(
            &self.features.shell.recent_events,
            &tasks,
            &cards,
            since_ms,
            self.now_ms,
        ) else {
            return false;
        };
        let message = format_catch_up_line(summary);
        let action = ((summary.waiting > 0 || summary.failed > 0)
            && self.canvas_mode != CanvasMode::Cards
            && !cards.is_empty())
        .then(|| ToastAction {
            label: "Open deck".into(),
            action: Box::new(CardsAction::OpenDeckCard(0).into()),
        });
        self.push_toast(message, ToastVariant::Info, false, action);
        true
    }
}
