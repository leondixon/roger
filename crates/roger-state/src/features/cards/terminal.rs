use crate::fields::{terminal_env_name_field, terminal_env_value_field};
use crate::{AppState, BackendEffect};
use roger_core::{CanvasMode, TerminalCardAction};
use roger_protocol::{
    delivery_for, BlockOrigin, BlockRun, CloseTerminalCardReq, CreateTerminalCardReq, HandOverTerminalEnvReq, RunCommand,
    StartTerminalCardReq, TerminalCard, TerminalCardCloseOutcome, TerminalCardStatus,
    TerminalTarget,
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Default)]
struct Typed(BTreeMap<(String, String), String>);

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Typed({} fields)", self.0.len())
    }
}

#[derive(Debug, Clone, Default)]
pub struct TerminalCards {
    drafts: HashMap<String, TerminalCardDraft>,
    typed: Typed,
}

#[derive(Debug, Clone, Default)]
pub struct TerminalCardDraft {
    pub handover_open: bool,
    pub error: Option<String>,
    pub busy: bool,
    sent: Option<RunCommand>,
}

const ENV_NAME: &str = "name";
const ENV_VALUE: &str = "value";

fn sanitize_command(command: &RunCommand) -> RunCommand {
    let mut kept = command.clone();
    if let RunCommand::HandOverTerminalEnv { body, .. } = &mut kept {
        body.value.clear();
    }
    kept
}

fn terminal_card_of(command: &RunCommand) -> Option<&str> {
    match command {
        RunCommand::StartTerminalCard { id, .. }
        | RunCommand::EndTerminalCard { id }
        | RunCommand::CloseTerminalCard { id, .. }
        | RunCommand::HandOverTerminalEnv { id, .. } => Some(id),
        _ => None,
    }
}

pub fn terminal_card_session_id(card: &TerminalCard) -> Option<&str> {
    match &card.state {
        TerminalCardStatus::Live { terminal_id }
        | TerminalCardStatus::Reconnecting { terminal_id }
            if !terminal_id.is_empty() =>
        {
            Some(terminal_id.as_str())
        }
        TerminalCardStatus::Ended { .. } if card.action.is_some() => {
            card.action_terminal_id.as_deref()
        }
        _ => None,
    }
}

impl AppState {
    pub fn terminal_card(&self, id: &str) -> Option<&TerminalCard> {
        self.features
            .settings
            .terminal_cards
            .iter()
            .find(|card| card.id == id)
    }

    pub fn terminal_card_draft(&self, id: &str) -> TerminalCardDraft {
        self.features
            .cards
            .terminal
            .drafts
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn terminal_env_name(&self, card_id: &str) -> &str {
        self.features
            .cards
            .terminal
            .typed
            .0
            .get(&(card_id.to_string(), ENV_NAME.to_string()))
            .map_or("", String::as_str)
    }

    pub fn terminal_env_value(&self, card_id: &str) -> &str {
        self.features
            .cards
            .terminal
            .typed
            .0
            .get(&(card_id.to_string(), ENV_VALUE.to_string()))
            .map_or("", String::as_str)
    }

    pub fn terminal_card_busy(&self, card_id: &str) -> bool {
        let Some(draft) = self.features.cards.terminal.drafts.get(card_id) else {
            return false;
        };
        if let Some(sent) = draft.sent.as_ref() {
            if self.is_loading(sent.clone()) {
                return true;
            }
        }
        draft.busy
    }

    pub fn terminal_card_error(&self, card: &TerminalCard) -> Option<String> {
        let draft = self.features.cards.terminal.drafts.get(&card.id);
        if let Some(error) = draft.and_then(|d| d.error.as_ref()) {
            return Some(error.clone());
        }
        if let Some(error) = card.error.as_deref().filter(|s| !s.is_empty()) {
            return Some(error.to_string());
        }
        draft
            .and_then(|d| d.sent.as_ref())
            .and_then(|cmd| self.load_error(cmd.clone()).map(str::to_string))
    }

    pub(crate) fn terminal_field_value(&self, id: &str) -> Option<&str> {
        if let Some(card_id) = crate::fields::parse_terminal_env_name_field(id) {
            return Some(self.terminal_env_name(card_id));
        }
        if let Some(card_id) = crate::fields::parse_terminal_env_value_field(id) {
            return Some(self.terminal_env_value(card_id));
        }
        None
    }

    pub(crate) fn type_in_terminal_card_field(&mut self, field: &str, text: String) -> bool {
        let parsed = if let Some(card_id) = crate::fields::parse_terminal_env_name_field(field) {
            Some((card_id.to_string(), ENV_NAME.to_string()))
        } else {
            crate::fields::parse_terminal_env_value_field(field)
                .map(|card_id| (card_id.to_string(), ENV_VALUE.to_string()))
        };
        let Some((card_id, name)) = parsed else {
            return false;
        };
        self.features
            .cards
            .terminal
            .typed
            .0
            .insert((card_id.clone(), name), text);
        if let Some(draft) = self.features.cards.terminal.drafts.get_mut(&card_id) {
            draft.error = None;
        }
        true
    }

    pub(crate) fn wipe_terminal_env_value(&mut self, card_id: &str) {
        self.features
            .cards
            .terminal
            .typed
            .0
            .remove(&(card_id.to_string(), ENV_VALUE.to_string()));
        self.features
            .shell
            .fields
            .remove(&terminal_env_value_field(card_id));
    }

    pub(crate) fn wipe_terminal_env_name(&mut self, card_id: &str) {
        self.features
            .cards
            .terminal
            .typed
            .0
            .remove(&(card_id.to_string(), ENV_NAME.to_string()));
        self.features
            .shell
            .fields
            .remove(&terminal_env_name_field(card_id));
    }

    pub(crate) fn forget_terminal_card_draft(&mut self, card_id: &str) {
        self.wipe_terminal_env_value(card_id);
        self.wipe_terminal_env_name(card_id);
        let cards = &mut self.features.cards.terminal;
        cards.drafts.remove(card_id);
        cards.typed.0.retain(|(id, _), _| id != card_id);
    }

    pub(crate) fn prune_terminal_card_drafts(&mut self) {
        let valid_ids: HashSet<String> = self
            .features
            .settings
            .terminal_cards
            .iter()
            .map(|card| card.id.clone())
            .collect();
        let cards = &mut self.features.cards.terminal;
        cards.drafts.retain(|id, _| valid_ids.contains(id));
        cards.typed.0.retain(|(id, _), _| valid_ids.contains(id));
    }

    fn terminal_card_edit(&mut self, card_id: &str) -> &mut TerminalCardDraft {
        self.features
            .cards
            .terminal
            .drafts
            .entry(card_id.to_string())
            .or_default()
    }

    fn terminal_card_send(&mut self, card_id: &str, command: RunCommand) -> Option<BackendEffect> {
        if self.terminal_card_busy(card_id) {
            return None;
        }
        let kept = sanitize_command(&command);
        let effect = self.request(command)?;
        let draft = self.terminal_card_edit(card_id);
        draft.sent = Some(kept);
        draft.busy = true;
        draft.error = None;
        Some(effect)
    }

    pub(crate) fn open_terminal_for_target(
        &mut self,
        target: TerminalTarget,
    ) -> Option<BackendEffect> {
        self.request(RunCommand::CreateTerminalCard {
            body: CreateTerminalCardReq {
                target,
                title: None,
                reason: None,
                command: None,
                block: None,
                source_task_id: None,
                open_in_deck: false,
                start_immediately: true,
                cols: Some(80),
                rows: Some(24),
            },
        })
    }

    pub(crate) fn task_terminal_target(&self, task_id: &str) -> (TerminalTarget, String) {
        let task = self.task_by_id(task_id);
        let node_id = task
            .and_then(|t| t.node_id.as_deref().or(t.requested_node_id.as_deref()))
            .map(str::trim)
            .filter(|n| {
                !n.is_empty()
                    && !n.eq_ignore_ascii_case("local")
                    && !n.eq_ignore_ascii_case("auto")
            });
        match node_id {
            Some(id) => {
                let name = task
                    .and_then(|t| t.node_name.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        self.workers
                            .iter()
                            .find(|w| w.id == id)
                            .map(|w| w.name.clone())
                    })
                    .unwrap_or_else(|| id.to_string());
                (
                    TerminalTarget::Worker {
                        node_id: id.to_string(),
                    },
                    name,
                )
            }
            None => (TerminalTarget::Local, "This Mac".to_string()),
        }
    }

    pub(crate) fn open_demo_terminal_card(
        &mut self,
        task_id: &str,
        reason: &str,
        command: Option<String>,
    ) {
        if let Some(existing) = self
            .features
            .settings
            .terminal_cards
            .iter()
            .find(|card| {
                card.origin == roger_protocol::TerminalCardOrigin::Agent
                    && card.source_task_id.as_deref() == Some(task_id)
                    && card.command == command
                    && !matches!(
                        card.state,
                        TerminalCardStatus::Ended { .. } | TerminalCardStatus::Unknown
                    )
            })
            .map(|c| c.id.clone())
        {
            self.select_terminal_card(&existing);
            return;
        }
        let (target, machine_name) = self.task_terminal_target(task_id);
        let source_title = self
            .task_by_id(task_id)
            .map(|t| t.title.clone())
            .filter(|t| !t.trim().is_empty());
        let now = self.now_iso();
        let seq = self.features.settings.terminal_cards.len() + 1;
        let card_id = format!("tcard-demo-{seq}");
        let terminal_id = format!("term-demo-{seq}");
        let card = TerminalCard {
            id: card_id.clone(),
            target,
            machine_name,
            account: None,
            reason: reason.to_string(),
            command,
            source_task_id: Some(task_id.to_string()),
            source_title,
            block: None,
            folder: None,
            state: TerminalCardStatus::Live {
                terminal_id: terminal_id.clone(),
            },
            error: None,
            handed_over_keys: Vec::new(),
            expected_keys: Vec::new(),
            passed_keys: Vec::new(),
            title: None,
            origin: roger_protocol::TerminalCardOrigin::Agent,
            action: None,
            action_state: None,
            action_terminal_id: None,
            created_at: now.clone(),
            updated_at: now,
        };
        self.receive_terminal_card(card);
        self.select_terminal_card(&card_id);
    }

    pub(crate) fn open_decision_option_terminal(
        &mut self,
        decision_id: &str,
        option_id: &str,
    ) -> Option<BackendEffect> {
        let decision = self.decision_by_id(decision_id)?.clone();
        let option = decision
            .options
            .iter()
            .chain(decision.questions.iter().flat_map(|q| q.options.iter()))
            .find(|opt| opt.id == option_id)?
            .clone();
        let action = option.terminal_action()?;
        if self.connection.is_demo() {
            self.open_demo_terminal_card(&decision.task_id, &option.label, action.command);
            return None;
        }
        let (target, _) = self.task_terminal_target(&decision.task_id);
        let command = RunCommand::CreateTerminalCard {
            body: CreateTerminalCardReq {
                target,
                title: Some(roger_protocol::terminal_title_from(&option.label)),
                reason: Some(option.label),
                command: action.command,
                block: None,
                source_task_id: Some(decision.task_id),
                open_in_deck: true,
                start_immediately: true,
                cols: Some(80),
                rows: Some(24),
            },
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        self.request(command)
    }

    pub(crate) fn run_code_block(
        &mut self,
        origin: BlockOrigin,
        lang: String,
        code: String,
        target: TerminalTarget,
    ) -> Option<BackendEffect> {
        let command = RunCommand::CreateTerminalCard {
            body: CreateTerminalCardReq {
                target,
                title: None,
                reason: Some("Run a code block".to_string()),
                command: None,
                block: Some(Box::new(BlockRun {
                    delivery: delivery_for(&code),
                    code,
                    lang,
                    origin,
                })),
                source_task_id: None,
                open_in_deck: false,
                start_immediately: true,
                cols: Some(80),
                rows: Some(24),
            },
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        self.request(command)
    }

    pub(crate) fn select_terminal_card(&mut self, card_id: &str) {
        let deck_id = format!("terminal_card:{card_id}");
        self.settings_open = false;
        self.canvas_mode = CanvasMode::Cards;
        self.plan_step = 0;
        self.decision_discuss_open = false;
        self.close_card_menus();
        let cards = self.deck_cards();
        if let Some(index) = cards.iter().position(|card| card.id == deck_id) {
            self.selected_deck_index = index;
            self.features.cards.viewed_card = Some((deck_id, index));
        } else if self
            .terminal_card(card_id)
            .is_some_and(|card| card.action.is_some())
        {
            self.show_action_terminal(card_id);
        }
    }

    pub(crate) fn apply_terminal_card(
        &mut self,
        card_id: &str,
        action: TerminalCardAction,
    ) -> Option<BackendEffect> {
        let card = self.terminal_card(card_id)?.clone();
        let id = card.id.clone();
        match action {
            TerminalCardAction::Start => {
                let command = RunCommand::StartTerminalCard {
                    id: id.clone(),
                    body: StartTerminalCardReq {
                        cols: Some(80),
                        rows: Some(24),
                    },
                };
                return self.terminal_card_send(&id, command);
            }
            TerminalCardAction::End => {
                let command = RunCommand::EndTerminalCard { id: id.clone() };
                return self.terminal_card_send(&id, command);
            }
            TerminalCardAction::Done => {
                let command = RunCommand::CloseTerminalCard {
                    id: id.clone(),
                    body: CloseTerminalCardReq {
                        outcome: TerminalCardCloseOutcome::Done,
                    },
                };
                let effect = self.terminal_card_send(&id, command);
                self.wipe_terminal_env_value(&id);
                return effect;
            }
            TerminalCardAction::Dismiss => {
                let command = RunCommand::CloseTerminalCard {
                    id: id.clone(),
                    body: CloseTerminalCardReq {
                        outcome: TerminalCardCloseOutcome::Dismissed,
                    },
                };
                let effect = self.terminal_card_send(&id, command);
                self.wipe_terminal_env_value(&id);
                return effect;
            }
            TerminalCardAction::ToggleHandOver => {
                let next_open = !self.terminal_card_draft(&id).handover_open;
                let draft = self.terminal_card_edit(&id);
                draft.handover_open = next_open;
                draft.error = None;
                if next_open {
                    let current_name = self.terminal_env_name(&id).trim().to_string();
                    if current_name.is_empty()
                        && card
                            .command
                            .as_deref()
                            .is_some_and(|cmd| cmd.contains("bw unlock"))
                    {
                        self.features.cards.terminal.typed.0.insert(
                            (id.clone(), ENV_NAME.to_string()),
                            "BW_SESSION".to_string(),
                        );
                    }
                } else {
                    self.wipe_terminal_env_value(&id);
                }
            }
            TerminalCardAction::SubmitHandOver => {
                let name = self.terminal_env_name(&id).trim().to_string();
                let value = self.terminal_env_value(&id).trim().to_string();
                if name.is_empty() {
                    self.terminal_card_edit(&id).error =
                        Some("Variable name is required.".to_string());
                    return None;
                }
                if value.is_empty() {
                    self.terminal_card_edit(&id).error = Some("Value is required.".to_string());
                    return None;
                }
                let command = RunCommand::HandOverTerminalEnv {
                    id: id.clone(),
                    body: HandOverTerminalEnvReq { name, value },
                };
                let effect = self.terminal_card_send(&id, command)?;
                self.wipe_terminal_env_value(&id);
                return Some(effect);
            }
        }
        None
    }

    pub(crate) fn clear_terminal_card_busy(&mut self, card_id: &str) {
        if let Some(draft) = self.features.cards.terminal.drafts.get_mut(card_id) {
            draft.busy = false;
            draft.sent = None;
        }
    }

    pub(crate) fn terminal_card_replied(&mut self, card: TerminalCard) {
        if let Some(draft) = self.features.cards.terminal.drafts.get_mut(&card.id) {
            draft.error = None;
            draft.busy = false;
            draft.sent = None;
        }
        self.receive_terminal_card(card);
    }

    pub(crate) fn terminal_card_handover_replied(&mut self, card: TerminalCard, env_name: &str) {
        let machine = if card.machine_name.trim().is_empty() {
            "this machine".to_string()
        } else {
            card.machine_name.clone()
        };
        let card_id = card.id.clone();
        self.wipe_terminal_env_value(&card_id);
        self.wipe_terminal_env_name(&card_id);
        if let Some(draft) = self.features.cards.terminal.drafts.get_mut(&card_id) {
            draft.handover_open = false;
            draft.error = None;
            draft.busy = false;
            draft.sent = None;
        }
        self.receive_terminal_card(card);
        self.set_success_toast(format!("Shared {env_name} with agents on {machine}"));
    }

    pub(crate) fn terminal_card_failed(&mut self, command: &RunCommand, message: &str) -> bool {
        let Some(id) = terminal_card_of(command).map(str::to_string) else {
            return false;
        };
        if self.terminal_card(&id).is_none() {
            return false;
        }
        let draft = self.terminal_card_edit(&id);
        draft.error = Some(message.to_string());
        draft.busy = false;
        draft.sent = None;
        true
    }
}
