use super::terminal::terminal_card_session_id;
use crate::features::terminal::terminal_screen_id;
use crate::{AppState, BackendEffect, DeckCard, DeckCardKind};
use roger_core::{CanvasMode, CardsAction, UiAction, UiCommand};
use roger_protocol::{
    tool_fix_for_error, ActionState, AfterInstall, InstallToolReq, MergeBlockerCode, OrchTask,
    OrchTaskStatus, RunCommand, TerminalAction, TerminalCard, TerminalCardStatus, TerminalTarget,
    ToolId, ToolInstall, WorkerNodeStatus, WorkerNodeView, WorkspaceRepoCard,
};
use std::collections::HashMap;

const LOCAL_MACHINE: &str = "local";

#[derive(Debug, Clone, Default)]
pub(crate) struct ActionPanels {
    open: HashMap<String, String>,
    beside: HashMap<String, String>,
    asked_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolStage {
    Offer,
    Starting,
    Running { card_id: String, state: ActionState },
    Failed { card_id: String, exit_code: Option<i32> },
    Done,
    Refused { reason: String, command: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOffer {
    pub tool: ToolId,
    pub sign_in_only: bool,
    pub machine: String,
    pub machine_name: String,
    pub then: Option<AfterInstall>,
    pub stage: ToolStage,
}

impl ToolOffer {
    pub fn label(&self) -> String {
        if self.sign_in_only {
            format!("Sign in to {}", self.tool.name())
        } else {
            format!("Install {}", self.tool.name())
        }
    }

    pub fn install(&self) -> UiAction {
        CardsAction::InstallTool {
            machine: self.machine.clone(),
            tool: self.tool,
            sign_in_only: self.sign_in_only,
            then: self.then.clone(),
        }
        .into()
    }

    pub fn terminal(&self) -> Option<UiAction> {
        match &self.stage {
            ToolStage::Running { card_id, .. } | ToolStage::Failed { card_id, .. } => {
                Some(CardsAction::ShowActionTerminal(card_id.clone()).into())
            }
            _ => None,
        }
    }

    pub fn primary_action(&self) -> Option<UiAction> {
        match &self.stage {
            ToolStage::Offer | ToolStage::Failed { .. } => Some(self.install()),
            ToolStage::Running { .. } => self.terminal(),
            ToolStage::Starting | ToolStage::Done | ToolStage::Refused { .. } => None,
        }
    }

    pub fn note(&self) -> Option<String> {
        let (tool, machine) = (self.tool.name(), &self.machine_name);
        match &self.stage {
            ToolStage::Offer => None,
            ToolStage::Starting => Some(format!("Opening a terminal on {machine}…")),
            ToolStage::Running { state, .. } => Some(match state {
                ActionState::NeedsPassword => {
                    format!("Needs your password in the terminal on {machine}.")
                }
                ActionState::MayNeedInput => {
                    format!("{machine} has been quiet for a while. It may need you.")
                }
                _ if self.sign_in_only => format!("Signing in to {tool} on {machine}…"),
                _ => format!("Installing {tool} on {machine}…"),
            }),
            ToolStage::Failed { exit_code, .. } => Some(match exit_code {
                Some(code) => format!("{tool} did not install on {machine} (exit code {code})."),
                None => format!("The install of {tool} on {machine} stopped early."),
            }),
            ToolStage::Done => Some(format!("{tool} is ready on {machine}.")),
            ToolStage::Refused { reason, .. } => Some(reason.clone()),
        }
    }
}

fn worker_refusal(worker: &WorkerNodeView, install: &ToolInstall) -> Option<ToolStage> {
    let name = &worker.name;
    let offline = !worker.enabled
        || matches!(
            worker.status,
            WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown
        );
    let (reason, command) = if offline {
        (format!("{name} is offline. Bring it back online to install."), None)
    } else if !worker.capabilities.supports_terminal {
        (
            format!("Terminals are off on {name}. Run this there:"),
            Some(install.command_text()),
        )
    } else if !worker.capabilities.supports_tool_install {
        (format!("Update {name} to install from here."), None)
    } else {
        return None;
    };
    Some(ToolStage::Refused { reason, command })
}

fn hosts(deck: &DeckCard, card: &TerminalCard, beside: &HashMap<String, String>) -> bool {
    if matches!(deck.kind, DeckCardKind::Terminal | DeckCardKind::Chat) {
        return false;
    }
    let same_thread = card
        .source_task_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && id == deck.task_id);
    same_thread || beside.get(&card.id) == Some(&deck.id)
}

impl AppState {
    fn tool_offer(
        &self,
        tool: ToolId,
        sign_in_only: bool,
        node_id: Option<&str>,
        then: Option<AfterInstall>,
    ) -> Option<ToolOffer> {
        if tool == ToolId::Unknown {
            return None;
        }
        let node_id = node_id
            .map(str::trim)
            .filter(|id| !id.is_empty() && *id != LOCAL_MACHINE);
        let worker = node_id.and_then(|id| self.workers.iter().find(|worker| worker.id == id));
        let machine_name = match (node_id, worker) {
            (None, _) => "this machine".to_string(),
            (Some(_), Some(worker)) => worker.name.clone(),
            (Some(id), None) => id.to_string(),
        };
        let machine = node_id.unwrap_or(LOCAL_MACHINE).to_string();
        let target = match node_id {
            Some(id) => TerminalTarget::Worker {
                node_id: id.to_string(),
            },
            None => TerminalTarget::Local,
        };
        let body = InstallToolReq {
            then: then.clone(),
            sign_in_only,
            ..Default::default()
        };
        let install = ToolInstall::plan(tool, &body);
        let running = self.install_terminal(tool, &target).and_then(|card| {
            Some(match card.action_state? {
                ActionState::Succeeded => ToolStage::Done,
                ActionState::Failed { exit_code } => ToolStage::Failed {
                    card_id: card.id.clone(),
                    exit_code,
                },
                state => ToolStage::Running {
                    card_id: card.id.clone(),
                    state,
                },
            })
        });
        let starting = || {
            self.is_loading(RunCommand::InstallMachineTool {
                machine: machine.clone(),
                tool,
                body: body.clone(),
            })
            .then_some(ToolStage::Starting)
        };
        let refused = || match (node_id, worker) {
            (None, _) => None,
            (Some(_), Some(worker)) => worker_refusal(worker, &install),
            (Some(_), None) => Some(ToolStage::Refused {
                reason: format!("{machine_name} is no longer paired."),
                command: None,
            }),
        };
        let stage = running
            .or_else(starting)
            .or_else(refused)
            .unwrap_or(ToolStage::Offer);
        Some(ToolOffer {
            tool,
            sign_in_only,
            machine,
            machine_name,
            then,
            stage,
        })
    }

    fn install_terminal(&self, tool: ToolId, target: &TerminalTarget) -> Option<&TerminalCard> {
        self.features.settings.terminal_cards.iter().find(|card| {
            card.target == *target
                && matches!(
                    card.action.as_deref(),
                    Some(TerminalAction::InstallTool { tool: known, .. }) if *known == tool
                )
        })
    }

    pub fn merge_tool_offer(&self, task: &OrchTask) -> Option<ToolOffer> {
        let blocker = task.merge_blocker.as_ref()?;
        if blocker.code != MergeBlockerCode::ChecksUnavailable {
            return None;
        }
        let missing = blocker.checks.as_ref()?.missing_tool.as_ref()?;
        let then = AfterInstall::RunMergeAgain {
            task_id: task.id.clone(),
        };
        self.tool_offer(missing.tool, false, missing.node_id.as_deref(), Some(then))
    }

    pub fn failed_tool_offer(&self, task: &OrchTask) -> Option<ToolOffer> {
        if task.status != OrchTaskStatus::Failed {
            return None;
        }
        let fix = tool_fix_for_error(task.error.as_deref()?)?;
        // why: Setup signs in on this machine but cannot reach a worker.
        if fix.sign_in_only && task.node_id.is_none() {
            return None;
        }
        let then = AfterInstall::RetryThread {
            task_id: task.id.clone(),
        };
        self.tool_offer(fix.tool, fix.sign_in_only, task.node_id.as_deref(), Some(then))
    }

    pub fn repo_card_tool_offer(&self, card: &WorkspaceRepoCard) -> Option<ToolOffer> {
        let fix = tool_fix_for_error(self.workspace_repo_error(card)?)?;
        self.tool_offer(fix.tool, fix.sign_in_only, None, None)
    }

    pub fn worker_tool_offers(&self, worker: &WorkerNodeView) -> Vec<ToolOffer> {
        worker
            .capabilities
            .missing_tools
            .iter()
            .filter_map(|tool| self.tool_offer(*tool, false, Some(&worker.id), None))
            .collect()
    }

    pub(crate) fn install_tool(
        &mut self,
        machine: String,
        tool: ToolId,
        sign_in_only: bool,
        then: Option<AfterInstall>,
    ) -> Option<BackendEffect> {
        let command = RunCommand::InstallMachineTool {
            machine,
            tool,
            body: InstallToolReq {
                then,
                sign_in_only,
                ..Default::default()
            },
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        self.features.cards.panels.asked_from = if self.settings_open {
            None
        } else {
            self.selected_deck_card().map(|card| card.id)
        };
        self.request(command)
    }

    pub(crate) fn tool_install_opened(&mut self, card: TerminalCard) {
        let card_id = card.id.clone();
        self.receive_terminal_card(card);
        if let Some(deck_id) = self.features.cards.panels.asked_from.take() {
            self.features
                .cards
                .panels
                .beside
                .insert(card_id.clone(), deck_id);
        }
        self.show_action_terminal(&card_id);
    }

    pub(crate) fn hosted_action_terminal(&self, card: &TerminalCard, decks: &[DeckCard]) -> bool {
        card.action.is_some()
            && (card.action_state == Some(ActionState::Succeeded)
                || decks
                    .iter()
                    .any(|deck| hosts(deck, card, &self.features.cards.panels.beside)))
    }

    pub fn action_tabs(&self, deck: &DeckCard) -> Vec<&TerminalCard> {
        self.features
            .settings
            .terminal_cards
            .iter()
            .filter(|card| {
                card.action.is_some() && hosts(deck, card, &self.features.cards.panels.beside)
            })
            .collect()
    }

    pub fn action_panel(&self, deck: &DeckCard) -> Option<&TerminalCard> {
        let selected = self.features.cards.panels.open.get(&deck.id)?;
        let tabs = self.action_tabs(deck);
        tabs.iter()
            .find(|card| card.id == *selected)
            .or_else(|| tabs.first())
            .copied()
    }

    pub(crate) fn show_action_terminal(&mut self, card_id: &str) {
        let Some(card) = self.terminal_card(card_id).cloned() else {
            return;
        };
        let decks = self.deck_cards();
        let hosted = |deck: &DeckCard| hosts(deck, &card, &self.features.cards.panels.beside);
        let viewed = decks
            .get(self.selected_deck_index)
            .filter(|deck| hosted(deck))
            .map(|_| self.selected_deck_index);
        let host = viewed.or_else(|| decks.iter().position(hosted));
        if self.settings_open || host.is_none() {
            let listed = format!("terminal_card:{card_id}");
            if !self.settings_open && decks.iter().any(|deck| deck.id == listed) {
                self.select_terminal_card(card_id);
            } else {
                self.reveal_terminal_tab(card_id);
            }
            return;
        }
        let Some((index, deck)) = host.and_then(|index| Some((index, decks.get(index)?))) else {
            return;
        };
        if let Some(decision_id) = &deck.decision_id {
            self.features.chats.active_plan_side_chat.remove(decision_id);
        }
        self.features
            .cards
            .panels
            .open
            .insert(deck.id.clone(), card_id.to_string());
        self.canvas_mode = CanvasMode::Cards;
        self.selected_deck_index = index;
        self.features.cards.viewed_card = Some((deck.id.clone(), index));
        if let Some(session) = terminal_card_session_id(&card) {
            self.pending_effects.push(BackendEffect::Ui(UiCommand::Focus {
                id: terminal_screen_id(session),
            }));
        }
    }

    pub(crate) fn close_action_panel(&mut self, deck_id: &str) {
        self.features.cards.panels.open.remove(deck_id);
    }

    pub(crate) fn forget_action_terminal(&mut self, card_id: &str) {
        let panels = &mut self.features.cards.panels;
        panels.beside.remove(card_id);
        let left: Vec<String> = panels
            .open
            .iter()
            .filter(|(_, selected)| *selected == card_id)
            .map(|(deck_id, _)| deck_id.clone())
            .collect();
        if left.is_empty() {
            return;
        }
        let decks = self.deck_cards();
        for deck_id in left {
            let next = decks
                .iter()
                .find(|deck| deck.id == deck_id)
                .and_then(|deck| self.action_tabs(deck).first().map(|card| card.id.clone()));
            let open = &mut self.features.cards.panels.open;
            match next {
                Some(next) => open.insert(deck_id, next),
                None => open.remove(&deck_id),
            };
        }
    }
}

pub fn action_status(card: &TerminalCard) -> &'static str {
    match (&card.state, card.action_state) {
        (_, Some(ActionState::Succeeded)) => "Done",
        (_, Some(ActionState::Failed { .. })) => "Failed",
        (TerminalCardStatus::Connecting, _) => "Starting…",
        (TerminalCardStatus::Reconnecting { .. }, _) => "Reconnecting…",
        (_, Some(ActionState::NeedsPassword)) => "Needs your password",
        (_, Some(ActionState::MayNeedInput)) => "May need you",
        (TerminalCardStatus::Live { .. }, _) => "Running",
        _ => "Stopped",
    }
}
