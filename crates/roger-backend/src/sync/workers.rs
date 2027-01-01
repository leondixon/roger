use super::hold;
use super::link::Link;
use crate::app::ServerState;
use crate::coordination::orchestrator::store;
use crate::events::ServerEvent;
use roger_worker::protocol::{WorkerNodeStatus, WorkerNodeView};
use chrono::Utc;
use roger_protocol::{
    AdoptReply, HeldWorker, HubInfo, HubWorkerView, HubWorkersResponse, MachineRole,
    WorkerAdoptReq,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;

const WORKER_SYNC_INTERVAL: Duration = Duration::from_secs(10);
const HUB_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const HUB_ADOPT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Default)]
pub(crate) struct CachedHubWorkers {
    pub hub_name: String,
    pub reachable: bool,
    pub as_of: Option<String>,
    pub views: Vec<WorkerNodeView>,
    pub roster_workers: Vec<HubWorkerView>,
    pub held_reasons: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct WorkersListEnvelope {
    #[serde(default)]
    workers: Vec<WorkerNodeView>,
}

fn roster_from_views(views: &[WorkerNodeView]) -> Vec<HubWorkerView> {
    views
        .iter()
        .map(|view| {
            let max_slots = view.max_slots_override.unwrap_or_else(|| {
                if view.capabilities.max_concurrent_tasks > 0 {
                    view.capabilities.max_concurrent_tasks
                } else {
                    view.telemetry.max_slots.max(1)
                }
            });
            HubWorkerView {
                id: view.id.clone(),
                name: view.name.clone(),
                enabled: view.enabled,
                no_project_work: view.no_project_work,
                status: match view.status {
                    WorkerNodeStatus::Online => roger_protocol::WorkerNodeStatus::Online,
                    WorkerNodeStatus::Degraded => roger_protocol::WorkerNodeStatus::Degraded,
                    WorkerNodeStatus::Draining => roger_protocol::WorkerNodeStatus::Draining,
                    WorkerNodeStatus::Offline => roger_protocol::WorkerNodeStatus::Offline,
                },
                active_slots: u32::try_from(view.telemetry.active_slots).unwrap_or(u32::MAX),
                max_slots,
                providers: view
                    .capabilities
                    .agents
                    .iter()
                    .filter(|a| a.available)
                    .map(|a| a.id.clone())
                    .collect(),
                last_seen_at: view.last_seen_at.clone(),
            }
        })
        .collect()
}

pub(crate) fn held_workers_for(state: &ServerState) -> Vec<HeldWorker> {
    if state.is_hub() {
        return Vec::new();
    }
    let nodes = state.db.list_worker_nodes().unwrap_or_default();
    let unfinished = store::unfinished_by_node(&state.db).unwrap_or_default();
    let reasons = hold(&state.sync.cached_workers).held_reasons.clone();
    let role = state.machine_role();
    nodes
        .into_iter()
        .filter(|n| n.moved_to_hub.is_none())
        .map(|n| {
            let count = unfinished.get(&n.id).copied().unwrap_or(0);
            let waiting_for = match role {
                MachineRole::Member => reasons.get(&n.id).cloned(),
                MachineRole::NotSetUp | MachineRole::Worker | MachineRole::Unknown => {
                    Some("no new threads".to_string())
                }
                MachineRole::Hub => None,
            };
            HeldWorker {
                id: n.id,
                name: n.name,
                unfinished_threads: count,
                waiting_for,
            }
        })
        .collect()
}

pub(crate) async fn refresh_hub_workers(
    state: &ServerState,
) -> (Vec<WorkerNodeView>, HubWorkersResponse) {
    let Some(link) = state.sync.link() else {
        let held = held_workers_for(state);
        return (
            Vec::new(),
            HubWorkersResponse {
                hub_name: String::new(),
                reachable: false,
                as_of: None,
                workers: Vec::new(),
                held,
            },
        );
    };

    let fetched = link
        .request(reqwest::Method::GET, "/api/workers")
        .timeout(HUB_FETCH_TIMEOUT)
        .send()
        .await;

    let fetched_views = match fetched {
        Ok(resp) if resp.status().is_success() => resp
            .json::<WorkersListEnvelope>()
            .await
            .ok()
            .map(|env| env.workers),
        _ => None,
    };

    let hub_name_now = state.sync.hub_name().unwrap_or_default();
    let held = held_workers_for(state);

    let (views, roster, views_changed, roster_changed) = {
        let mut cache = hold(&state.sync.cached_workers);
        if !hub_name_now.is_empty() {
            cache.hub_name = hub_name_now;
        }
        let prev_views = cache.views.clone();
        let prev_roster = HubWorkersResponse {
            hub_name: cache.hub_name.clone(),
            reachable: cache.reachable,
            as_of: cache.as_of.clone(),
            workers: cache.roster_workers.clone(),
            held: held.clone(),
        };

        if let Some(views) = fetched_views {
            cache.reachable = true;
            cache.as_of = Some(Utc::now().to_rfc3339());
            cache.roster_workers = roster_from_views(&views);
            cache.views = views;
        } else {
            cache.reachable = false;
        }

        let next_roster = HubWorkersResponse {
            hub_name: cache.hub_name.clone(),
            reachable: cache.reachable,
            as_of: cache.as_of.clone(),
            workers: cache.roster_workers.clone(),
            held,
        };
        let views_changed = prev_views != cache.views;
        let roster_changed = prev_roster.reachable != next_roster.reachable
            || prev_roster.hub_name != next_roster.hub_name
            || prev_roster.workers != next_roster.workers
            || prev_roster.held != next_roster.held;
        (cache.views.clone(), next_roster, views_changed, roster_changed)
    };

    if views_changed {
        state
            .events
            .publish(ServerEvent::WorkersUpdated(views.clone()));
    }
    if views_changed || roster_changed {
        state
            .events
            .publish(ServerEvent::HubWorkersUpdated(roster.clone()));
    }
    (views, roster)
}

async fn resolve_hub_machine_id(state: &ServerState, link: &Link) -> Option<String> {
    if let Some(id) = state.sync.hub_id().filter(|s| !s.trim().is_empty()) {
        return Some(id);
    }
    let resp = link
        .request(reqwest::Method::GET, "/api/hub")
        .timeout(HUB_FETCH_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let info = resp.json::<HubInfo>().await.ok()?;
    let id = info.machine_id.trim().to_string();
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

pub(crate) async fn move_held_workers_once(state: &ServerState) {
    if state.machine_role() != MachineRole::Member || state.hub_transfer.is_busy() {
        return;
    }
    let Some(link) = state.sync.link() else {
        return;
    };
    let held_nodes: Vec<_> = state
        .db
        .list_worker_nodes()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n.moved_to_hub.is_none())
        .collect();
    if held_nodes.is_empty() {
        hold(&state.sync.cached_workers).held_reasons.clear();
        return;
    }

    let unfinished = store::unfinished_by_node(&state.db).unwrap_or_default();
    let mut moved_any = false;
    let mut hub_machine_id: Option<String> = None;

    for node in held_nodes {
        let count = unfinished.get(&node.id).copied().unwrap_or(0);
        if count > 0 {
            hold(&state.sync.cached_workers)
                .held_reasons
                .remove(&node.id);
            continue;
        }

        let token = match state.mcp.secrets().get(&node.token_secret_key) {
            Ok(Some(t)) if !t.trim().is_empty() => t.trim().to_string(),
            _ => {
                hold(&state.sync.cached_workers)
                    .held_reasons
                    .insert(node.id.clone(), "Missing pairing token".to_string());
                continue;
            }
        };

        let mut worker_id = node
            .worker_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if worker_id.is_none() {
            if let Ok(probe) = state.workers.probe_node(&node.tailscale_url, &token).await {
                let id = probe.node_id.trim();
                if !id.is_empty() {
                    let _ = state.db.set_worker_node_worker_id(&node.id, id);
                    worker_id = Some(id.to_string());
                }
            }
        }

        if hub_machine_id.is_none() {
            hub_machine_id = resolve_hub_machine_id(state, &link).await;
        }
        let Some(ref target_hub_id) = hub_machine_id else {
            hold(&state.sync.cached_workers)
                .held_reasons
                .insert(node.id.clone(), "Waiting for hub".to_string());
            continue;
        };

        state.workers.disconnect_node(&node.id).await;

        let req = WorkerAdoptReq {
            name: node.name.clone(),
            tailscale_url: node.tailscale_url.clone(),
            pairing_token: token,
            worker_id,
            auto_sync_configs: node.auto_sync_configs,
            routing_priority: Some(node.routing_priority),
            max_slots_override: node.max_slots_override,
            enabled: node.enabled,
            no_project_work: node.no_project_work,
            projects_root: node.capabilities.projects_root.clone(),
        };

        let resp = link
            .request(reqwest::Method::POST, "/api/workers/adopt")
            .timeout(HUB_ADOPT_TIMEOUT)
            .json(&req)
            .send()
            .await;

        match resp {
            Ok(r) if r.status().is_success() => {
                if r.json::<AdoptReply>().await.is_ok() {
                    if let Err(err) = state
                        .db
                        .set_worker_node_moved_to_hub(&node.id, Some(target_hub_id))
                    {
                        eprintln!(
                            "[sync] could not mark worker {} moved to hub: {err}",
                            node.id
                        );
                    } else {
                        hold(&state.sync.cached_workers)
                            .held_reasons
                            .remove(&node.id);
                        moved_any = true;
                    }
                } else {
                    hold(&state.sync.cached_workers).held_reasons.insert(
                        node.id.clone(),
                        "Update the hub to move this worker".to_string(),
                    );
                }
            }
            Ok(r) if r.status().as_u16() == 404 => {
                hold(&state.sync.cached_workers).held_reasons.insert(
                    node.id.clone(),
                    "Update the hub to move this worker".to_string(),
                );
            }
            Ok(r) if r.status().is_server_error() => {
                hold(&state.sync.cached_workers)
                    .held_reasons
                    .insert(node.id.clone(), "Waiting for hub".to_string());
            }
            Ok(r) => {
                let msg = r
                    .json::<serde_json::Value>()
                    .await
                    .ok()
                    .and_then(|v| v["error"].as_str().map(str::to_string))
                    .unwrap_or_else(|| "Waiting for hub".to_string());
                hold(&state.sync.cached_workers)
                    .held_reasons
                    .insert(node.id.clone(), msg);
            }
            Err(_) => {
                hold(&state.sync.cached_workers)
                    .held_reasons
                    .insert(node.id.clone(), "Waiting for hub".to_string());
            }
        }
    }

    if moved_any {
        let _ = refresh_hub_workers(state).await;
    }
}

pub(super) async fn keep_syncing_workers(state: ServerState) {
    loop {
        if state.sync.is_closing() {
            break;
        }
        let _ = refresh_hub_workers(&state).await;
        move_held_workers_once(&state).await;
        tokio::select! {
            () = tokio::time::sleep(WORKER_SYNC_INTERVAL) => {}
            () = state.sync.nudged.notified() => {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}
