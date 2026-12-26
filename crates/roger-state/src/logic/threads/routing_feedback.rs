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

    /// The name the backend uses.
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

    pub fn short_title(self) -> &'static str {
        match self {
            Self::Sub => "Fast",
            Self::Main => "Specs",
            Self::Build => "Build",
            Self::Chat => "Chat",
            Self::Modeling3d => "3D",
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

/// The agent and model each tier runs on, in the order of `ModelTier::ALL`.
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

/// The tier a thread runs on: the one saved with it, or the one whose model it uses.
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

/// The tier first offered as the one the thread should have used.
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

/// The `(left, top)` that keeps a context menu opened at `at` inside the viewport.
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

#[cfg(test)]
mod tests {
    use super::super::testing::task;
    use super::*;
    use serde_json::{json, Value};

    fn settings(value: Value) -> AppSettings {
        serde_json::from_value(value).unwrap()
    }

    fn infer(model: &str, tier: Option<&str>, settings: &AppSettings) -> Option<ModelTier> {
        let task = task(
            "t",
            "running",
            json!({ "model": model, "model_tier": tier }),
        );
        infer_task_routing_tier(&task, settings)
    }

    #[test]
    fn tier_options_use_the_defaults_until_settings_change_them() {
        let options = resolve_configured_tier_options(&AppSettings::default(), None);
        assert_eq!(options.each_ref().map(|option| option.tier), ModelTier::ALL);
        // why: Orchestrator (Opus) only runs planned builds, so the direct Build tier stays on Sonnet.
        assert_eq!(
            options.each_ref().map(|option| option.model_id.as_str()),
            [
                "sonnet-medium",
                "opus-high",
                "sonnet-high",
                "gemini-4-helium-high",
                "opus-medium"
            ]
        );
        assert_eq!(options[4].agent_id, "claude");

        let options = resolve_configured_tier_options(
            &settings(json!({
                "orchestration_sub_agent": "agy",
                "orchestration_sub_model": "gemini-4-helium-xhigh",
                "orchestration_main_agent": "agy",
                "orchestration_main_model": "gemini-4-neon-high",
                "orchestration_build_agent": "agy",
                "orchestration_build_model": "gemini-pro-orchestrator-neon",
                "orchestration_chat_agent": "claude",
                "orchestration_chat_model": "sonnet-medium",
                "orchestration_modeling_3d_agent": "agy",
                "orchestration_modeling_3d_model": "gemini-4-neon-high"
            })),
            None,
        );
        assert_eq!(
            options[0].compact_model_label,
            "Gemini 4 Helium (Extra High)"
        );
        assert_eq!(options[1].compact_model_label, "Gemini 4 Neon (High)");
        assert_eq!(options[2].compact_model_label, "Orchestrator (Neon)");
        assert_eq!(options[3].model_id, "sonnet-medium");
        assert_eq!(options[4].compact_model_label, "Gemini 4 Neon (High)");
    }

    #[test]
    fn a_saved_tier_wins_over_the_model() {
        let settings = settings(json!({
            "orchestration_sub_model": "gemini-4-helium-xhigh",
            "orchestration_main_model": "gemini-4-neon-high",
            "orchestration_build_model": "sonnet-high"
        }));
        for (model, tier, expected) in [
            ("gemini-4-neon-high", Some("sub"), Some(ModelTier::Sub)),
            ("gemini-pro-orchestrator-neon", None, Some(ModelTier::Build)),
            ("sonnet-high", None, Some(ModelTier::Build)),
            ("gemini-4-helium-xhigh", None, Some(ModelTier::Sub)),
            ("gemini-4-neon-high", None, Some(ModelTier::Main)),
            ("gemini-4-carbon-high", None, None),
            ("", None, None),
        ] {
            assert_eq!(infer(model, tier, &settings), expected, "{model}");
        }
    }

    #[test]
    fn default_settings_keep_the_worker_tiers_apart() {
        for (model, tier, expected) in [
            ("sonnet-medium", None, ModelTier::Sub),
            ("sonnet-high", None, ModelTier::Build),
            ("opus-high", None, ModelTier::Main),
            ("opus-orchestrator-high", None, ModelTier::Build),
            ("opus-medium", None, ModelTier::Modeling3d),
            ("opus-high", Some("3d"), ModelTier::Modeling3d),
            ("opus-high", Some("3d_modeling"), ModelTier::Modeling3d),
            ("opus-high", Some("three_d"), ModelTier::Modeling3d),
            ("claude-haiku-5-5", None, ModelTier::Sub),
        ] {
            assert_eq!(
                infer(model, tier, &AppSettings::default()),
                Some(expected),
                "{model}"
            );
        }
    }

    #[test]
    fn a_build_without_a_plan_runs_on_the_writers_agent() {
        let team = "orchestrator:gemini-neon-high+sonnet-high";
        let settings = settings(json!({
            "orchestration_build_agent": "agy", "orchestration_build_model": team
        }));
        let build = &resolve_configured_tier_options(&settings, None)[2];
        assert_eq!(
            (build.agent_id.as_str(), build.model_id.as_str()),
            ("claude", "sonnet-high")
        );
        assert_eq!(infer(team, None, &settings), Some(ModelTier::Build));
    }

    #[test]
    fn suggests_another_tier_than_the_one_used() {
        for (actual, expected) in [
            (Some(ModelTier::Main), ModelTier::Sub),
            (Some(ModelTier::Sub), ModelTier::Main),
            (Some(ModelTier::Build), ModelTier::Main),
            (Some(ModelTier::Modeling3d), ModelTier::Main),
            (Some(ModelTier::Chat), ModelTier::Sub),
            (None, ModelTier::Sub),
        ] {
            assert_eq!(pick_default_expected_tier(actual), expected);
        }
    }

    #[test]
    fn switching_is_off_for_a_running_thread_and_on_for_a_waiting_one() {
        use OrchTaskStatus::*;
        for status in [Running, Queued, NeedsDecision, NeedsApproval] {
            assert!(can_switch_thread_model(status), "{status:?}");
            assert_eq!(default_switch_active_thread(status), status != Running);
        }
        for status in [Completed, Failed, Cancelled] {
            assert!(!can_switch_thread_model(status), "{status:?}");
        }
    }

    #[test]
    fn keeps_a_menu_inside_the_viewport() {
        let clamp = |at| clamp_context_menu_position(at, (200.0, 160.0), (1000.0, 800.0));
        assert_eq!(clamp((980.0, 760.0)), (792.0, 632.0));
        assert_eq!(clamp((-20.0, 2.0)), (8.0, 8.0));
        assert_eq!(clamp((100.0, 90.0)), (100.0, 90.0));
        let small = clamp_context_menu_position((50.0, 50.0), (200.0, 160.0), (100.0, 100.0));
        assert_eq!(small, (8.0, 8.0));
    }

    #[test]
    fn labels_tiers_by_what_they_are_for() {
        for (tier, label) in [
            ("sub", "Fast (sub)"),
            ("main", "Specs (main)"),
            ("orchestrator_neon", "Build"),
            ("Orchestrator-Neon", "Build"),
            ("modeling_3d", "3D modeling"),
            (" mystery ", "mystery"),
            ("", "Custom"),
        ] {
            assert_eq!(format_routing_tier_label(tier), label);
        }
        for tier in ModelTier::ALL {
            assert_eq!(ModelTier::parse(tier.id()), Some(tier));
        }
    }
}
