use super::dock::{Awaited, ModelDraft, ModelMenuTarget};
use crate::logic::integrations::build_team::{
    agent_for_model, parse_build_team, ANTIGRAVITY_AGENT, CLAUDE_AGENT,
};
use crate::logic::integrations::engine_setup::TierId;
use crate::logic::integrations::models::format_task_model_label;
use crate::logic::integrations::provider_limits::format_limit_reset;
use crate::{AppState, BackendEffect};
use roger_core::{AnchorTo, UiCommand};
use roger_protocol::{
    is_model_pinned, ModelChange, ModelChangeCause, ModelSwitchWhen, OrchTask, OrchTaskStatus,
    RoutingSlot, SetupEngineState, SwitchTaskModelBody, SwitchTaskModelResponse, TaskCommand,
    TierChoice,
};

pub const MODEL_MENU: &str = "inspector-model-menu";
pub const MODEL_PILL: &str = "inspector-routing-pill";

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub value: String,
    pub label: String,
    pub presets: Vec<String>,
    pub blocked: Option<String>,
    pub sends_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelMenu {
    pub current: ModelRow,
    pub slot: Option<RoutingSlot>,
    pub slot_picks: Vec<ModelRow>,
    pub others: Vec<ModelRow>,
    pub pinned: bool,
    pub locked: Option<&'static str>,
}

fn agent_key(agent: &str) -> String {
    let key = agent.trim().to_ascii_lowercase();
    if key == "claude-cli" {
        CLAUDE_AGENT.to_string()
    } else {
        key
    }
}

fn choice_value(agent: &str, model: &str) -> String {
    format!("{}::{}", agent_key(agent), model.trim())
}

fn same_choice(a: &str, b: &str) -> bool {
    let parts = |value: &str| {
        let (agent, model) = value.split_once("::").unwrap_or(("", value));
        (agent_key(agent), model.trim().to_ascii_lowercase())
    };
    parts(a) == parts(b)
}

pub(crate) fn same_model(a: &TierChoice, b: &TierChoice) -> bool {
    same_choice(
        &choice_value(&a.agent, &a.model),
        &choice_value(&b.agent, &b.model),
    )
}

fn task_agent(task: &OrchTask) -> String {
    let agent = task.agent_id.trim();
    if agent.is_empty() {
        agent_for_model(&task.model).to_string()
    } else {
        agent_key(agent)
    }
}

pub fn is_turn_running(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
    )
}

fn locked_reason(status: OrchTaskStatus) -> Option<&'static str> {
    match status {
        OrchTaskStatus::Shipping => Some("Thread is shipping"),
        OrchTaskStatus::Cancelled => Some("Thread was cancelled"),
        _ => None,
    }
}

impl AppState {
    pub fn task_model_changes(&self, task_id: &str) -> &[ModelChange] {
        self.model_changes.get(task_id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn record_model_change(&mut self, task_id: String, change: ModelChange) {
        let changes = self.model_changes.entry(task_id).or_default();
        match changes
            .iter_mut()
            .find(|known| !change.id.is_empty() && known.id == change.id)
        {
            Some(known) => *known = change,
            None => changes.push(change),
        }
    }

    pub fn provider_name(&self, agent: &str) -> String {
        match agent_key(agent).as_str() {
            CLAUDE_AGENT => "Claude".to_string(),
            ANTIGRAVITY_AGENT => "Antigravity".to_string(),
            key => self
                .agents
                .iter()
                .find(|known| agent_key(&known.id) == key)
                .map(|known| known.name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or(key)
                .to_string(),
        }
    }

    pub(crate) fn model_blocked(&self, task: &OrchTask, agent: &str) -> Option<String> {
        let key = agent_key(agent);
        let engine = self
            .features
            .setup
            .status
            .iter()
            .flat_map(|status| &status.engines)
            .find(|engine| agent_key(&engine.id) == key);
        let runs_remotely = task.node_id.as_deref().is_some_and(|id| id != "local");
        let engine_reason = engine.filter(|_| !runs_remotely).and_then(|engine| match engine.state {
            SetupEngineState::NotInstalled => Some("Not installed"),
            SetupEngineState::NeedsSignIn => Some("Not signed in"),
            SetupEngineState::NeedsRuntime => Some("Needs setup"),
            SetupEngineState::Error => Some("Not working"),
            SetupEngineState::Ready | SetupEngineState::Unknown => None,
        });
        if let Some(reason) = engine_reason {
            return Some(reason.to_string());
        }
        if let Some(known) = self.agents.iter().find(|known| agent_key(&known.id) == key) {
            if !known.enabled {
                return Some("Turned off".to_string());
            }
            if !known.available && !runs_remotely {
                return Some("Not installed".to_string());
            }
        }
        if let Some(limits) = &self.features.settings.provider_limits {
            let limit = match key.as_str() {
                CLAUDE_AGENT => Some(&limits.claude),
                ANTIGRAVITY_AGENT => Some(&limits.antigravity),
                _ => None,
            };
            if let Some(limit) = limit.filter(|limit| limit.exhausted) {
                let reset = format_limit_reset(
                    limit.resets_at.as_deref(),
                    self.now_ms,
                    self.utc_offset_minutes,
                );
                return Some(reset.map_or_else(
                    || "At limit".to_string(),
                    |reset| format!("At limit until {reset}"),
                ));
            }
        }
        let worker = task
            .node_id
            .as_deref()
            .and_then(|id| self.workers.iter().find(|worker| worker.id == id))
            .filter(|worker| !worker.capabilities.agents.is_empty())?;
        let found = worker
            .capabilities
            .agents
            .iter()
            .find(|known| agent_key(&known.id) == key);
        match found {
            Some(found) if found.available && found.logged_in => None,
            Some(found) if found.available => Some(format!("Not signed in on {}", worker.name)),
            _ => Some(format!("Not on {}", worker.name)),
        }
    }

    fn model_row(
        &self,
        task: &OrchTask,
        choices: &[(String, String)],
        agent: &str,
        model: &str,
    ) -> ModelRow {
        let value = choice_value(agent, model);
        let label = choices
            .iter()
            .find(|(known, _)| same_choice(known, &value))
            .map_or_else(
                || format_task_model_label(model, self.features.settings.models.as_ref()),
                |(_, label)| label.clone(),
            );
        ModelRow {
            label,
            presets: Vec::new(),
            blocked: self.model_blocked(task, agent),
            sends_to: (agent_key(agent) != task_agent(task)).then(|| self.provider_name(agent)),
            value,
        }
    }

    pub fn model_menu(&self, task: &OrchTask) -> ModelMenu {
        let choices = self.routing_model_choices();
        let mut current = self.model_row(task, &choices, &task_agent(task), &task.model);
        let slot = self.routing_tier_of(task);
        let mut slot_picks: Vec<ModelRow> = Vec::new();
        if let Some(slot) = slot {
            for preset in self.model_presets() {
                let pick = TierId::from_routing_slot(slot).choice(&preset.choices);
                if pick.model.trim().is_empty() || parse_build_team(&pick.model).is_some() {
                    continue;
                }
                let row = self.model_row(task, &choices, &pick.agent, &pick.model);
                if same_choice(&row.value, &current.value) {
                    current.presets.push(preset.name);
                } else if let Some(known) = slot_picks
                    .iter_mut()
                    .find(|known| same_choice(&known.value, &row.value))
                {
                    known.presets.push(preset.name);
                } else {
                    slot_picks.push(ModelRow {
                        presets: vec![preset.name],
                        ..row
                    });
                }
            }
        }
        let others = choices
            .iter()
            .filter(|(value, _)| {
                !same_choice(value, &current.value)
                    && !slot_picks.iter().any(|row| same_choice(&row.value, value))
            })
            .filter_map(|(value, _)| value.split_once("::"))
            .filter(|(_, model)| parse_build_team(model).is_none())
            .map(|(agent, model)| self.model_row(task, &choices, agent, model))
            .collect();
        ModelMenu {
            current,
            slot,
            slot_picks,
            others,
            pinned: is_model_pinned(self.task_model_changes(&task.id)),
            locked: locked_reason(task.status),
        }
    }

    pub fn model_draft(&self, task_id: &str) -> Option<&ModelDraft> {
        self.features
            .dock
            .model_draft
            .as_ref()
            .filter(|draft| draft.task_id == task_id)
    }

    pub fn is_switching_model(&self, task_id: &str) -> bool {
        self.is_loading(TaskCommand::SwitchModel {
            task_id: task_id.to_string(),
            body: SwitchTaskModelBody::default(),
        })
    }

    pub(crate) fn open_model_menu(&mut self, task_id: String) -> BackendEffect {
        self.open_model_menu_at(task_id, MODEL_MENU.to_string(), MODEL_PILL.to_string())
    }

    pub(crate) fn open_model_menu_at(
        &mut self,
        task_id: String,
        menu_id: String,
        anchor_id: String,
    ) -> BackendEffect {
        self.features.dock.model_draft = None;
        if self.task_by_id(&task_id).is_none() {
            return BackendEffect::Ui(UiCommand::ClosePopover { id: menu_id });
        }
        self.features.dock.model_menu = Some(ModelMenuTarget {
            menu_id: menu_id.clone(),
            anchor_id: anchor_id.clone(),
        });
        BackendEffect::Ui(UiCommand::TogglePopover {
            id: menu_id,
            anchor: AnchorTo::Node(anchor_id),
        })
    }

    pub(crate) fn model_menu_back(&mut self) -> BackendEffect {
        self.features.dock.model_draft = None;
        self.reopen_model_menu()
    }

    pub(crate) fn pick_model(&mut self, task_id: String, choice: Option<String>) -> BackendEffect {
        self.features.dock.model_draft = Some(ModelDraft { task_id, choice });
        self.reopen_model_menu()
    }

    fn reopen_model_menu(&self) -> BackendEffect {
        let (menu_id, anchor_id) = match &self.features.dock.model_menu {
            Some(target) => (target.menu_id.clone(), target.anchor_id.clone()),
            None => (MODEL_MENU.to_string(), MODEL_PILL.to_string()),
        };
        BackendEffect::Ui(UiCommand::OpenPopover {
            id: menu_id,
            anchor: AnchorTo::Node(anchor_id),
        })
    }

    pub(crate) fn apply_model(
        &mut self,
        when: ModelSwitchWhen,
        continue_last: bool,
    ) -> Option<BackendEffect> {
        let draft = self.features.dock.model_draft.clone()?;
        if self.is_switching_model(&draft.task_id) {
            return None;
        }
        let choice = draft.choice.as_deref().and_then(|c| c.split_once("::"));
        let body = SwitchTaskModelBody {
            agent_id: choice.map(|(agent, _)| agent.to_string()),
            model: choice.map(|(_, model)| model.to_string()),
            when,
            continue_last,
        };
        if self.connection.is_demo() {
            self.features.dock.model_draft = None;
            let models = self.features.settings.models.as_ref();
            let label = choice.map_or_else(
                || "the routing default".to_string(),
                |(_, model)| format_task_model_label(model, models),
            );
            if let Some(task) = self.tasks.iter_mut().find(|t| t.id == draft.task_id) {
                let from_agent_id = task.agent_id.clone();
                let from_model = task.model.clone();
                let (to_agent_id, to_model, cause) = match choice {
                    Some((agent, model)) => (
                        agent.to_string(),
                        model.to_string(),
                        ModelChangeCause::User,
                    ),
                    None => (
                        from_agent_id.clone(),
                        from_model.clone(),
                        ModelChangeCause::RoutingDefault,
                    ),
                };
                let waits = when == ModelSwitchWhen::NextTurn && is_turn_running(task.status);
                if !waits {
                    task.agent_id = to_agent_id.clone();
                    task.model = to_model.clone();
                    task.preferred_agent_id = None;
                    task.preferred_model = None;
                }
                let change = ModelChange {
                    id: format!("demo-switch-{}", self.now_ms),
                    from_agent_id,
                    from_model,
                    to_agent_id,
                    to_model,
                    cause,
                    applied: !waits,
                    created_at: String::new(),
                };
                self.record_model_change(draft.task_id.clone(), change);
                self.bump_rev();
                if waits {
                    self.set_success_toast(format!("Switches to {label} after this turn"));
                } else {
                    self.set_success_toast(format!("Switched to {label}"));
                }
            } else {
                self.set_success_toast(format!("Switched to {label}"));
            }
            return None;
        }
        let effect = self.request(TaskCommand::SwitchModel {
            task_id: draft.task_id.clone(),
            body,
        })?;
        self.features
            .dock
            .awaiting
            .insert(draft.task_id, Awaited::SwitchModel);
        Some(effect)
    }

    pub(crate) fn announce_model_switch(&mut self, task_id: &str, reply: &SwitchTaskModelResponse) {
        if self.model_draft(task_id).is_some() {
            self.features.dock.model_draft = None;
        }
        let model = reply
            .change
            .as_ref()
            .map_or(&reply.task.model, |change| &change.to_model);
        let label = format_task_model_label(model, self.features.settings.models.as_ref());
        let waits = reply.change.as_ref().is_some_and(|change| !change.applied)
            && is_turn_running(reply.task.status);
        if waits {
            self.set_success_toast(format!("Switches to {label} after this turn"));
        } else {
            self.set_success_toast(format!("Switched to {label}"));
        }
    }
}
