use super::side_panel::ThreadBadge;
use crate::features::cards::terminal::terminal_card_session_id;
use crate::features::terminal::terminal_screen_id;
use crate::fields::terminal_title_field;
use crate::{AppState, BackendEffect};
use roger_core::{ChatPane, ChatsAction, TerminalCardAction, UiCommand};
use roger_protocol::{
    RenameTerminalCardReq, RunCommand, TerminalCard, TerminalCardOrigin, TerminalCardStatus,
    TerminalTarget, WorkerNodeStatus, WorkerNodeView, MAX_TERMINALS_PER_MACHINE,
};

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
    pub thread: Option<ThreadBadge>,
}

fn is_session(card: &TerminalCard) -> bool {
    card.target != TerminalTarget::Unknown
        && (card.origin == TerminalCardOrigin::User || card.state != TerminalCardStatus::Ready)
}

fn holds_a_shell(card: &TerminalCard) -> bool {
    matches!(
        card.state,
        TerminalCardStatus::Connecting
            | TerminalCardStatus::Live { .. }
            | TerminalCardStatus::Reconnecting { .. }
    )
}

fn session_row(card: &TerminalCard) -> TerminalSessionRow {
    let title = card
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty());
    TerminalSessionRow {
        card_id: card.id.clone(),
        title: title.unwrap_or(&card.reason).to_string(),
        from_thread: card.origin == TerminalCardOrigin::Agent,
        thread: None,
    }
}

fn worker_machine(worker: &WorkerNodeView) -> TerminalMachine {
    let name = if worker.name.trim().is_empty() {
        worker.id.clone()
    } else {
        worker.name.clone()
    };
    let online = worker.enabled
        && !matches!(
            worker.status,
            WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown
        );
    let blocked = if !worker.enabled {
        Some(format!("{name} is disabled."))
    } else if !online {
        Some(format!("{name} is offline."))
    } else if !worker.capabilities.supports_terminal {
        Some("Update this worker to open a terminal.".to_string())
    } else {
        None
    };
    TerminalMachine {
        target: TerminalTarget::Worker {
            node_id: worker.id.clone(),
        },
        name,
        online,
        blocked,
        sessions: Vec::new(),
    }
}

impl AppState {
    pub fn chat_pane(&self) -> ChatPane {
        self.features.chats.chat_pane
    }

    pub fn terminal_machines(&self) -> Vec<TerminalMachine> {
        let cards = &self.features.settings.terminal_cards;
        let mut sessions: Vec<&TerminalCard> =
            cards.iter().filter(|card| is_session(card)).collect();
        sessions.sort_by(|a, b| a.created_at.cmp(&b.created_at));

        let mut machines = vec![TerminalMachine {
            target: TerminalTarget::Local,
            name: "This Mac".to_string(),
            online: true,
            blocked: None,
            sessions: Vec::new(),
        }];
        machines.extend(self.workers.iter().map(worker_machine));
        for card in &sessions {
            if machines.iter().all(|machine| machine.target != card.target) {
                let name = if card.machine_name.trim().is_empty() {
                    card.target.key().to_string()
                } else {
                    card.machine_name.clone()
                };
                machines.push(TerminalMachine {
                    target: card.target.clone(),
                    blocked: Some(format!("{name} is no longer paired.")),
                    name,
                    online: false,
                    sessions: Vec::new(),
                });
            }
        }

        for machine in &mut machines {
            let on_machine = |card: &&TerminalCard| card.target == machine.target;
            machine.sessions = sessions
                .iter()
                .copied()
                .filter(on_machine)
                .map(|card| {
                    let mut row = session_row(card);
                    row.thread = card
                        .source_task_id
                        .as_deref()
                        .and_then(|id| self.thread_badge(id));
                    row
                })
                .collect();
            let open = cards
                .iter()
                .filter(on_machine)
                .filter(|card| holds_a_shell(card))
                .count();
            if machine.blocked.is_none() && open >= MAX_TERMINALS_PER_MACHINE {
                machine.blocked = Some(format!(
                    "{} has {MAX_TERMINALS_PER_MACHINE} terminals open. Close one.",
                    machine.name
                ));
            }
        }
        machines
    }

    pub fn selected_terminal_card(&self) -> Option<&TerminalCard> {
        let rows: Vec<TerminalSessionRow> = self
            .terminal_machines()
            .into_iter()
            .flat_map(|machine| machine.sessions)
            .collect();
        let selected = self.features.chats.selected_terminal.as_deref();
        let row = rows
            .iter()
            .find(|row| Some(row.card_id.as_str()) == selected)
            .or_else(|| rows.first())?;
        self.terminal_card(&row.card_id)
    }

    pub(crate) fn apply_terminal_tab(&mut self, action: ChatsAction) -> Option<BackendEffect> {
        match action {
            ChatsAction::ShowPane(pane) => return self.show_chat_pane(pane),
            ChatsAction::NewTerminal(target) => {
                let machines = self.terminal_machines();
                let machine = machines.iter().find(|machine| machine.target == target)?;
                if machine.blocked.is_some() {
                    return None;
                }
                return self.open_terminal_for_target(target);
            }
            ChatsAction::SelectTerminal(card_id) => {
                if !self.is_terminal_session(&card_id) {
                    return None;
                }
                self.cancel_terminal_rename();
                self.features.chats.rail_open = false;
                self.features.chats.selected_terminal = Some(card_id);
                self.focus_selected_terminal();
            }
            ChatsAction::CloseTerminal(card_id) => {
                let effect = self.apply_terminal_card(&card_id, TerminalCardAction::Dismiss)?;
                self.leave_terminal_tab(&card_id);
                self.focus_selected_terminal();
                return Some(effect);
            }
            ChatsAction::StartTerminalRename(card_id) => {
                return self.start_terminal_rename(card_id)
            }
            ChatsAction::CommitTerminalRename => return self.commit_terminal_rename(),
            ChatsAction::CancelTerminalRename => {
                self.cancel_terminal_rename();
                self.focus_selected_terminal();
            }
            _ => {}
        }
        None
    }

    fn show_chat_pane(&mut self, pane: ChatPane) -> Option<BackendEffect> {
        self.cancel_terminal_rename();
        self.features.chats.chat_pane = pane;
        match pane {
            ChatPane::Terminal => self.focus_selected_terminal(),
            ChatPane::Chat => {
                if self.active_standalone_chat().is_none() {
                    return self.new_standalone_chat();
                }
                self.focus_chat_composer();
            }
        }
        None
    }

    /// why: asking for a conversation has to bring it into view over the terminals.
    pub(crate) fn show_chat_conversation(&mut self) {
        self.cancel_terminal_rename();
        self.features.chats.chat_pane = ChatPane::Chat;
        self.show_chat_card();
    }

    pub(crate) fn reveal_terminal_tab(&mut self, card_id: &str) {
        self.settings_open = false;
        self.cancel_terminal_rename();
        self.features.chats.selected_terminal = Some(card_id.to_string());
        self.features.chats.chat_pane = ChatPane::Terminal;
        self.show_chat_card();
    }

    pub(crate) fn focus_selected_terminal(&mut self) {
        let Some(card) = self.selected_terminal_card() else {
            return;
        };
        let card_id = card.id.clone();
        let screen = terminal_card_session_id(card).map(terminal_screen_id);
        // why: a terminal opened elsewhere must not take the place of the one being looked at.
        self.features.chats.selected_terminal = Some(card_id);
        if let Some(id) = screen {
            self.pending_effects
                .push(BackendEffect::Ui(UiCommand::Focus { id }));
        }
    }

    pub(crate) fn leave_terminal_tab(&mut self, card_id: &str) {
        if self.features.chats.renaming_terminal.as_deref() == Some(card_id) {
            self.cancel_terminal_rename();
        }
        if self
            .selected_terminal_card()
            .is_none_or(|card| card.id != card_id)
        {
            return;
        }
        let machines = self.terminal_machines();
        let neighbour = |rows: &[&TerminalSessionRow]| {
            let at = rows.iter().position(|row| row.card_id == card_id)?;
            let before = at.checked_sub(1).and_then(|before| rows.get(before));
            rows.get(at + 1).or(before).map(|row| row.card_id.clone())
        };
        let same_machine = machines
            .iter()
            .find_map(|machine| neighbour(&machine.sessions.iter().collect::<Vec<_>>()));
        self.features.chats.selected_terminal = same_machine.or_else(|| {
            let every: Vec<_> = machines.iter().flat_map(|m| &m.sessions).collect();
            neighbour(&every)
        });
    }

    fn is_terminal_session(&self, card_id: &str) -> bool {
        self.terminal_card(card_id).is_some_and(is_session)
    }

    fn start_terminal_rename(&mut self, card_id: String) -> Option<BackendEffect> {
        let card = self
            .terminal_card(&card_id)
            .filter(|card| is_session(card))?;
        let title = session_row(card).title;
        self.cancel_terminal_rename();
        let id = terminal_title_field(&card_id);
        self.set_field(id.clone(), title);
        self.features.chats.renaming_terminal = Some(card_id);
        Some(BackendEffect::Ui(UiCommand::Focus { id }))
    }

    fn commit_terminal_rename(&mut self) -> Option<BackendEffect> {
        let card_id = self.features.chats.renaming_terminal.clone()?;
        let title = self
            .field_text(&terminal_title_field(&card_id))
            .trim()
            .to_string();
        self.cancel_terminal_rename();
        self.focus_selected_terminal();
        let current = session_row(self.terminal_card(&card_id)?).title;
        if title.is_empty() || title == current {
            return None;
        }
        self.request(RunCommand::RenameTerminalCard {
            id: card_id,
            body: RenameTerminalCardReq { title },
        })
    }

    pub(crate) fn cancel_terminal_rename(&mut self) {
        if let Some(card_id) = self.features.chats.renaming_terminal.take() {
            self.features
                .shell
                .fields
                .remove(&terminal_title_field(&card_id));
        }
    }
}
