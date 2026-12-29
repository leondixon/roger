use super::text::non_empty;
use crate::logic::integrations::engine_setup::TierId;
use crate::logic::integrations::models::format_compact_task_model_label;
use roger_protocol::{
    builtin_preset_binding, format_routing_badge, lookup_work_type, routing_badge_parts,
    AppSettings, IntegrationsModelsResponse, OrchTask, OrchTaskStatus, RoutingBadgeParts,
    RoutingSlot, WorkTypeEntry, WorkTypeIndexOverrides,
};

pub fn slot_description(slot: RoutingSlot) -> &'static str {
    match slot {
        RoutingSlot::Dispatch => "Launcher classification & direct replies",
        RoutingSlot::Easy => "Lookups, status checks, mechanical edits",
        RoutingSlot::Medium => "Bounded features, contained bugs, tests",
        RoutingSlot::Hard => "Specs, stateful bugs, refactors, UI/UX",
        RoutingSlot::Hardest => "Repo rearchitecture, deep root causes",
        RoutingSlot::Build3d => "3D meshes, UVs, materials, scripts",
        RoutingSlot::Design3d => "3D rigs, biomechanics, topology design",
        RoutingSlot::Chat => "Default model for standalone chats",
        RoutingSlot::ChatFast => "Fast model option for quick chat replies",
        RoutingSlot::Define => "Contextual inline definitions for selected text",
    }
}

pub fn slot_configured(slot: RoutingSlot, settings: &AppSettings) -> (&str, &str) {
    let default_binding = builtin_preset_binding("builtin:hybrid", slot);
    let (agent, model) = match slot {
        RoutingSlot::Dispatch => (
            &settings.orchestration_dispatch_agent,
            &settings.orchestration_dispatch_model,
        ),
        RoutingSlot::Easy => (
            &settings.orchestration_easy_agent,
            &settings.orchestration_easy_model,
        ),
        RoutingSlot::Medium => (
            &settings.orchestration_medium_agent,
            &settings.orchestration_medium_model,
        ),
        RoutingSlot::Hard => (
            &settings.orchestration_hard_agent,
            &settings.orchestration_hard_model,
        ),
        RoutingSlot::Hardest => (
            &settings.orchestration_hardest_agent,
            &settings.orchestration_hardest_model,
        ),
        RoutingSlot::Build3d => (
            &settings.orchestration_3d_build_agent,
            &settings.orchestration_3d_build_model,
        ),
        RoutingSlot::Design3d => (
            &settings.orchestration_3d_design_agent,
            &settings.orchestration_3d_design_model,
        ),
        RoutingSlot::Chat => (
            &settings.orchestration_chat_agent,
            &settings.orchestration_chat_model,
        ),
        RoutingSlot::ChatFast => (
            &settings.orchestration_chat_fast_agent,
            &settings.orchestration_chat_fast_model,
        ),
        RoutingSlot::Define => (
            &settings.orchestration_define_agent,
            &settings.orchestration_define_model,
        ),
    };
    (
        non_empty(Some(agent)).unwrap_or(default_binding.agent),
        non_empty(Some(model)).unwrap_or(default_binding.model),
    )
}

fn slot_configured_model(slot: RoutingSlot, settings: &AppSettings) -> String {
    slot_configured(slot, settings).1.trim().to_lowercase()
}

fn short_routing_model_label(label: &str) -> String {
    let trimmed = label.trim();
    if let Some(rest) = trimmed
        .strip_prefix("Claude ")
        .or_else(|| trimmed.strip_prefix("claude "))
    {
        return rest.trim().to_string();
    }
    if let Some(rest) = trimmed
        .strip_prefix("Gemini ")
        .or_else(|| trimmed.strip_prefix("gemini "))
    {
        let rest = rest.trim_start();
        if let Some((ver, name)) = rest.split_once(char::is_whitespace) {
            if ver
                .split('.')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            {
                return name.trim().to_string();
            }
        }
        return rest.to_string();
    }
    trimmed.to_string()
}

pub fn format_task_routing_badge(
    task: &OrchTask,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> String {
    let raw_label = format_compact_task_model_label(&task.model, provider_models)
        .map_or_else(|| task.model.trim().to_string(), |d| d.label);
    let model_label = if task.routing_slot.is_some() || task.work_type.is_some() {
        short_routing_model_label(&raw_label)
    } else {
        raw_label
    };
    format_routing_badge(task.routing_slot, task.work_type.as_deref(), &model_label)
}

pub fn task_routing_badge_parts(
    task: &OrchTask,
    settings: Option<&AppSettings>,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> RoutingBadgeParts {
    let raw_label = format_compact_task_model_label(&task.model, provider_models)
        .map_or_else(|| task.model.trim().to_string(), |d| d.label);
    let model_label = if task.routing_slot.is_some() || task.work_type.is_some() {
        short_routing_model_label(&raw_label)
    } else {
        raw_label
    };
    let default_overrides = WorkTypeIndexOverrides::default();
    let overrides = settings.map_or(&default_overrides, |s| &s.work_type_index_overrides);
    routing_badge_parts(
        task.routing_slot,
        task.work_type.as_deref(),
        &model_label,
        overrides,
    )
}

pub fn task_routing_escalation_note(task: &OrchTask) -> Option<String> {
    let reason = task
        .slot_escalation_reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let from = task
        .base_routing_slot
        .map(RoutingSlot::as_str)
        .unwrap_or("lower slot");
    Some(format!("Escalated from {from} via {reason}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutingReasonPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub reason: &'static str,
    pub suggested_slot: RoutingSlot,
}

pub const ROUTING_REASON_PRESETS: [RoutingReasonPreset; 4] = [
    RoutingReasonPreset {
        id: "lookup",
        label: "Simple lookup / triage",
        reason: "Simple lookup or triage — easy slot is sufficient",
        suggested_slot: RoutingSlot::Easy,
    },
    RoutingReasonPreset {
        id: "bounded",
        label: "Bounded feature / fix",
        reason: "Well-scoped task — fits the medium slot",
        suggested_slot: RoutingSlot::Medium,
    },
    RoutingReasonPreset {
        id: "deep_reasoning",
        label: "Needs deeper reasoning",
        reason: "Complex or stateful task — needs the hard slot",
        suggested_slot: RoutingSlot::Hard,
    },
    RoutingReasonPreset {
        id: "architectural",
        label: "System / hardest work",
        reason: "Architectural overhaul or elusive bug — needs hardest slot",
        suggested_slot: RoutingSlot::Hardest,
    },
];

pub fn format_routing_tier_label(raw: &str) -> &str {
    match RoutingSlot::parse_legacy_tier(raw) {
        Some(slot) => slot.label(),
        None => non_empty(Some(raw)).unwrap_or("Custom"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingTierOption {
    pub slot: RoutingSlot,
    pub agent_id: String,
    pub model_id: String,
    pub compact_model_label: String,
    pub full_model_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTypeRoutingPreview {
    pub work_type: String,
    pub slot: RoutingSlot,
    pub default_slot: RoutingSlot,
    pub slot_label: String,
    pub model_label: String,
}

pub fn preview_work_type_routing(
    work_type: &str,
    settings: Option<&AppSettings>,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> WorkTypeRoutingPreview {
    preview_work_type_routing_with_slot(work_type, None, settings, provider_models)
}

pub fn preview_work_type_routing_with_slot(
    work_type: &str,
    routing_slot: Option<RoutingSlot>,
    settings: Option<&AppSettings>,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> WorkTypeRoutingPreview {
    let default_overrides = WorkTypeIndexOverrides::default();
    let overrides = settings.map_or(&default_overrides, |s| &s.work_type_index_overrides);
    let entry = lookup_work_type(work_type, overrides);
    let resolved_work_type = entry
        .as_ref()
        .map_or_else(|| work_type.trim().to_string(), |e| e.slug.clone());
    let default_slot = entry.map_or(RoutingSlot::Medium, |e| e.default_slot);
    let slot = routing_slot.unwrap_or(default_slot);
    let default_settings = AppSettings::default();
    let active_settings = settings.unwrap_or(&default_settings);
    let options = resolve_configured_tier_options(active_settings, provider_models);
    let model_label = options
        .into_iter()
        .find(|opt| opt.slot == slot)
        .map(|opt| opt.compact_model_label)
        .unwrap_or_else(|| {
            let (_, model) = slot_configured(slot, active_settings);
            format_compact_task_model_label(model, provider_models)
                .map_or_else(|| model.to_string(), |d| d.label)
        });
    WorkTypeRoutingPreview {
        work_type: resolved_work_type,
        slot,
        default_slot,
        slot_label: slot.as_str().to_string(),
        model_label,
    }
}

pub fn flag_save_preview(
    actual_work_type: Option<&str>,
    actual_slot: Option<RoutingSlot>,
    expected_work_type: Option<&str>,
    expected_slot: Option<RoutingSlot>,
    expected_entry: Option<&WorkTypeEntry>,
    has_specific_model_change: bool,
) -> String {
    let actual_wt = actual_work_type.map(str::trim).filter(|s| !s.is_empty());
    let wt = expected_work_type.map(str::trim).filter(|s| !s.is_empty());
    if actual_wt == wt && actual_slot == expected_slot && !has_specific_model_change {
        return "Nothing to save yet.".to_string();
    }
    if let (Some(wt_slug), Some(slot), Some(entry)) = (wt, expected_slot, expected_entry) {
        if !entry.allows_slot(slot) {
            return format!(
                "Saves the correction and asks whether {wt_slug} may also run on {}.",
                slot.as_str()
            );
        }
    }
    if actual_wt != wt {
        return match (wt, actual_wt) {
            (Some(wt_slug), Some(actual_slug)) => format!(
                "Saves the correction and suggests clearer wording for {wt_slug} and {actual_slug}."
            ),
            (Some(wt_slug), None) => format!("Saves the correction for {wt_slug}."),
            _ => "Saves the routing correction.".to_string(),
        };
    }
    if let (Some(wt_slug), Some(slot), Some(entry)) = (wt, expected_slot, expected_entry) {
        return format!(
            "Saves an example: {wt_slug} like this one is {}. The usual slot stays {}.",
            slot.as_str(),
            entry.default_slot.as_str()
        );
    }
    "Saves the routing correction.".to_string()
}

pub fn resolve_configured_tier_options(
    settings: &AppSettings,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> [RoutingTierOption; 6] {
    RoutingSlot::WORKER_SLOTS.map(|slot| {
        let (agent, model) = slot_configured(slot, settings);
        let (agent_id, model_id) = (agent.to_owned(), model.to_owned());
        let (compact_model_label, full_model_label) =
            match format_compact_task_model_label(&model_id, provider_models) {
                Some(display) => (display.label, display.full_label),
                None => (model_id.clone(), model_id.clone()),
            };
        RoutingTierOption {
            slot,
            agent_id,
            model_id,
            compact_model_label,
            full_model_label,
        }
    })
}

pub fn infer_task_routing_tier(task: &OrchTask, settings: &AppSettings) -> Option<RoutingSlot> {
    if let Some(slot) = task.routing_slot {
        return Some(slot);
    }
    let model = task.model.trim().to_lowercase();
    if model.is_empty() {
        return None;
    }
    for slot in RoutingSlot::WORKER_SLOTS {
        if slot_configured_model(slot, settings) == model {
            return Some(slot);
        }
    }
    if model.contains("helium") || model.contains("haiku") {
        Some(RoutingSlot::Easy)
    } else if model.contains("xhigh") {
        Some(RoutingSlot::Hardest)
    } else if model.contains("opus") {
        Some(RoutingSlot::Hard)
    } else if model.contains("neon") || model.contains("sonnet") {
        Some(RoutingSlot::Medium)
    } else {
        None
    }
}

pub fn pick_default_expected_tier(actual: Option<RoutingSlot>) -> RoutingSlot {
    match actual {
        Some(RoutingSlot::Easy) => RoutingSlot::Medium,
        Some(RoutingSlot::Medium) => RoutingSlot::Hard,
        Some(RoutingSlot::Hard) => RoutingSlot::Hardest,
        Some(RoutingSlot::Hardest) => RoutingSlot::Medium,
        Some(RoutingSlot::Build3d) => RoutingSlot::Design3d,
        Some(RoutingSlot::Design3d) => RoutingSlot::Build3d,
        Some(
            RoutingSlot::Dispatch
            | RoutingSlot::Chat
            | RoutingSlot::ChatFast
            | RoutingSlot::Define,
        )
        | None => RoutingSlot::Medium,
    }
}

pub fn tier_id_for_slot(slot: RoutingSlot) -> TierId {
    TierId::from_routing_slot(slot)
}

pub fn can_switch_thread_model(status: OrchTaskStatus) -> bool {
    status == OrchTaskStatus::Running || default_switch_active_thread(status)
}

pub fn default_switch_active_thread(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::Queued
            | OrchTaskStatus::Running
            | OrchTaskStatus::NeedsDecision
            | OrchTaskStatus::NeedsApproval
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
