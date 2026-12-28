use crate::{AppState, BackendEffect};
use roger_core::ChatsAction;
use roger_protocol::{TerminalCard, TerminalTarget};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalMachine {
    pub target: TerminalTarget,
    pub name: String,
    pub online: bool,
    pub blocked: Option<String>,
    pub sessions: Vec<TerminalSessionRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSessionRow {
    pub card_id: String,
    pub title: String,
    pub from_thread: bool,
}

impl AppState {
    pub fn terminal_machines(&self) -> Vec<TerminalMachine> {
        Vec::new()
    }

    pub fn selected_terminal_card(&self) -> Option<&TerminalCard> {
        None
    }

    pub(crate) fn apply_terminal_tab(&mut self, _action: ChatsAction) -> Option<BackendEffect> {
        None
    }
}
