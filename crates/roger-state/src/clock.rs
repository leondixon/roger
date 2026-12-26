//! Time for the state, which never reads the system clock itself.

use crate::AppState;
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub fn iso(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let of_day = ms.rem_euclid(86_400_000);
    // Howard Hinnant's days-to-civil algorithm, on years that start in March.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1_000 % 60,
        of_day % 1_000
    )
}

impl AppState {
    /// Moves time on: notices expire and repeated reads come due. Call it before anything that
    /// happened since, so new notices are not charged for time before they appeared. Returns
    /// whether something visible changed.
    pub fn tick(&mut self, now_ms: i64) -> bool {
        let elapsed = if self.now_ms == 0 {
            0
        } else {
            (now_ms - self.now_ms).max(0)
        };
        self.now_ms = now_ms;
        let changed = self.expire_toasts(elapsed)
            | self.expire_copied(elapsed)
            | self.expire_clear_confirm(elapsed)
            | self.announce_restart_resume()
            | self.reconnect_notice_appears(elapsed)
            | self.refresh_search();
        if self.connection.is_connected() {
            self.poll();
        }
        self.sync_workspace_trust();
        if changed {
            self.bump_rev();
        }
        changed
    }

    /// Milliseconds until `tick` has something to do. `None` when nothing is waiting.
    pub fn next_tick_in(&self) -> Option<i64> {
        let toast = self
            .features
            .shell
            .toasts
            .iter()
            .filter(|toast| !toast.held)
            .map(|toast| toast.remaining_ms)
            .min();
        let poll = self.connection.is_connected().then_some(POLL_CHECK_MS);
        toast
            .into_iter()
            .chain(poll)
            .chain(self.copied_remaining_ms())
            .chain(self.clear_confirm_due_in())
            .chain(self.error_report_due_in())
            .chain(self.reconnect_notice_due_in())
            .min()
    }

    fn poll(&mut self) {
        self.poll_sandboxes();
        self.poll_guide();
        self.poll_slack();
        self.poll_linear();
        self.poll_setup();
        self.poll_settings();
    }

    /// Whether a repeated read is due. Asking marks it as done, so ask only when it can run.
    pub(crate) fn poll_due(&mut self, name: &str, every_ms: i64) -> bool {
        match self.polled_at.get(name) {
            Some(last) if self.now_ms - last < every_ms => false,
            Some(_) => {
                self.polled_at.insert(name.to_string(), self.now_ms);
                true
            }
            // why: the first read already happened when the app connected or the view opened.
            None => {
                self.polled_at.insert(name.to_string(), self.now_ms);
                false
            }
        }
    }
}

const POLL_CHECK_MS: i64 = 1_000;

#[cfg(test)]
mod tests {
    use super::iso;

    #[test]
    fn timestamps_match_javascript() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso(1_767_225_599_999), "2025-12-31T23:59:59.999Z");
        assert_eq!(iso(-1), "1969-12-31T23:59:59.999Z");
    }
}
