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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::iso;
    use crate::{ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_protocol::{OrchTask, OrchTaskStatus};

    fn live_state(now: i64) -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.now_ms = now;
        state
    }

    #[test]
    fn first_run_records_watermark_without_toast() {
        let now = 1_798_320_000_000;
        let mut state = live_state(0);
        state.tasks.push(OrchTask {
            id: "t1".into(),
            status: OrchTaskStatus::ReadyToShip,
            updated_at: iso(now - 60_000),
            ..Default::default()
        });
        state.queue_catch_up();
        assert!(!state.tick(now));
        assert!(state.features.shell.toasts.is_empty());
        assert_eq!(state.prefs.last_active_at_ms, Some(now));
    }

    #[test]
    fn returning_after_away_announces_once_with_open_deck_action() {
        let now = 1_798_320_000_000;
        let away = now - 45 * 60 * 1000;
        let mut state = live_state(0);
        state.prefs.last_active_at_ms = Some(away);
        state.tasks.push(OrchTask {
            id: "t_wait".into(),
            title: "Review me".into(),
            status: OrchTaskStatus::ReadyToShip,
            updated_at: iso(now - 10 * 60 * 1000),
            ..Default::default()
        });
        state.failed_tasks.push(OrchTask {
            id: "t_fail".into(),
            title: "Build failed".into(),
            status: OrchTaskStatus::Failed,
            error: Some("exit 1".into()),
            updated_at: iso(now - 5 * 60 * 1000),
            ..Default::default()
        });
        let mut merged = OrchTask {
            id: "t_done".into(),
            title: "Merged".into(),
            status: OrchTaskStatus::Completed,
            merged_at: Some(iso(now - 15 * 60 * 1000)),
            updated_at: iso(now - 15 * 60 * 1000),
            ..Default::default()
        };
        merged.acknowledged_at = merged.merged_at.clone();
        state.history_tasks.push(merged);

        state.queue_catch_up();
        assert!(state.tick(now));
        assert_eq!(state.features.shell.toasts.len(), 1);
        let toast = &state.features.shell.toasts[0];
        assert_eq!(
            toast.message,
            "While you were away: 1 finished, 1 failed, 1 waiting"
        );
        assert_eq!(
            toast.action.as_ref().map(|a| a.label.as_str()),
            Some("Open deck")
        );
        assert_eq!(state.prefs.last_active_at_ms, Some(now));

        assert!(!state.tick(now + 1000));
        assert_eq!(state.features.shell.toasts.len(), 1);
    }

    #[test]
    fn waking_after_sleep_gap_announces_catch_up() {
        let before_sleep = 1_798_320_000_000;
        let after_sleep = before_sleep + 30 * 60 * 1000;
        let mut state = live_state(before_sleep);
        state.prefs.last_active_at_ms = Some(before_sleep);
        state.tasks.push(OrchTask {
            id: "t_wait".into(),
            title: "Ready".into(),
            status: OrchTaskStatus::ReadyToShip,
            updated_at: iso(before_sleep + 10 * 60 * 1000),
            ..Default::default()
        });

        assert!(state.tick(after_sleep));
        assert_eq!(
            state.features.shell.toasts[0].message,
            "While you were away: 1 waiting"
        );
    }
}
