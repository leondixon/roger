use crate::features::model_switch::same_model;
use crate::logic::integrations::engine_setup::TierId;
use crate::logic::integrations::model_presets::{builtin_model_presets, ResolvedPreset};
use crate::logic::integrations::models::{
    format_task_model_label, is_antigravity_detected, is_claude_detected,
};
use crate::logic::plan::plan_card::{
    can_offer_build_model, is_plan_decision, BuildModelChoice, DEFAULT_STAGE2_BUILD_AGENT,
    DEFAULT_STAGE2_BUILD_MODEL,
};
use crate::logic::threads::build_copy::describe_build;
use crate::logic::threads::routing_feedback::slot_configured;
use crate::AppState;
use roger_core::CardRouting;
use roger_protocol::{
    OrchDecision, OrchDecisionOption, OrchTask, RoutingPick, RoutingSlot, TierChoice,
};

pub const ROUTING_MENU: &str = "card-routing-menu";
pub const ROUTING_PILL: &str = "card-routing-pill";

const KEEP: &str = "Keep current";
const SETTINGS: &str = "Current settings";
const BUILD: &str = "Build model";
const BUILTIN_ORDER: [&str; 3] = ["builtin:claude", "builtin:gemini", "builtin:hybrid"];
const PROMISED: &str = "Your answer switches model";

#[derive(Debug, Clone, PartialEq)]
pub struct RoutingRow {
    pub id: String,
    pub name: String,
    pub hint: String,
    pub checked: bool,
    pub blocked: Option<String>,
    pub routing: Option<CardRouting>,
}

#[derive(Debug, Clone, PartialEq)]
enum Chosen {
    Keep,
    Build(TierChoice),
    Pick { pick: RoutingPick, to: TierChoice },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardRoutingOffer {
    chosen: Chosen,
    pub name: String,
    pub detail: String,
    pub note: Option<String>,
    pub switch_name: Option<String>,
    pub blocked: Option<String>,
    pub presets: Vec<RoutingRow>,
    pub slots: Vec<RoutingRow>,
}

impl CardRoutingOffer {
    pub(crate) fn sent(self) -> (Option<TierChoice>, Option<RoutingPick>) {
        match self.chosen {
            Chosen::Keep => (None, None),
            Chosen::Build(to) => (Some(to), None),
            Chosen::Pick { pick, .. } => (None, Some(pick)),
        }
    }
}

impl AppState {
    pub(super) fn option_offers_routing(&self, decision_id: &str, option_id: Option<&str>) -> bool {
        self.decision_by_id(decision_id).is_some_and(|decision| {
            all_options(decision).any(|o| Some(o.id.as_str()) == option_id && o.routing.is_some())
        })
    }

    fn answered_routing(&self, decision: &OrchDecision) -> Option<RoutingPick> {
        let answers = self.answers(&decision.id);
        let picked = |id: &str, options: &[OrchDecisionOption]| {
            let answer = answers.get(id).filter(|answer| !answer.is_custom())?;
            let option = options.iter().find(|o| o.id == answer.option_id)?;
            option.routing.clone()
        };
        picked(&decision.id, &decision.options).or_else(|| {
            let mut questions = decision.questions.iter();
            questions.find_map(|q| picked(&q.id, &q.options))
        })
    }

    fn slot_choice(&self, preset: Option<&ResolvedPreset>, slot: RoutingSlot) -> TierChoice {
        let tier = TierId::from_routing_slot(slot);
        if let Some(preset) = preset {
            return tier.choice(&preset.choices).clone();
        }
        let limits = self.features.settings.provider_limits.as_ref();
        if let Some(limits) = limits.filter(|limits| limits.active_profile != "all") {
            return tier.choice(&limits.effective).clone();
        }
        let settings = self.settings.clone().unwrap_or_default();
        let (agent, model) = slot_configured(slot, &settings);
        TierChoice {
            agent: agent.to_string(),
            model: model.to_string(),
        }
    }

    fn card_presets(&self) -> Vec<ResolvedPreset> {
        let mut known = self.model_presets();
        for builtin in builtin_model_presets(None, None) {
            if !known.iter().any(|preset| preset.id == builtin.id) {
                known.push(builtin);
            }
        }
        known.sort_by_key(|preset| {
            let place = BUILTIN_ORDER.iter().position(|id| *id == preset.id);
            place.unwrap_or(BUILTIN_ORDER.len())
        });
        known
    }

    pub fn plan_build_model(&self, decision: &OrchDecision) -> Option<TierChoice> {
        if !is_plan_decision(decision) {
            return None;
        }
        let task = self.task_by_id(&decision.task_id);
        let limits = self.features.settings.provider_limits.as_ref();
        let fallback = limits.filter(|limits| limits.active_profile != "all");
        let configured = fallback.map_or_else(
            || {
                let settings = self.settings.clone().unwrap_or_default();
                TierChoice {
                    agent: settings.orchestration_medium_agent,
                    model: settings.orchestration_medium_model,
                }
            },
            |limits| limits.effective.medium.clone(),
        );
        let or = |value: &str, default: &str| match value.trim() {
            "" => default.to_string(),
            value => value.to_string(),
        };
        let build = TierChoice {
            agent: or(&configured.agent, DEFAULT_STAGE2_BUILD_AGENT),
            model: or(&configured.model, DEFAULT_STAGE2_BUILD_MODEL),
        };
        let models = self.features.settings.models.as_ref();
        let integrations = self.features.settings.integrations.as_ref();
        let offered = can_offer_build_model(
            BuildModelChoice {
                is_plan: true,
                current_model: task.map_or("", |t| t.model.as_str()),
                current_agent_id: task.map_or("", |t| t.agent_id.as_str()),
                target_model: Some(&build.model),
                target_agent_id: Some(&build.agent),
            },
            is_antigravity_detected(models, &self.agents, integrations),
            is_claude_detected(models, &self.agents, integrations),
        );
        offered.then_some(build)
    }

    pub fn card_routing(&self, decision: &OrchDecision) -> Option<CardRoutingOffer> {
        let task = self.task_by_id(&decision.task_id)?;
        if !decision.takes_routing(task.work_key.as_deref()) {
            return None;
        }
        let presets = self.card_presets();
        let thread_slot = self.routing_tier_of(task).unwrap_or_default();
        let promised = self.answered_routing(decision);
        let build = self.plan_build_model(decision);
        let manual = self.decision_draft(&decision.id).and_then(|d| d.routing.clone());
        let pick = match (&manual, &promised) {
            (Some(CardRouting::Pick(pick)), _) => Some(pick.clone()),
            (_, promised) => promised.clone(),
        };
        let models = self.features.settings.models.as_ref();
        let label = |model: &str| format_task_model_label(model, models);
        let current = TierChoice {
            agent: task.agent_id.clone(),
            model: task.model.clone(),
        };
        let current_label = match label(&task.model) {
            label if label.is_empty() => "current model".to_string(),
            label => label,
        };

        let preset = pick.as_ref().and_then(|p| p.preset.as_deref()).map(|name| (name, find_preset(&presets, name)));
        let chosen = match (&pick, manual, &build) {
            (Some(pick), ..) => Chosen::Pick {
                to: self.slot_choice(
                    preset.and_then(|(_, found)| found),
                    pick.slot.unwrap_or(thread_slot),
                ),
                pick: pick.clone(),
            },
            (None, None, Some(build)) => Chosen::Build(build.clone()),
            _ => Chosen::Keep,
        };
        let slot = match (&chosen, &pick) {
            (Chosen::Build(_), _) => RoutingSlot::Medium,
            (_, Some(pick)) => pick.slot.unwrap_or(thread_slot),
            _ => thread_slot,
        };
        let preset_name = match preset {
            Some((name, found)) => found.map_or(name, |p| p.name.as_str()).to_string(),
            None => SETTINGS.to_string(),
        };
        let unknown = preset.filter(|(_, found)| found.is_none()).map(|(name, _)| {
            format!("There is no preset called {name}")
        });
        let to = match &chosen {
            Chosen::Keep => None,
            Chosen::Build(to) | Chosen::Pick { to, .. } => Some(to),
        };
        let switches = to.filter(|to| unknown.is_none() && !same_model(to, &current));
        let blocked = unknown.or_else(|| {
            let to = switches.filter(|_| matches!(chosen, Chosen::Pick { .. }))?;
            self.model_blocked(task, &to.agent)
        });
        let name = match &chosen {
            Chosen::Keep => KEEP.to_string(),
            Chosen::Build(_) => BUILD.to_string(),
            Chosen::Pick { .. } => format!("{preset_name} · {}", slot.label()),
        };
        let switch_name = switches
            .filter(|_| matches!(chosen, Chosen::Pick { .. }))
            .map(|to| match preset {
                Some(_) => preset_name.clone(),
                None => label(&to.model),
            });
        let detail = match switches {
            Some(to) => format!("{}, was {current_label}", label(&to.model)),
            None => current_label,
        };
        let note = switches.map(|to| describe_build(&to.model, models).card_description);

        let picked_slot = pick.as_ref().and_then(|p| p.slot);
        let picked_preset = pick.as_ref().and_then(|p| p.preset.clone());
        let row = |id: String, name: &str, to: TierChoice, checked: bool, pick: RoutingPick| {
            let blocked = (!same_model(&to, &current))
                .then(|| self.model_blocked(task, &to.agent))
                .flatten();
            RoutingRow {
                id,
                name: name.to_string(),
                hint: label(&to.model),
                checked,
                blocked,
                routing: Some(CardRouting::Pick(pick)),
            }
        };
        let promise = promised.is_some().then(|| PROMISED.to_string());
        let mut preset_rows = Vec::new();
        if let Some(build) = &build {
            preset_rows.push(RoutingRow {
                id: "card-routing-preset-build".to_string(),
                name: BUILD.to_string(),
                hint: label(&build.model),
                checked: matches!(chosen, Chosen::Build(_)),
                blocked: promise.clone(),
                routing: None,
            });
        }
        preset_rows.push(RoutingRow {
            id: "card-routing-preset-keep".to_string(),
            name: KEEP.to_string(),
            hint: label(&task.model),
            checked: chosen == Chosen::Keep,
            blocked: promise,
            routing: Some(CardRouting::KeepCurrent),
        });
        let at = picked_slot.unwrap_or(thread_slot);
        preset_rows.push(row(
            "card-routing-preset-settings".to_string(),
            SETTINGS,
            self.slot_choice(None, at),
            pick.is_some() && preset.is_none(),
            RoutingPick {
                preset: None,
                slot: picked_slot,
            },
        ));
        for known in &presets {
            let found = preset.and_then(|(_, found)| found);
            preset_rows.push(row(
                format!("card-routing-preset-{}", known.id),
                &known.name,
                self.slot_choice(Some(known), at),
                found.is_some_and(|found| found.id == known.id),
                RoutingPick {
                    preset: Some(known.id.clone()),
                    slot: picked_slot,
                },
            ));
        }
        let slots = RoutingSlot::WORKER_SLOTS
            .into_iter()
            .map(|option| {
                row(
                    format!("card-routing-slot-{}", option.as_str()),
                    option.label(),
                    self.slot_choice(preset.and_then(|(_, found)| found), option),
                    chosen != Chosen::Keep && option == slot,
                    RoutingPick {
                        preset: picked_preset.clone(),
                        slot: Some(option),
                    },
                )
            })
            .collect();
        Some(CardRoutingOffer {
            chosen,
            name,
            detail,
            note,
            switch_name,
            blocked,
            presets: preset_rows,
            slots,
        })
    }

    pub(crate) fn routed_model_label(&self, task: &OrchTask, pick: &RoutingPick) -> String {
        let slot = pick.slot.or_else(|| self.routing_tier_of(task)).unwrap_or_default();
        let presets = self.card_presets();
        let preset = pick.preset.as_deref().and_then(|name| find_preset(&presets, name));
        let to = self.slot_choice(preset, slot);
        format_task_model_label(&to.model, self.features.settings.models.as_ref())
    }
}

fn all_options(decision: &OrchDecision) -> impl Iterator<Item = &OrchDecisionOption> {
    let asked = decision.questions.iter().flat_map(|q| &q.options);
    decision.options.iter().chain(asked)
}

fn find_preset<'a>(presets: &'a [ResolvedPreset], name: &str) -> Option<&'a ResolvedPreset> {
    let name = name.trim();
    let mut all = presets.iter();
    all.find(|p| p.id == name || p.name.eq_ignore_ascii_case(name))
}
