use super::text::non_empty;
use crate::logic::integrations::build_team::{agent_for_model, parse_build_team};
use crate::logic::integrations::models::{
    format_compact_task_model_label, resolve_direct_build_model, DEFAULT_STAGE2_BUILD_AGENT,
    DEFAULT_STAGE2_BUILD_MODEL,
};
use roger_protocol::{AppSettings, IntegrationsModelsResponse, OrchTask, OrchTaskStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelTier {
    Sub,
    Main,
    Build,
    Chat,
    Modeling3d,
}

impl ModelTier {
    pub const ALL: [Self; 5] = [
        Self::Sub,
        Self::Main,
        Self::Build,
        Self::Chat,
        Self::Modeling3d,
    ];

    pub fn parse(raw: &str) -> Option<Self> {
        let tier = raw.trim().to_ascii_lowercase().replace('-', "_");
        Some(match tier.as_str() {
            "sub" => Self::Sub,
            "main" => Self::Main,
            "orchestrator_neon" | "build" => Self::Build,
            "chat" => Self::Chat,
            "modeling_3d" | "3d" | "3d_modeling" | "three_d" => Self::Modeling3d,
            _ => return None,
        })
    }

    /// why: has to match the backend's name.
    pub fn id(self) -> &'static str {
        match self {
            Self::Sub => "sub",
            Self::Main => "main",
            Self::Build => "orchestrator_neon",
            Self::Chat => "chat",
            Self::Modeling3d => "modeling_3d",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Sub => "Fast (sub)",
            Self::Main => "Specs (main)",
            Self::Build => "Build",
            Self::Chat => "Chat",
            Self::Modeling3d => "3D modeling",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Sub => "Lookups, triage, audits",
            Self::Main => "Plans, complex bugs",
            Self::Build => "Direct implementation",
            Self::Chat => "Slack questions, writing",
            Self::Modeling3d => "3D assets, meshes, geometry, Blender & procedural scenes",
        }
    }

    fn configured(self, settings: &AppSettings) -> (&str, &str) {
        let (agent, model, default_agent, default_model) = match self {
            Self::Sub => (
                &settings.orchestration_sub_agent,
                &settings.orchestration_sub_model,
                "claude",
                "sonnet-medium",
            ),
            Self::Main => (
                &settings.orchestration_main_agent,
                &settings.orchestration_main_model,
                "claude",
                "opus-high",
            ),
            Self::Build => (
                &settings.orchestration_build_agent,
                &settings.orchestration_build_model,
                DEFAULT_STAGE2_BUILD_AGENT,
                DEFAULT_STAGE2_BUILD_MODEL,
            ),
            Self::Chat => (
                &settings.orchestration_chat_agent,
                &settings.orchestration_chat_model,
                "agy",
                "gemini-4-helium-high",
            ),
            Self::Modeling3d => (
                &settings.orchestration_modeling_3d_agent,
                &settings.orchestration_modeling_3d_model,
                "claude",
                "opus-medium",
            ),
        };
        (
            non_empty(Some(agent)).unwrap_or(default_agent),
            non_empty(Some(model)).unwrap_or(default_model),
        )
    }

    fn configured_model(self, settings: &AppSettings) -> String {
        resolve_direct_build_model(self.configured(settings).1).to_lowercase()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutingReasonPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub reason: &'static str,
    pub suggested_tier: ModelTier,
}

pub const ROUTING_REASON_PRESETS: [RoutingReasonPreset; 4] = [
    RoutingReasonPreset {
        id: "lookup",
        label: "Simple lookup / triage",
        reason: "Simple lookup or triage — doesn't need deep reasoning",
        suggested_tier: ModelTier::Sub,
    },
    RoutingReasonPreset {
        id: "deep_reasoning",
        label: "Needs deeper reasoning",
        reason: "Complex or stateful task — needs deep reasoning on main tier",
        suggested_tier: ModelTier::Main,
    },
    RoutingReasonPreset {
        id: "overkill",
        label: "Overkill for small edit",
        reason: "Small mechanical tweak — fast sub tier is sufficient",
        suggested_tier: ModelTier::Sub,
    },
    RoutingReasonPreset {
        id: "direct_build",
        label: "Well-specced build",
        reason: "Explicit spec — route directly to the Build tier",
        suggested_tier: ModelTier::Build,
    },
];

pub fn format_routing_tier_label(tier: &str) -> &str {
    match ModelTier::parse(tier) {
        Some(tier) => tier.title(),
        None => non_empty(Some(tier)).unwrap_or("Custom"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingTierOption {
    pub tier: ModelTier,
    pub agent_id: String,
    pub model_id: String,
    pub compact_model_label: String,
    pub full_model_label: String,
}

pub fn resolve_configured_tier_options(
    settings: &AppSettings,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> [RoutingTierOption; 5] {
    ModelTier::ALL.map(|tier| {
        let (agent, model) = tier.configured(settings);
        let team = parse_build_team(model).filter(|_| tier == ModelTier::Build);
        // why: a build without a plan goes straight to the team's writer.
        let (agent_id, model_id) = match team {
            Some(team) => (agent_for_model(&team.writer).to_owned(), team.writer),
            None => (agent.to_owned(), model.to_owned()),
        };
        let (compact_model_label, full_model_label) =
            match format_compact_task_model_label(&model_id, provider_models) {
                Some(display) => (display.label, display.full_label),
                None => (model_id.clone(), model_id.clone()),
            };
        RoutingTierOption {
            tier,
            agent_id,
            model_id,
            compact_model_label,
            full_model_label,
        }
    })
}

pub fn infer_task_routing_tier(task: &OrchTask, settings: &AppSettings) -> Option<ModelTier> {
    if let Some(tier) = task.model_tier.as_deref().and_then(ModelTier::parse) {
        return Some(tier);
    }
    let model = task.model.trim().to_lowercase();
    if model.is_empty() {
        return None;
    }
    if model.contains("orchestrator") {
        return Some(ModelTier::Build);
    }
    let sub = ModelTier::Sub.configured_model(settings);
    let main = ModelTier::Main.configured_model(settings);
    let is_distinct = |tier: ModelTier| {
        let tier_model = tier.configured_model(settings);
        model == tier_model && tier_model != main && tier_model != sub
    };
    if is_distinct(ModelTier::Build) {
        Some(ModelTier::Build)
    } else if model == sub {
        Some(ModelTier::Sub)
    } else if model == main {
        Some(ModelTier::Main)
    } else if is_distinct(ModelTier::Modeling3d) {
        Some(ModelTier::Modeling3d)
    } else if model.contains("helium") || model.contains("haiku") {
        Some(ModelTier::Sub)
    } else {
        None
    }
}

pub fn pick_default_expected_tier(actual: Option<ModelTier>) -> ModelTier {
    match actual {
        Some(ModelTier::Sub | ModelTier::Build | ModelTier::Modeling3d) => ModelTier::Main,
        Some(ModelTier::Main | ModelTier::Chat) | None => ModelTier::Sub,
    }
}

pub fn can_switch_thread_model(status: OrchTaskStatus) -> bool {
    status == OrchTaskStatus::Running || default_switch_active_thread(status)
}

/// why: off for a running thread, so its turn is never interrupted by accident.
pub fn default_switch_active_thread(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::Queued | OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
    )
}

const MENU_PAD: f32 = 8.0;

pub fn clamp_context_menu_position(
    at: (f32, f32),
    menu_size: (f32, f32),
    viewport_size: (f32, f32),
) -> (f32, f32) {
    let clamp = |at: f32, menu: f32, viewport: f32| {
        at.min((viewport - menu - MENU_PAD).max(MENU_PAD))
            .max(MENU_PAD)
    };
    (
        clamp(at.0, menu_size.0, viewport_size.0),
        clamp(at.1, menu_size.1, viewport_size.1),
    )
}
