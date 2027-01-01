use super::nodes::{evaluate_worker_admission, protocol_mismatch_version};
use super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::ticket_manager;
use super::types::{
    OrchDecision, OrchDecisionOption, OrchEvent, OrchTask, OrchTaskStatus, RoutingSlot,
};
use crate::state::AppState;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::models::{is_node_excluded, NodeRoutingMode, PatchSettingsReq};
use crate::runtime::compute_monitor::{format_vram_mb, local_hardware_profile, LocalHardwareProfile};
use crate::runtime::oneshot::run_fast_summarizer;
use crate::worker::protocol::{WorkerNodeRecord, WorkerNodeStatus};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

pub use roger_protocol::{
    FALLBACK_NODE_OPTION_PREFIX, MACHINE_ROUTING_WORK_KEY_PREFIX, WAIT_FOR_NODE_OPTION_ID,
};
pub const DISMISS_OPTION_ID: &str = "dismiss";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProposedRoutingOption {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_mode: Option<NodeRoutingMode>,
    pub routing_instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeRoutingDecisionMeta {
    MachineRoutingProposal {
        options: HashMap<String, ProposedRoutingOption>,
    },
    NodeOfflineFallback {
        offline_node_id: String,
        offline_node_name: String,
        candidates: HashMap<String, String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StackProposal {
    pub id: String,
    pub label: String,
    pub description: String,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub routing_mode: Option<NodeRoutingMode>,
    pub routing_instructions: String,
}

#[derive(Debug, Deserialize)]
struct StackProposalsEnvelope {
    proposals: Vec<StackProposal>,
}

#[derive(Debug, Deserialize)]
struct OfflineFallbackRecommendation {
    recommended_id: String,
    reason: String,
}

#[derive(Debug, Clone)]
struct OnlineCandidate {
    id: String,
    name: String,
    summary: String,
    free_slots: usize,
    priority: i32,
    is_local: bool,
}

pub fn get_decision_meta(
    db: &Database,
    decision_id: &str,
) -> Result<Option<NodeRoutingDecisionMeta>, String> {
    let Some(raw) = store::get_decision_metadata(db, decision_id)? else {
        return Ok(None);
    };
    Ok(serde_json::from_str::<NodeRoutingDecisionMeta>(&raw).ok())
}

pub fn is_node_routing_decision(db: &Database, decision_id: &str) -> bool {
    get_decision_meta(db, decision_id).ok().flatten().is_some()
}

pub fn is_node_routing_decision_card(task: &OrchTask, decision: &OrchDecision) -> bool {
    decision.picks_machine(task.work_key.as_deref())
}

fn has_pending_offline_fallback(db: &Database, task_id: &str) -> bool {
    let Ok(decisions) = store::list_decisions(db, Some(task_id)) else {
        return false;
    };
    decisions.into_iter().any(|d| {
        d.status == "pending"
            && matches!(
                get_decision_meta(db, &d.id).ok().flatten(),
                Some(NodeRoutingDecisionMeta::NodeOfflineFallback { .. })
            )
    })
}

fn extract_json_slice(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```json") {
        if let Some(end) = rest.find("```") {
            return Some(rest[..end].trim());
        }
    }
    if let Some(rest) = trimmed.strip_prefix("```") {
        if let Some(end) = rest.find("```") {
            return Some(rest[..end].trim());
        }
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return Some(trimmed);
    }
    let obj_start = trimmed.find('{');
    let arr_start = trimmed.find('[');
    match (obj_start, arr_start) {
        (Some(o), Some(a)) if a < o => trimmed.rfind(']').map(|end| trimmed[a..=end].trim()),
        (Some(o), _) => trimmed.rfind('}').map(|end| trimmed[o..=end].trim()),
        (None, Some(a)) => trimmed.rfind(']').map(|end| trimmed[a..=end].trim()),
        (None, None) => None,
    }
}

fn parse_stack_proposals_json(raw: &str) -> Option<Vec<StackProposal>> {
    let slice = extract_json_slice(raw)?;
    let raw_list = serde_json::from_str::<StackProposalsEnvelope>(slice)
        .map(|env| env.proposals)
        .or_else(|_| serde_json::from_str::<Vec<StackProposal>>(slice))
        .ok()?;
    let mut cleaned: Vec<StackProposal> = raw_list
        .into_iter()
        .enumerate()
        .filter_map(|(idx, mut p)| {
            p.label = p.label.trim().to_string();
            p.description = p.description.trim().to_string();
            p.routing_instructions = p.routing_instructions.trim().to_string();
            if p.label.is_empty() || p.routing_instructions.is_empty() {
                return None;
            }
            let clean_id = p.id.trim().to_string();
            p.id = if clean_id.is_empty()
                || clean_id == DISMISS_OPTION_ID
                || clean_id == WAIT_FOR_NODE_OPTION_ID
            {
                format!("strategy_{}", idx + 1)
            } else {
                clean_id
            };
            Some(p)
        })
        .take(3)
        .collect();
    if cleaned.len() < 2 {
        return None;
    }
    if !cleaned.iter().any(|p| p.recommended) {
        cleaned[0].recommended = true;
    }
    Some(cleaned)
}

fn parse_offline_fallback_json(raw: &str) -> Option<OfflineFallbackRecommendation> {
    let slice = extract_json_slice(raw)?;
    let parsed = serde_json::from_str::<OfflineFallbackRecommendation>(slice).ok()?;
    let recommended_id = parsed.recommended_id.trim().to_string();
    let reason = parsed.reason.trim().to_string();
    if recommended_id.is_empty() || reason.is_empty() {
        return None;
    }
    Some(OfflineFallbackRecommendation {
        recommended_id,
        reason,
    })
}

fn format_local_hw_line(hw: &LocalHardwareProfile) -> String {
    let mut parts = vec![format!("{}/{}", hw.os, hw.arch)];
    if let Some(ref cpu) = hw.cpu_model {
        parts.push(format!("{cpu} ({} cores)", hw.cpu_cores));
    } else {
        parts.push(format!("{} cores", hw.cpu_cores));
    }
    parts.push(format!("{:.0}GB RAM", hw.ram_total_gb));
    if let Some(ref gpu) = hw.gpu_model {
        if let Some(vram) = hw.gpu_vram_mb {
            parts.push(format!("{gpu} ({})", format_vram_mb(vram)));
        } else {
            parts.push(gpu.clone());
        }
    }
    parts.join(", ")
}

fn format_worker_hw_line(worker: &WorkerNodeRecord) -> String {
    let mut parts = Vec::new();
    match (
        worker.capabilities.os.as_deref(),
        worker.capabilities.arch.as_deref(),
    ) {
        (Some(os), Some(arch)) => parts.push(format!("{os}/{arch}")),
        (Some(os), None) => parts.push(os.to_string()),
        _ => {}
    }
    if let Some(ref cpu) = worker.capabilities.cpu_model {
        if worker.telemetry.cpu_cores > 0 {
            parts.push(format!("{cpu} ({} cores)", worker.telemetry.cpu_cores));
        } else {
            parts.push(cpu.clone());
        }
    } else if worker.telemetry.cpu_cores > 0 {
        parts.push(format!("{} cores", worker.telemetry.cpu_cores));
    }
    if worker.telemetry.ram_total_gb > 0.0 {
        parts.push(format!("{:.0}GB RAM", worker.telemetry.ram_total_gb));
    }
    if let Some(ref gpu) = worker.capabilities.gpu_model {
        if let Some(vram) = worker.capabilities.gpu_vram_mb {
            parts.push(format!("{gpu} ({})", format_vram_mb(vram)));
        } else {
            parts.push(gpu.clone());
        }
    }
    if parts.is_empty() {
        "worker machine".to_string()
    } else {
        parts.join(", ")
    }
}

pub fn build_deterministic_stack_proposals(
    local_hw: &LocalHardwareProfile,
    workers: &[WorkerNodeRecord],
) -> Vec<StackProposal> {
    let eligible_workers: Vec<&WorkerNodeRecord> =
        workers.iter().filter(|w| !w.no_project_work).collect();
    let gpu_worker = eligible_workers
        .iter()
        .copied()
        .filter(|w| w.capabilities.gpu_model.is_some() || w.capabilities.gpu_vram_mb.unwrap_or(0) > 0)
        .max_by_key(|w| w.capabilities.gpu_vram_mb.unwrap_or(0));

    let strongest_worker = eligible_workers.iter().copied().max_by(|a, b| {
        a.telemetry
            .ram_total_gb
            .total_cmp(&b.telemetry.ram_total_gb)
            .then_with(|| a.telemetry.cpu_cores.cmp(&b.telemetry.cpu_cores))
    });

    let linux_worker = eligible_workers
        .iter()
        .copied()
        .find(|w| w.capabilities.os.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("linux")));

    let worker_names: Vec<&str> = eligible_workers.iter().map(|w| w.name.as_str()).collect();
    let workers_joined = worker_names.join(", ");
    let local_is_macos = local_hw.os.eq_ignore_ascii_case("macos");

    let primary = if let Some(gpu_w) = gpu_worker {
        let gpu_desc = match (
            gpu_w.capabilities.gpu_model.as_deref(),
            gpu_w.capabilities.gpu_vram_mb,
        ) {
            (Some(model), Some(vram)) => format!("{model} ({})", format_vram_mb(vram)),
            (Some(model), None) => model.to_string(),
            (None, Some(vram)) => format!("{} GPU", format_vram_mb(vram)),
            (None, None) => "GPU".to_string(),
        };
        let local_role = if local_is_macos {
            "Keep macOS/iOS builds, UI checks, and quick lookups on local."
        } else {
            "Keep interactive lookups and lightweight edits on local."
        };
        StackProposal {
            id: "hardware_specialized".to_string(),
            label: format!("Route GPU & heavy work to {}", gpu_w.name),
            description: format!(
                "Send GPU, ML, 3D, and heavy test/build threads to {} ({gpu_desc}); keep light work local.",
                gpu_w.name
            ),
            recommended: true,
            routing_mode: Some(NodeRoutingMode::Balanced),
            routing_instructions: format!(
                "Route GPU, ML, 3D, Docker, and heavy build/test threads to {}. {local_role} Balance general coding threads across available machines.",
                gpu_w.name
            ),
        }
    } else if local_is_macos {
        if let Some(lw) = linux_worker {
            StackProposal {
                id: "os_specialized".to_string(),
                label: format!("Linux/backend on {}, macOS/UI local", lw.name),
                description: format!(
                    "Use {} for Linux, backend, and long test suites; keep macOS/UI and quick threads local.",
                    lw.name
                ),
                recommended: true,
                routing_mode: Some(NodeRoutingMode::Balanced),
                routing_instructions: format!(
                    "Route Linux, Docker, backend builds, and long test suites to {}. Keep macOS/iOS, UI, and quick research threads on local.",
                    lw.name
                ),
            }
        } else {
            let lead = strongest_worker.map(|w| w.name.as_str()).unwrap_or("workers");
            StackProposal {
                id: "balanced_stack".to_string(),
                label: format!("Heavy builds on {lead}, quick work local"),
                description: format!(
                    "Prefer {lead} for heavy builds and multi-file implementation; keep quick lookups local."
                ),
                recommended: true,
                routing_mode: Some(NodeRoutingMode::Balanced),
                routing_instructions: format!(
                    "Route heavy builds, large refactors, and full test runs to {lead}. Keep quick lookups, triage, and light tasks on local."
                ),
            }
        }
    } else {
        let lead = strongest_worker.map(|w| w.name.as_str()).unwrap_or("workers");
        StackProposal {
            id: "balanced_stack".to_string(),
            label: format!("Balance load, heavy work on {lead}"),
            description: format!(
                "Send heavy builds and parallel test runs to {lead}; balance remaining work with local."
            ),
            recommended: true,
            routing_mode: Some(NodeRoutingMode::Balanced),
            routing_instructions: format!(
                "Route heavy builds, large refactors, and test-heavy threads to {lead}. Keep quick lookups and lightweight edits on local."
            ),
        }
    };

    let prefer_workers = StackProposal {
        id: "offload_to_workers".to_string(),
        label: "Offload most threads to workers".to_string(),
        description: format!(
            "Keep your local machine quiet by routing coding and test threads to {workers_joined} first."
        ),
        recommended: false,
        routing_mode: Some(NodeRoutingMode::PreferWorkers),
        routing_instructions: format!(
            "Prefer paired workers ({workers_joined}) for coding, builds, and tests to keep the local machine responsive. Only use local for quick lookups or repos without a remote origin."
        ),
    };

    let local_first = StackProposal {
        id: "local_first_overflow".to_string(),
        label: "Local first, overflow to workers".to_string(),
        description: "Run threads locally by default and spill over to workers when local slots or load caps fill up.".to_string(),
        recommended: false,
        routing_mode: Some(NodeRoutingMode::LocalFirst),
        routing_instructions: format!(
            "Run threads on local by default. Spill over to {workers_joined} when local is busy or when a task specifically needs worker hardware."
        ),
    };

    vec![primary, prefer_workers, local_first]
}

/// why: Auto never runs on a hub, so a hub's strategies name only its workers.
fn build_hub_stack_proposals(workers: &[WorkerNodeRecord]) -> Vec<StackProposal> {
    let Some(lead) = workers.iter().max_by(|a, b| {
        a.capabilities
            .gpu_vram_mb
            .cmp(&b.capabilities.gpu_vram_mb)
            .then_with(|| a.telemetry.ram_total_gb.total_cmp(&b.telemetry.ram_total_gb))
    }) else {
        return Vec::new();
    };
    let names = workers
        .iter()
        .map(|w| w.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        StackProposal {
            id: "heavy_on_strongest".to_string(),
            label: format!("Heavy work on {}", lead.name),
            description: format!(
                "Send GPU, heavy build and test threads to {}; share the rest among workers.",
                lead.name
            ),
            recommended: true,
            routing_mode: Some(NodeRoutingMode::Balanced),
            routing_instructions: format!(
                "Route GPU, ML, Docker, and heavy build/test threads to {}. Balance other threads across {names}.",
                lead.name
            ),
        },
        StackProposal {
            id: "spread_across_workers".to_string(),
            label: "Spread threads across workers".to_string(),
            description: format!("Balance every thread across {names} by free capacity."),
            recommended: false,
            routing_mode: Some(NodeRoutingMode::Balanced),
            routing_instructions: format!("Balance threads across {names} by free capacity."),
        },
    ]
}

pub fn spawn_stack_routing_evaluation(state: AppState, trigger_label: String) {
    tokio::spawn(async move {
        evaluate_stack_routing(state, trigger_label).await;
    });
}

async fn evaluate_stack_routing(state: AppState, trigger_label: String) {
    if !state.server.owns_workers() {
        return;
    }
    let workers: Vec<WorkerNodeRecord> = match state.db.list_worker_nodes() {
        Ok(list) => list
            .into_iter()
            .filter(|w| w.moved_to_hub.is_none() && !w.no_project_work)
            .collect(),
        _ => return,
    };
    if workers.is_empty() {
        return;
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let local_hw = local_hardware_profile();

    let worker_specs: Vec<serde_json::Value> = workers
        .iter()
        .map(|w| {
            let agents: Vec<&str> = w
                .capabilities
                .agents
                .iter()
                .filter(|a| a.available)
                .map(|a| a.id.as_str())
                .collect();
            json!({
                "id": w.id,
                "name": w.name,
                "status": w.status,
                "os": w.capabilities.os,
                "arch": w.capabilities.arch,
                "cpu_model": w.capabilities.cpu_model,
                "cpu_cores": w.telemetry.cpu_cores,
                "ram_total_gb": w.telemetry.ram_total_gb,
                "gpu_model": w.capabilities.gpu_model,
                "gpu_vram_mb": w.capabilities.gpu_vram_mb,
                "agents": agents,
            })
        })
        .collect();

    let system_prompt = "You are a machine routing strategist for Roger. Given the local hub machine and paired remote worker machines, propose 2 to 3 distinct, practical machine routing strategies tailored to this exact hardware stack. Return ONLY valid JSON matching {\"proposals\":[{\"id\":\"short_snake_id\",\"label\":\"Short button label (max 50 chars)\",\"description\":\"1 concise sentence explaining the tradeoff\",\"recommended\":true,\"routing_mode\":\"balanced\"|\"prefer_workers\"|\"local_first\",\"routing_instructions\":\"2-3 clear sentences telling the orchestrator which threads go to which machine by name\"}]}. Mark exactly one proposal recommended: true.";

    let on_hub = state.server.is_hub();
    let system_prompt = if on_hub {
        format!("{system_prompt} This machine is a hub that only passes work on: never route any thread to it or to \"local\", and never use local_first. Name only paired workers.")
    } else {
        system_prompt.to_string()
    };
    let local_hub = (!on_hub).then(|| {
        json!({
            "id": "local",
            "os": local_hw.os,
            "arch": local_hw.arch,
            "cpu_model": local_hw.cpu_model,
            "cpu_cores": local_hw.cpu_cores,
            "ram_total_gb": local_hw.ram_total_gb,
            "gpu_model": local_hw.gpu_model,
            "gpu_vram_mb": local_hw.gpu_vram_mb,
            "no_project_work": settings.local_no_project_work,
        })
    });
    let user_prompt = serde_json::to_string_pretty(&json!({
        "trigger": trigger_label,
        "current_routing_mode": settings.node_routing_mode,
        "current_routing_instructions": settings.node_routing_instructions,
        "local_hub": local_hub,
        "paired_workers": worker_specs,
    }))
    .unwrap_or_default();

    let deterministic = || {
        if on_hub {
            build_hub_stack_proposals(&workers)
        } else {
            build_deterministic_stack_proposals(local_hw, &workers)
        }
    };
    let proposals = match run_fast_summarizer(
        &state.data_dir,
        &system_prompt,
        &user_prompt,
        &settings,
    )
    .await
    {
        Some((raw, _, _)) => parse_stack_proposals_json(&raw).unwrap_or_else(deterministic),
        None => deterministic(),
    };

    let _ = create_stack_routing_proposal_card(&state, &trigger_label, local_hw, &workers, proposals);
}

pub(crate) fn create_stack_routing_proposal_card(
    state: &AppState,
    trigger_label: &str,
    local_hw: &LocalHardwareProfile,
    workers: &[WorkerNodeRecord],
    proposals: Vec<StackProposal>,
) -> Option<OrchDecision> {
    if proposals.is_empty() {
        return None;
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let (agent_id, model) = super::bus::resolve_model_for_slot(&state.db, RoutingSlot::Easy);
    let work_key = format!("{MACHINE_ROUTING_WORK_KEY_PREFIX}{}", Uuid::new_v4().simple());

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Machine routing strategy".to_string(),
            goal: format!("Choose how threads route across your paired machines ({trigger_label})."),
            project_id: None,
            agent_id,
            model,
            work_type: Some("skill_or_prompt_edit".to_string()),
            routing_slot: Some(RoutingSlot::Easy),
            base_routing_slot: Some(RoutingSlot::Easy),
            work_key: Some(work_key),
            allow_duplicate_work_key: false,
            ..Default::default()
        },
    )
    .ok()?;

    let mut options = Vec::with_capacity(proposals.len() + 1);
    let mut meta_options: HashMap<String, ProposedRoutingOption> = HashMap::new();
    for proposal in proposals {
        options.push(OrchDecisionOption {
            id: proposal.id.clone(),
            label: proposal.label,
            description: (!proposal.description.is_empty()).then_some(proposal.description),
            recommended: proposal.recommended,
            terminal_command: None,
            routing: None,
        });
        meta_options.insert(
            proposal.id,
            ProposedRoutingOption {
                routing_mode: proposal.routing_mode,
                routing_instructions: proposal.routing_instructions,
            },
        );
    }
    options.push(OrchDecisionOption {
        id: DISMISS_OPTION_ID.to_string(),
        label: "Keep current rules".to_string(),
        description: Some("Leave machine routing settings unchanged.".to_string()),
        recommended: false,
        terminal_command: None,
        routing: None,
    });

    let mut stack_lines = Vec::new();
    if !state.server.is_hub() {
        stack_lines.push(format!("- **Local hub**: {}", format_local_hw_line(local_hw)));
    }
    for w in workers {
        stack_lines.push(format!("- **{}**: {}", w.name, format_worker_hw_line(w)));
    }
    let current_rules = if settings.node_routing_instructions.trim().is_empty() {
        format!("Mode: `{}` (no custom rules)", settings.node_routing_mode.as_str())
    } else {
        format!(
            "Mode: `{}` — {}",
            settings.node_routing_mode.as_str(),
            settings.node_routing_instructions.trim()
        )
    };
    let summary = format!(
        "Detected machine stack:\n{}\n\nCurrent routing: {}",
        stack_lines.join("\n"),
        current_rules
    );

    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".to_string()),
            title: "Choose machine routing strategy".to_string(),
            question: "Which routing strategy should Roger use across your machines?".to_string(),
            summary,
            options,
            questions: Vec::new(),
        },
    )
    .ok()?;

    let meta = NodeRoutingDecisionMeta::MachineRoutingProposal {
        options: meta_options,
    };
    if let Ok(meta_json) = serde_json::to_string(&meta) {
        let _ = store::set_decision_metadata(&state.db, &decision.id, Some(&meta_json));
    }

    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or(task);

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: updated.clone(),
        },
    );
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision: decision.clone(),
            task_title: updated.title,
            artifacts: Vec::new(),
        },
    );

    Some(decision)
}

pub fn spawn_offline_fallback_evaluation(
    state: AppState,
    task_id: String,
    offline_node_id: String,
    offline_node_name: String,
) {
    // why: moving it would make one machine do the action twice and this one never.
    if super::machine_runs::is_fixed_to_machine(&state.db, &task_id).unwrap_or(false)
        || has_pending_offline_fallback(&state.db, &task_id)
        || store::get_task(&state.db, &task_id)
            .ok()
            .flatten()
            .is_some_and(|t| {
                t.parent_task_id.is_some() && t.autonomy_mode == super::types::AutonomyMode::Full
            })
    {
        return;
    }
    tokio::spawn(async move {
        evaluate_offline_fallback(state, task_id, offline_node_id, offline_node_name).await;
    });
}

fn is_worker_back_online(db: &Database, node_id: &str) -> bool {
    let Ok(Some(node)) = db.get_worker_node(node_id) else {
        return false;
    };
    node.enabled
        && node.status == WorkerNodeStatus::Online
        && protocol_mismatch_version(&node).is_none()
}

fn collect_online_candidates(
    state: &AppState,
    offline_node_id: &str,
    has_project: bool,
) -> Vec<OnlineCandidate> {
    let settings = state.db.get_settings().unwrap_or_default();
    let local_hw = local_hardware_profile();
    let running_here = super::turbo::running_here(state);
    let snap = state.compute.latest_snapshot(&settings, running_here, 0, 0);
    let local_max = settings.compute_max_concurrent_tasks.max(1) as usize;
    let local_free = local_max.saturating_sub(running_here);

    let mut online_workers: Vec<OnlineCandidate> = if state.server.owns_workers() {
        state
            .db
            .list_worker_nodes()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|n| {
                if n.id == offline_node_id
                    || n.moved_to_hub.is_some()
                    || is_node_excluded(&settings.node_routing_excluded_nodes, &n.id)
                    || (has_project && n.no_project_work)
                    || !n.enabled
                    || !matches!(n.status, WorkerNodeStatus::Online | WorkerNodeStatus::Degraded)
                    || protocol_mismatch_version(&n).is_some()
                    || state.workers.update_wait(&n).is_some()
                {
                    return None;
                }
                let crate::worker::protocol::Admission::Open { headroom } =
                    evaluate_worker_admission(&n, 0)
                else {
                    return None;
                };
                let free_slots = (headroom * 100.0).round().max(1.0) as usize;
                let hw = format_worker_hw_line(&n);
                let active = n.telemetry.active_slots;
                Some(OnlineCandidate {
                    id: n.id,
                    name: n.name,
                    summary: format!(
                        "{hw} · {active} running · CPU {:.0}% · RAM {:.0}%",
                        n.telemetry.cpu_pct, n.telemetry.ram_pct
                    ),
                    free_slots,
                    priority: n.routing_priority,
                    is_local: false,
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    online_workers.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| b.free_slots.cmp(&a.free_slots))
            .then_with(|| a.name.cmp(&b.name))
    });

    let hub_name = state.server.is_hub().then(|| state.server.machine_name()).flatten();
    let on_hub = hub_name.is_some();
    let local_candidate = OnlineCandidate {
        id: "local".to_string(),
        name: hub_name.unwrap_or_else(|| "Local".to_string()),
        summary: format!(
            "{} · {local_free} free slots · CPU {:.0}% · RAM {:.0}%",
            format_local_hw_line(local_hw),
            snap.cpu_pct,
            snap.ram_pct
        ),
        free_slots: local_free,
        priority: i32::MAX,
        is_local: true,
    };

    let mut candidates = online_workers;
    if !is_node_excluded(&settings.node_routing_excluded_nodes, "local")
        && !((has_project || on_hub) && settings.local_no_project_work)
    {
        candidates.push(local_candidate);
    }
    candidates
}

async fn evaluate_offline_fallback(
    state: AppState,
    task_id: String,
    offline_node_id: String,
    offline_node_name: String,
) {
    if has_pending_offline_fallback(&state.db, &task_id) {
        return;
    }
    let Ok(Some(task)) = store::get_task(&state.db, &task_id) else {
        return;
    };
    if task.status != OrchTaskStatus::Queued {
        return;
    }
    if is_worker_back_online(&state.db, &offline_node_id) {
        return;
    }
    let initial_requested = task.requested_node_id.clone();
    let settings = state.db.get_settings().unwrap_or_default();
    let has_project = task
        .project_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let candidates = collect_online_candidates(&state, &offline_node_id, has_project);
    if candidates.is_empty() {
        return;
    }

    let prompt_text = store::held_prompt(&state.db, &task_id)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| task.goal.clone());
    let prompt_excerpt: String = prompt_text.chars().take(400).collect();

    // why: a hub is listed for the user to pick, and never suggested.
    let on_hub = state.server.is_hub();
    let suggestable: Vec<OnlineCandidate> = candidates
        .iter()
        .filter(|c| !(on_hub && c.is_local))
        .cloned()
        .collect();
    let pick = if suggestable.len() > 1 {
        let system_prompt = "Pick the best available online machine to run a queued task while its target machine is offline. Return ONLY valid JSON: {\"recommended_id\":\"local\"|\"node_...\",\"reason\":\"1 concise sentence\"}.";
        let candidate_json: Vec<serde_json::Value> = suggestable
            .iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "specs_and_load": c.summary,
                    "free_slots": c.free_slots,
                })
            })
            .collect();
        let user_prompt = serde_json::to_string_pretty(&json!({
            "offline_machine": offline_node_name,
            "routing_instructions": settings.node_routing_instructions,
            "task": {
                "title": task.title,
                "work_type": task.work_type,
                "project_id": task.project_id,
                "prompt": prompt_excerpt,
            },
            "candidates": candidate_json,
        }))
        .unwrap_or_default();

        match run_fast_summarizer(&state.data_dir, system_prompt, &user_prompt, &settings).await {
            Some((raw, _, _)) => match parse_offline_fallback_json(&raw) {
                Some(rec) if suggestable.iter().any(|c| c.id == rec.recommended_id) => {
                    Some((rec.recommended_id, rec.reason))
                }
                _ => deterministic_fallback_pick(&suggestable),
            },
            None => deterministic_fallback_pick(&suggestable),
        }
    } else {
        deterministic_fallback_pick(&suggestable)
    };

    let _ = create_offline_fallback_card(
        &state,
        &task_id,
        &offline_node_id,
        &offline_node_name,
        initial_requested.as_deref(),
        &candidates,
        pick,
    );
}

fn deterministic_fallback_pick(candidates: &[OnlineCandidate]) -> Option<(String, String)> {
    let best = candidates
        .iter()
        .find(|c| !c.is_local)
        .or_else(|| candidates.first())?;
    let reason = if best.is_local {
        format!("Local machine is available now ({}).", best.summary)
    } else {
        format!("{} is online with capacity ({}).", best.name, best.summary)
    };
    Some((best.id.clone(), reason))
}

fn create_offline_fallback_card(
    state: &AppState,
    task_id: &str,
    offline_node_id: &str,
    offline_node_name: &str,
    expected_requested_node_id: Option<&str>,
    candidates: &[OnlineCandidate],
    pick: Option<(String, String)>,
) -> Option<OrchDecision> {
    let fresh_task = store::get_task(&state.db, task_id).ok()??;
    if fresh_task.status != OrchTaskStatus::Queued
        || fresh_task.requested_node_id.as_deref() != expected_requested_node_id
        || has_pending_offline_fallback(&state.db, task_id)
        || is_worker_back_online(&state.db, offline_node_id)
    {
        return None;
    }

    let best = pick.and_then(|(id, reason)| {
        candidates
            .iter()
            .find(|c| c.id == id)
            .map(|c| (c, reason))
    });
    let on_hub = state.server.is_hub();

    let mut options = Vec::new();
    let mut candidate_map: HashMap<String, String> = HashMap::new();

    if let Some((best, reason)) = &best {
        let best_opt_id = format!("{FALLBACK_NODE_OPTION_PREFIX}{}", best.id);
        options.push(OrchDecisionOption {
            id: best_opt_id.clone(),
            label: format!("Run on {}", best.name),
            description: Some(reason.clone()),
            recommended: true,
            terminal_command: None,
            routing: None,
        });
        candidate_map.insert(best_opt_id, best.id.clone());
    }

    let others = candidates
        .iter()
        .filter(|c| best.as_ref().is_none_or(|(b, _)| b.id != c.id) && !(on_hub && c.is_local))
        .take(2)
        .chain(candidates.iter().filter(|c| on_hub && c.is_local));
    for other in others {
        let opt_id = format!("{FALLBACK_NODE_OPTION_PREFIX}{}", other.id);
        options.push(OrchDecisionOption {
            id: opt_id.clone(),
            label: format!("Run on {}", other.name),
            description: Some(other.summary.clone()),
            recommended: false,
            terminal_command: None,
            routing: None,
        });
        candidate_map.insert(opt_id, other.id.clone());
    }

    options.push(OrchDecisionOption {
        id: WAIT_FOR_NODE_OPTION_ID.to_string(),
        label: format!("Keep waiting for {offline_node_name}"),
        description: Some("Stay queued until this machine comes back online.".to_string()),
        recommended: best.is_none(),
        terminal_command: None,
        routing: None,
    });

    let (title, summary) = match &best {
        Some((best, reason)) => (
            format!("{offline_node_name} is offline — run on {} instead?", best.name),
            format!("Recommended fallback: **{}** — {reason}", best.name),
        ),
        None => (
            format!("{offline_node_name} is offline"),
            format!("Recommended: keep waiting for {offline_node_name}."),
        ),
    };
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task_id.to_string(),
            kind: Some("decision".to_string()),
            title,
            question: format!(
                "{offline_node_name} is currently unavailable. Pick another online machine or keep waiting."
            ),
            summary,
            options,
            questions: Vec::new(),
        },
    )
    .ok()?;

    let meta = NodeRoutingDecisionMeta::NodeOfflineFallback {
        offline_node_id: offline_node_id.to_string(),
        offline_node_name: offline_node_name.to_string(),
        candidates: candidate_map,
    };
    if let Ok(meta_json) = serde_json::to_string(&meta) {
        let _ = store::set_decision_metadata(&state.db, &decision.id, Some(&meta_json));
    }

    let updated = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or(fresh_task);

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision: decision.clone(),
            task_title: updated.title,
            artifacts: Vec::new(),
        },
    );

    Some(decision)
}

fn resolve_selected_option_id(
    decision: &OrchDecision,
    option_id: Option<&str>,
    final_answer: &str,
) -> Option<String> {
    if let Some(id) = option_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(id.to_string());
    }
    let trimmed = final_answer.trim();
    if trimmed.is_empty() {
        return None;
    }
    if decision.options.iter().any(|opt| opt.id == trimmed) {
        return Some(trimmed.to_string());
    }
    decision
        .options
        .iter()
        .find(|opt| opt.label.eq_ignore_ascii_case(trimmed))
        .map(|opt| opt.id.clone())
}

pub async fn handle_node_routing_decision_resolved(
    state: &AppState,
    decision: &OrchDecision,
    option_id: Option<&str>,
    final_answer: &str,
) -> Result<bool, String> {
    let Some(meta) = get_decision_meta(&state.db, &decision.id)? else {
        return Ok(false);
    };

    match meta {
        NodeRoutingDecisionMeta::MachineRoutingProposal { options } => {
            let chosen_id = resolve_selected_option_id(decision, option_id, final_answer);
            let trimmed = final_answer.trim();
            let summary = if chosen_id.as_deref() == Some(DISMISS_OPTION_ID)
                || trimmed.eq_ignore_ascii_case("Keep current rules")
            {
                "Kept current machine routing rules.".to_string()
            } else if let Some(opt) = chosen_id.as_deref().and_then(|id| options.get(id)) {
                let updated = state.db.patch_settings(PatchSettingsReq {
                    node_routing_instructions: Some(opt.routing_instructions.clone()),
                    node_routing_mode: opt.routing_mode,
                    ..Default::default()
                })?;
                state
                    .events
                    .publish(ServerEvent::SettingsUpdated(updated));
                format!("Applied machine routing rules: {}", opt.routing_instructions)
            } else if !trimmed.is_empty() {
                let updated = state.db.patch_settings(PatchSettingsReq {
                    node_routing_instructions: Some(trimmed.to_string()),
                    ..Default::default()
                })?;
                state
                    .events
                    .publish(ServerEvent::SettingsUpdated(updated));
                format!("Saved custom machine routing rules: {trimmed}")
            } else {
                "Kept current machine routing rules.".to_string()
            };

            let now = Utc::now().to_rfc3339();
            if let Some(updated_task) = store::update_task(
                &state.db,
                &decision.task_id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Completed),
                    acknowledged_at: Some(Some(now)),
                    latest_summary: Some(summary),
                    current_activity: Some(None),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated_task });
            }
            Ok(true)
        }
        NodeRoutingDecisionMeta::NodeOfflineFallback {
            offline_node_name,
            candidates,
            ..
        } => {
            let chosen_id = resolve_selected_option_id(decision, option_id, final_answer);
            let matched = chosen_id.as_deref().and_then(|id| candidates.get(id).cloned());
            // why: on a hub a guess could run the thread there without the user picking it.
            let unmatched_on_hub = state.server.is_hub() && matched.is_none();
            if chosen_id.as_deref() == Some(WAIT_FOR_NODE_OPTION_ID) || unmatched_on_hub {
                let reason = format!("Waiting for {offline_node_name}");
                store::set_queue_reason(&state.db, &decision.task_id, Some(&reason))?;
                if let Some(updated_task) = store::update_task(
                    &state.db,
                    &decision.task_id,
                    UpdateOrchTaskParams {
                        status: Some(OrchTaskStatus::Queued),
                        current_activity: Some(None),
                        ..Default::default()
                    },
                )? {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated_task });
                }
                return Ok(true);
            }

            let target = matched
                .or_else(|| {
                    chosen_id
                        .as_deref()
                        .and_then(|id| id.strip_prefix(FALLBACK_NODE_OPTION_PREFIX))
                        .map(str::to_string)
                })
                .or_else(|| {
                    decision
                        .options
                        .iter()
                        .find(|o| o.recommended)
                        .and_then(|o| candidates.get(&o.id).cloned())
                })
                .or_else(|| candidates.values().next().cloned())
                .unwrap_or_else(|| "local".to_string());

            store::abandon_remote_runs(&state.db, &decision.task_id)?;
            if let Some(updated_task) = store::update_task(
                &state.db,
                &decision.task_id,
                UpdateOrchTaskParams {
                    requested_node_id: Some(Some(target)),
                    node_id: Some(None),
                    status: Some(OrchTaskStatus::Queued),
                    current_activity: Some(None),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated_task });
            }

            if let Err(err) = ticket_manager::start_retargeted_queued_task(state, &decision.task_id).await {
                eprintln!(
                    "[node_routing] failed to start retargeted task {}: {err}",
                    decision.task_id
                );
            }
            Ok(true)
        }
    }
}

pub async fn dismiss_pending_offline_fallbacks_for_node(
    state: &AppState,
    online_node_id: &str,
) -> usize {
    let Ok(tasks) = store::list_tasks_here(&state.db) else {
        return 0;
    };
    let mut dismissed_count = 0usize;

    for task in tasks {
        if task.status != OrchTaskStatus::NeedsDecision {
            continue;
        }
        let Ok(decisions) = store::list_decisions(&state.db, Some(&task.id)) else {
            continue;
        };
        let mut restored_node_name: Option<String> = None;

        for dec in decisions {
            if dec.status != "pending" {
                continue;
            }
            let Ok(Some(NodeRoutingDecisionMeta::NodeOfflineFallback {
                offline_node_id,
                offline_node_name,
                ..
            })) = get_decision_meta(&state.db, &dec.id)
            else {
                continue;
            };
            if offline_node_id != online_node_id {
                continue;
            }
            if let Ok(Some(dismissed)) =
                store::resolve_decision(&state.db, &dec.id, "dismissed", None)
            {
                dismissed_count += 1;
                restored_node_name = Some(offline_node_name);
                state.orchestrator.publish_event(
                    state,
                    OrchEvent::DecisionResolved {
                        decision: dismissed,
                        task_title: task.title.clone(),
                    },
                );
            }
        }

        if let Some(node_name) = restored_node_name {
            if store::count_pending_decisions_for_task(&state.db, &task.id).unwrap_or(0) == 0 {
                let reason = format!("Resuming on {node_name}");
                let _ = store::set_queue_reason(&state.db, &task.id, Some(&reason));
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        status: Some(OrchTaskStatus::Queued),
                        current_activity: Some(None),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                }
            }
        }
    }

    dismissed_count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::autonomy::{evaluate_decision, DecisionPolicy};
    use crate::orchestrator::decisions::resolve_decision_with_attachments;
    use crate::orchestrator::lifecycle_fixture::{fixture, within_deadline, Fixture};
    use crate::orchestrator::types::AutonomyMode;
    use crate::worker::protocol::{WorkerCapabilities, WorkerTelemetry, WORKER_PROTOCOL_VERSION};

    fn make_worker(
        id: &str,
        name: &str,
        status: WorkerNodeStatus,
        os: &str,
        gpu_model: Option<&str>,
        gpu_vram_mb: Option<u64>,
    ) -> WorkerNodeRecord {
        let now = Utc::now().to_rfc3339();
        WorkerNodeRecord {
            id: id.to_string(),
            worker_id: None,
            moved_to_hub: None,
            name: name.to_string(),
            tailscale_url: format!("http://100.64.0.1:47822/{id}"),
            token_secret_key: format!("worker/{id}/token"),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: true,
            routing_priority: 100,
            max_slots_override: None,
            status,
            capabilities: WorkerCapabilities {
                os: Some(os.to_string()),
                arch: Some("x86_64".to_string()),
                cpu_model: Some("AMD Ryzen 9".to_string()),
                gpu_model: gpu_model.map(str::to_string),
                gpu_vram_mb,
                protocol_version: Some(WORKER_PROTOCOL_VERSION),
                max_concurrent_tasks: 4,
                ..Default::default()
            },
            telemetry: WorkerTelemetry {
                cpu_cores: 16,
                ram_total_gb: 64.0,
                max_slots: 4,
                active_slots: 0,
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: Some(now.clone()),
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    #[test]
    fn deterministic_stack_proposals_highlight_gpu_worker() {
        let local_hw = LocalHardwareProfile {
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            cpu_model: Some("Apple M3 Max".to_string()),
            cpu_cores: 14,
            ram_total_gb: 36.0,
            gpu_model: None,
            gpu_vram_mb: None,
        };
        let gpu_worker = make_worker(
            "node_gpu",
            "RTX-Box",
            WorkerNodeStatus::Online,
            "linux",
            Some("NVIDIA RTX 4090"),
            Some(24576),
        );

        let proposals = build_deterministic_stack_proposals(&local_hw, &[gpu_worker]);
        assert_eq!(proposals.len(), 3);
        assert!(proposals[0].recommended);
        assert!(proposals[0].label.contains("RTX-Box"));
        assert!(proposals[0].routing_instructions.contains("RTX-Box"));
        assert_eq!(proposals[0].routing_mode, Some(NodeRoutingMode::Balanced));
        assert_eq!(
            proposals[1].routing_mode,
            Some(NodeRoutingMode::PreferWorkers)
        );
        assert_eq!(proposals[2].routing_mode, Some(NodeRoutingMode::LocalFirst));
    }

    #[tokio::test]
    async fn resolving_machine_routing_proposal_updates_settings_and_completes_card() {
        within_deadline(async {
            let f = fixture().await;
            let gpu_worker = make_worker(
                "node_gpu",
                "RTX-Box",
                WorkerNodeStatus::Online,
                "linux",
                Some("NVIDIA RTX 4090"),
                Some(24576),
            );
            f.state.db.insert_worker_node(&gpu_worker).unwrap();

            let local_hw = local_hardware_profile();
            let proposals = build_deterministic_stack_proposals(local_hw, std::slice::from_ref(&gpu_worker));
            let expected_instructions = proposals[0].routing_instructions.clone();
            let expected_mode = proposals[0].routing_mode.unwrap();
            let expected_opt_id = proposals[0].id.clone();

            let decision = create_stack_routing_proposal_card(
                &f.state,
                "pair:RTX-Box",
                local_hw,
                &[gpu_worker],
                proposals,
            )
            .expect("proposal card created");

            assert!(is_node_routing_decision(&f.state.db, &decision.id));
            let task_before = store::get_task(&f.state.db, &decision.task_id)
                .unwrap()
                .unwrap();
            assert_eq!(task_before.status, OrchTaskStatus::NeedsDecision);
            assert!(task_before.project_id.is_none());

            let resolved = resolve_decision_with_attachments(
                &f.state,
                &decision.id,
                "",
                Some(&expected_opt_id),
                None,
                true,
                Vec::new(),
                None,
                None,
                None,
            )
            .await
            .unwrap();
            assert_eq!(resolved.status, "resolved");

            let settings = f.state.db.get_settings().unwrap();
            assert_eq!(settings.node_routing_instructions, expected_instructions);
            assert_eq!(settings.node_routing_mode, expected_mode);

            let task_after = store::get_task(&f.state.db, &decision.task_id)
                .unwrap()
                .unwrap();
            assert_eq!(task_after.status, OrchTaskStatus::Completed);
            assert!(task_after.acknowledged_at.is_some());
            assert!(task_after.worktree_path.is_none());
            assert!(!f.state.orchestrator.is_task_active(&task_after.id).await);
        })
        .await;
    }

    fn queue_task_for_offline_node(f: &Fixture) -> String {
        let task = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Build shader pipeline".to_string(),
                goal: "Compile and verify shaders".to_string(),
                project_id: Some(f.project_id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-model".to_string(),
                requested_node_id: Some("node_offline".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        task.id
    }

    fn exclude_from_auto(f: &Fixture, ids: &[&str]) {
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                node_routing_excluded_nodes: Some(ids.iter().map(|s| s.to_string()).collect()),
                ..Default::default()
            })
            .unwrap();
    }

    #[tokio::test]
    async fn offline_fallback_candidates_skip_excluded_nodes() {
        within_deadline(async {
            let f = fixture().await;
            for (id, name, status) in [
                ("node_offline", "Linux-Build", WorkerNodeStatus::Offline),
                ("node_gpu", "RTX-Box", WorkerNodeStatus::Online),
            ] {
                f.state
                    .db
                    .insert_worker_node(&make_worker(id, name, status, "linux", None, None))
                    .unwrap();
            }

            let ids = |f: &Fixture| {
                collect_online_candidates(&f.state, "node_offline", true)
                    .into_iter()
                    .map(|c| c.id)
                    .collect::<Vec<_>>()
            };

            assert_eq!(ids(&f), vec!["node_gpu", "local"]);

            exclude_from_auto(&f, &[" NODE_GPU "]);
            assert_eq!(ids(&f), vec!["local"]);

            exclude_from_auto(&f, &["local"]);
            assert_eq!(ids(&f), vec!["node_gpu"]);

            exclude_from_auto(&f, &["local", "node_gpu"]);
            assert!(ids(&f).is_empty());
        })
        .await;
    }

    #[tokio::test]
    async fn offline_fallback_without_eligible_candidates_creates_no_card() {
        within_deadline(async {
            let f = fixture().await;
            f.state
                .db
                .insert_worker_node(&make_worker(
                    "node_offline",
                    "Linux-Build",
                    WorkerNodeStatus::Offline,
                    "linux",
                    None,
                    None,
                ))
                .unwrap();
            let task_id = queue_task_for_offline_node(&f);
            exclude_from_auto(&f, &["local"]);

            evaluate_offline_fallback(
                f.state.clone(),
                task_id.clone(),
                "node_offline".to_string(),
                "Linux-Build".to_string(),
            )
            .await;

            assert_eq!(
                store::count_pending_decisions_for_task(&f.state.db, &task_id).unwrap(),
                0
            );
        })
        .await;
    }

    #[tokio::test]
    async fn offline_fallback_resolution_and_reconnect_dismissal() {
        within_deadline(async {
            let f = fixture().await;
            let offline_worker = make_worker(
                "node_offline",
                "Linux-Build",
                WorkerNodeStatus::Offline,
                "linux",
                Some("NVIDIA RTX 4090"),
                Some(24576),
            );
            f.state.db.insert_worker_node(&offline_worker).unwrap();

            let task = store::create_task(
                &f.state.db,
                CreateOrchTaskParams {
                    title: "Build shader pipeline".to_string(),
                    goal: "Compile and verify shaders".to_string(),
                    project_id: Some(f.project_id.clone()),
                    agent_id: "mock".to_string(),
                    model: "mock-model".to_string(),
                    requested_node_id: Some("node_offline".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
            store::hold_prompt(&f.state.db, &task.id, "Compile and verify shaders").unwrap();
            store::set_queue_reason(&f.state.db, &task.id, Some("Waiting for Linux-Build")).unwrap();
            store::update_task(
                &f.state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Queued),
                    autonomy_mode: Some(AutonomyMode::Full),
                    node_id: Some(Some("node_offline".to_string())),
                    ..Default::default()
                },
            )
            .unwrap();

            let candidates = collect_online_candidates(&f.state, "node_offline", true);
            let pick = deterministic_fallback_pick(&candidates);
            assert_eq!(pick.as_ref().map(|(id, _)| id.as_str()), Some("local"));

            let decision = create_offline_fallback_card(
                &f.state,
                &task.id,
                "node_offline",
                "Linux-Build",
                Some("node_offline"),
                &candidates,
                pick.clone(),
            )
            .expect("offline fallback card created");

            let paused_task = store::get_task(&f.state.db, &task.id).unwrap().unwrap();
            assert_eq!(paused_task.status, OrchTaskStatus::NeedsDecision);
            assert_eq!(
                store::held_prompt(&f.state.db, &task.id).unwrap().as_deref(),
                Some("Compile and verify shaders")
            );
            assert_eq!(
                evaluate_decision(&paused_task, &decision),
                DecisionPolicy::PauseForUser {
                    reason: "node_routing_requires_user"
                }
            );

            resolve_decision_with_attachments(
                &f.state,
                &decision.id,
                "",
                Some(WAIT_FOR_NODE_OPTION_ID),
                None,
                true,
                Vec::new(),
                None,
                None,
                None,
            )
            .await
            .unwrap();
            let waiting_task = store::get_task(&f.state.db, &task.id).unwrap().unwrap();
            assert_eq!(waiting_task.status, OrchTaskStatus::Queued);
            assert_eq!(
                waiting_task.queue_reason.as_deref(),
                Some("Waiting for Linux-Build")
            );
            assert_eq!(
                waiting_task.requested_node_id.as_deref(),
                Some("node_offline")
            );

            let decision2 = create_offline_fallback_card(
                &f.state,
                &task.id,
                "node_offline",
                "Linux-Build",
                Some("node_offline"),
                &candidates,
                pick.clone(),
            )
            .expect("second offline fallback card created");

            let dismissed =
                dismiss_pending_offline_fallbacks_for_node(&f.state, "node_offline").await;
            assert_eq!(dismissed, 1);
            let dec2_after = store::get_decision(&f.state.db, &decision2.id)
                .unwrap()
                .unwrap();
            assert_eq!(dec2_after.status, "dismissed");
            let queued_after_reconnect = store::get_task(&f.state.db, &task.id).unwrap().unwrap();
            assert_eq!(queued_after_reconnect.status, OrchTaskStatus::Queued);

            let decision3 = create_offline_fallback_card(
                &f.state,
                &task.id,
                "node_offline",
                "Linux-Build",
                Some("node_offline"),
                &candidates,
                pick.clone(),
            )
            .expect("third offline fallback card created");

            f.state
                .db
                .patch_settings(PatchSettingsReq {
                    compute_queue_paused: Some(true),
                    compute_caps_enabled: Some(true),
                    ..Default::default()
                })
                .unwrap();

            resolve_decision_with_attachments(
                &f.state,
                &decision3.id,
                "",
                Some("fallback_node:local"),
                None,
                true,
                Vec::new(),
                None,
                None,
                None,
            )
            .await
            .unwrap();

            let retargeted = store::get_task(&f.state.db, &task.id).unwrap().unwrap();
            assert_eq!(retargeted.requested_node_id.as_deref(), Some("local"));
            assert_eq!(retargeted.node_id, None);
            assert_eq!(retargeted.status, OrchTaskStatus::Queued);
        })
        .await;
    }
}
