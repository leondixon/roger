use roger_protocol::{LinearIssueScope, TicketWaveResponse};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveRequest {
    pub seq: u64,
    pub assignee: Option<LinearIssueScope>,
    pub is_forced: bool,
}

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

    /// why: an answer that a newer request replaced must not overwrite it.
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

    /// why: queued tickets change the waves, so a success asks for them again.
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
