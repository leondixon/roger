use roger_protocol::{LinearIssueScope, TicketWaveResponse};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveRequest {
    pub seq: u64,
    pub assignee: Option<LinearIssueScope>,
    pub is_forced: bool,
}

/// The ticket wave card. Each `WaveRequest` is for the caller to send, then hand to `finish_refresh`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketManager {
    pub wave: Option<TicketWaveResponse>,
    pub is_loading: bool,
    pub is_spawning: bool,
    pub is_card_open: bool,
    pub error: Option<String>,
    seq: u64,
    last_assignee: Option<LinearIssueScope>,
}

impl TicketManager {
    /// Without an assignee, asks for the one asked for last.
    pub fn begin_refresh(
        &mut self,
        assignee: Option<LinearIssueScope>,
        is_forced: bool,
    ) -> WaveRequest {
        self.last_assignee = assignee.or(self.last_assignee);
        self.seq += 1;
        self.is_loading = true;
        WaveRequest {
            seq: self.seq,
            assignee: self.last_assignee,
            is_forced,
        }
    }

    /// Ignores an answer that a newer request has replaced.
    pub fn finish_refresh(&mut self, seq: u64, result: Result<TicketWaveResponse, String>) {
        if seq != self.seq {
            return;
        }
        self.is_loading = false;
        match result {
            Ok(wave) => {
                self.error.clone_from(&wave.error);
                self.wave = Some(wave);
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn open_card(&mut self, assignee: Option<LinearIssueScope>) -> WaveRequest {
        self.is_card_open = true;
        self.begin_refresh(assignee, true)
    }

    pub fn close_card(&mut self) {
        self.is_card_open = false;
    }

    pub fn begin_spawn(&mut self) {
        self.is_spawning = true;
        self.error = None;
    }

    /// Queued tickets change the waves, so a success asks for them again.
    pub fn finish_spawn(&mut self, result: Result<(), String>) -> Option<WaveRequest> {
        self.is_spawning = false;
        match result {
            Ok(()) => Some(self.begin_refresh(None, true)),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(error: Option<&str>) -> TicketWaveResponse {
        TicketWaveResponse {
            configured: true,
            error: error.map(str::to_string),
            ..TicketWaveResponse::default()
        }
    }

    #[test]
    fn a_late_answer_cannot_replace_a_newer_one() {
        let mut manager = TicketManager::default();
        let first = manager.begin_refresh(Some(LinearIssueScope::All), false);
        let second = manager.begin_refresh(None, false);
        assert_eq!(second.assignee, Some(LinearIssueScope::All));
        manager.finish_refresh(first.seq, Err("late".to_string()));
        assert!(manager.is_loading);
        assert_eq!(manager.error, None);
        manager.finish_refresh(second.seq, Ok(wave(None)));
        assert!(!manager.is_loading);
        assert_eq!(manager.wave, Some(wave(None)));
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_waves() {
        let mut manager = TicketManager::default();
        let request = manager.open_card(None);
        assert!(manager.is_card_open);
        assert!(request.is_forced);
        manager.finish_refresh(request.seq, Ok(wave(Some("Linear is unavailable"))));
        assert_eq!(manager.error.as_deref(), Some("Linear is unavailable"));
        let request = manager.begin_refresh(None, false);
        manager.finish_refresh(request.seq, Err("offline".to_string()));
        assert_eq!(manager.error.as_deref(), Some("offline"));
        assert!(manager.wave.is_some());
        manager.close_card();
        assert!(!manager.is_card_open);
    }

    #[test]
    fn queueing_tickets_refreshes_the_waves() {
        let mut manager = TicketManager::default();
        manager.begin_spawn();
        assert!(manager.is_spawning);
        assert_eq!(manager.finish_spawn(Err("no".to_string())), None);
        assert_eq!(manager.error.as_deref(), Some("no"));
        manager.begin_spawn();
        assert_eq!(manager.error, None);
        let request = manager.finish_spawn(Ok(()));
        assert!(request.is_some_and(|r| r.is_forced));
        assert!(!manager.is_spawning);
    }
}
