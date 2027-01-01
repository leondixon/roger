use crate::state::{AppState, AuthContext};
use crate::orchestrator::store;
use crate::orchestrator::types::OrchEvent;
use crate::mcp::secrets::{write_private, SecretStore};
use crate::mcp::server::protocol::{arg_bool, arg_required_str, arg_str, ToolOutput};
use crate::worker::protocol::{
    normalize_tailscale_url, WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerPairReq,
    WorkerSetProjectsRootReq, WorkerTelemetry,
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequestParts, Path as AxumPath, State},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use roger_protocol::{
    ExistingWorkerRef, WorkerAgentCapability as ProtoWorkerAgentCapability,
    WorkerCapabilities as ProtoWorkerCapabilities, WorkerNodeStatus as ProtoWorkerNodeStatus,
    WorkerPairCard, WorkerPairCardStatus, WorkerPairCardUpdate, WorkerPairProbePreview,
    WorkerPairProbeReq, WorkerPairProbeState, WorkerPairSubmitReq,
    WorkerTelemetry as ProtoWorkerTelemetry,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

const MAX_BODY: usize = 64 * 1024;
const CARDS_FILENAME: &str = "worker_pair_cards.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairCardError {
    NotFound(String),
    Invalid(String),
    Conflict(String),
    Failed(String),
}

impl PairCardError {
    pub fn message(&self) -> &str {
        match self {
            Self::NotFound(m) | Self::Invalid(m) | Self::Conflict(m) | Self::Failed(m) => m,
        }
    }

    fn gone() -> Self {
        Self::NotFound("That worker pairing card has already been closed.".into())
    }
}

impl IntoResponse for PairCardError {
    fn into_response(self) -> Response {
        let status = match self {
            PairCardError::NotFound(_) => StatusCode::NOT_FOUND,
            PairCardError::Invalid(_) => StatusCode::BAD_REQUEST,
            PairCardError::Conflict(_) => StatusCode::CONFLICT,
            PairCardError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        error_response(status, self.message())
    }
}

#[derive(Debug, Deserialize)]
pub struct OpenPairCardReq {
    pub name: String,
    pub worker_url: String,
    #[serde(default)]
    pub pairing_token: Option<String>,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default = "default_auto_sync")]
    pub auto_sync_configs: bool,
    #[serde(default)]
    pub projects_root: Option<String>,
    #[serde(default)]
    pub source_task_id: Option<String>,
    #[serde(default)]
    pub source_title: Option<String>,
}

fn default_auto_sync() -> bool {
    true
}

#[derive(Clone)]
pub struct WorkerPairCards {
    path: Arc<PathBuf>,
    secrets: SecretStore,
    cards: Arc<Mutex<Vec<WorkerPairCard>>>,
}

impl WorkerPairCards {
    pub fn open(data_dir: &Path, secrets: SecretStore) -> Self {
        let path = data_dir.join(CARDS_FILENAME);
        let cards = load_cards(&path);
        Self {
            path: Arc::new(path),
            secrets,
            cards: Arc::new(Mutex::new(cards)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<WorkerPairCard>> {
        self.cards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn persist(&self, cards: &[WorkerPairCard]) -> Result<(), PairCardError> {
        let bytes = serde_json::to_vec_pretty(cards)
            .map_err(|e| PairCardError::Failed(format!("Serialize worker pair cards: {e}")))?;
        write_private(&self.path, &bytes).map_err(|e| {
            PairCardError::Failed(format!("Roger couldn't save the worker pairing card: {e}"))
        })
    }

    fn publish(state: &AppState, card_id: &str, card: Option<WorkerPairCard>) {
        state.orchestrator.publish_event(
            state,
            OrchEvent::WorkerPairCardUpdated {
                update: WorkerPairCardUpdate {
                    card_id: card_id.to_string(),
                    card: card.map(Box::new),
                },
            },
        );
    }

    pub fn open_tool(&self, state: &AppState, auth: &AuthContext, args: &Value) -> ToolOutput {
        open_tool(state, auth, args)
    }

    pub fn list(&self, state: &AppState) -> Vec<WorkerPairCard> {
        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        let mut cards = self.lock();
        let mut changed = false;
        for card in cards.iter_mut() {
            let matched = find_existing_worker(&nodes, &card.worker_url);
            if card.existing_worker != matched {
                card.existing_worker = matched;
                changed = true;
            }
        }
        if changed {
            let _ = self.persist(&cards);
        }
        cards.clone()
    }

    pub fn open_or_update(
        &self,
        state: &AppState,
        req: OpenPairCardReq,
    ) -> Result<WorkerPairCard, PairCardError> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(PairCardError::Conflict(err));
        }
        let OpenPairCardReq {
            name,
            worker_url,
            pairing_token,
            node_id,
            auto_sync_configs,
            projects_root,
            source_task_id,
            source_title,
        } = req;
        let trimmed_name = name.trim().to_string();
        if trimmed_name.is_empty() {
            return Err(PairCardError::Invalid("Worker name is required.".into()));
        }
        let normalized_url =
            normalize_tailscale_url(&worker_url).map_err(PairCardError::Invalid)?;
        let clean_token = pairing_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let clean_node_id = node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let clean_projects_root = projects_root
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        let existing_worker = find_existing_worker(&nodes, &normalized_url);
        let now = Utc::now().to_rfc3339();

        let mut cards = self.lock();
        let existing_idx = cards.iter().position(|c| {
            c.state == WorkerPairCardStatus::Pending
                && normalize_url_key(&c.worker_url) == normalized_url
        });

        let index = if let Some(idx) = existing_idx {
            let card_id = cards[idx].id.clone();
            if let Some(ref token) = clean_token {
                self.secrets
                    .set(&token_secret_key(&card_id), token)
                    .map_err(PairCardError::Failed)?;
            }
            let card = &mut cards[idx];
            card.name = trimmed_name;
            card.worker_url = normalized_url;
            if clean_node_id.is_some() {
                card.node_id = clean_node_id;
            }
            if let Some(ref token) = clean_token {
                card.has_token = true;
                card.token_preview = Some(format_token_preview(token));
            }
            card.auto_sync_configs = auto_sync_configs;
            if clean_projects_root.is_some() {
                card.projects_root = clean_projects_root;
            }
            if source_task_id.is_some() {
                card.source_task_id = source_task_id;
                card.source_title = source_title;
            }
            card.existing_worker = existing_worker;
            card.probe = None;
            card.error = None;
            card.updated_at = now;
            idx
        } else {
            let card_id = format!("wpair-{}", Uuid::new_v4());
            let (has_token, token_preview) = match clean_token {
                Some(ref token) => {
                    self.secrets
                        .set(&token_secret_key(&card_id), token)
                        .map_err(PairCardError::Failed)?;
                    (true, Some(format_token_preview(token)))
                }
                None => (false, None),
            };
            let card = WorkerPairCard {
                id: card_id,
                name: trimmed_name,
                worker_url: normalized_url,
                node_id: clean_node_id,
                has_token,
                token_preview,
                auto_sync_configs,
                projects_root: clean_projects_root,
                source_task_id,
                source_title,
                existing_worker,
                probe: None,
                state: WorkerPairCardStatus::Pending,
                error: None,
                created_at: now.clone(),
                updated_at: now,
            };
            cards.push(card);
            cards.len() - 1
        };

        self.persist(&cards)?;
        let out = cards[index].clone();
        Self::publish(state, &out.id, Some(out.clone()));
        Ok(out)
    }

    pub async fn probe_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: WorkerPairProbeReq,
    ) -> Result<WorkerPairCard, PairCardError> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(PairCardError::Conflict(err));
        }
        let (base_url, expected_node_id) = {
            let cards = self.lock();
            let card = cards
                .iter()
                .find(|c| c.id == card_id)
                .ok_or_else(PairCardError::gone)?;
            (card.worker_url.clone(), card.node_id.clone())
        };

        let raw_url = req
            .worker_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&base_url);
        let url = normalize_tailscale_url(raw_url).map_err(PairCardError::Invalid)?;

        let override_token = req
            .pairing_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let token = self.resolve_token(card_id, override_token.as_deref())?;
        let probe_res = state.workers.probe_node(&url, &token).await;

        let probe_passed = probe_res.is_ok();
        let probe_state = match probe_res {
            Ok(probe) => {
                let normalized_caps = probe.normalized_capabilities();
                let mismatch = state
                    .workers
                    .classify_capabilities_mismatch(&normalized_caps);
                let node_id_matches = expected_node_id.as_deref().map(|expected| {
                    expected
                        .trim()
                        .eq_ignore_ascii_case(probe.node_id.trim())
                });
                WorkerPairProbeState::Passed(Box::new(WorkerPairProbePreview {
                    node_id: probe.node_id,
                    node_id_matches,
                    hostname: probe.hostname,
                    capabilities: to_protocol_capabilities(normalized_caps),
                    telemetry: to_protocol_telemetry(probe.telemetry),
                    mismatch,
                }))
            }
            Err(error) => WorkerPairProbeState::Failed { error },
        };

        if probe_passed {
            if let Some(ref new_token) = override_token {
                self.secrets
                    .set(&token_secret_key(card_id), new_token)
                    .map_err(PairCardError::Failed)?;
            }
        }

        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        let existing_worker = find_existing_worker(&nodes, &url);
        let now = Utc::now().to_rfc3339();

        let mut cards = self.lock();
        let idx = cards
            .iter()
            .position(|c| c.id == card_id)
            .ok_or_else(PairCardError::gone)?;
        cards[idx].worker_url = url;
        if probe_passed {
            if let Some(ref new_token) = override_token {
                cards[idx].has_token = true;
                cards[idx].token_preview = Some(format_token_preview(new_token));
            }
        }
        cards[idx].existing_worker = existing_worker;
        cards[idx].probe = Some(probe_state);
        cards[idx].error = None;
        cards[idx].updated_at = now;
        self.persist(&cards)?;
        let out = cards[idx].clone();
        Self::publish(state, &out.id, Some(out.clone()));
        Ok(out)
    }

    pub async fn pair_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: WorkerPairSubmitReq,
    ) -> Result<WorkerPairCard, PairCardError> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(PairCardError::Conflict(err));
        }
        let trimmed_name = req.name.trim().to_string();
        if trimmed_name.is_empty() {
            return Err(PairCardError::Invalid("Worker name is required.".into()));
        }
        let normalized_url =
            normalize_tailscale_url(&req.worker_url).map_err(PairCardError::Invalid)?;
        let token = self.resolve_token(card_id, req.pairing_token.as_deref())?;
        let clean_projects_root = req
            .projects_root
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(PairCardError::gone)?;
            match cards[idx].state {
                WorkerPairCardStatus::Pairing => {
                    return Err(PairCardError::Conflict(
                        "This worker is already being paired.".into(),
                    ));
                }
                WorkerPairCardStatus::Paired { .. } => {
                    return Err(PairCardError::Conflict(
                        "This worker pairing card is already paired.".into(),
                    ));
                }
                _ => {}
            }
            cards[idx].name = trimmed_name.clone();
            cards[idx].worker_url = normalized_url.clone();
            cards[idx].auto_sync_configs = req.auto_sync_configs;
            cards[idx].projects_root = clean_projects_root.clone();
            cards[idx].state = WorkerPairCardStatus::Pairing;
            cards[idx].error = None;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            let snapshot = cards[idx].clone();
            Self::publish(state, card_id, Some(snapshot));
        }

        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        let existing = find_existing_worker(&nodes, &normalized_url);
        let token_for_root = token.clone();

        let pair_outcome = if let Some(ref existing_ref) = existing {
            state
                .workers
                .update_existing_node_verified(
                    state,
                    &existing_ref.id,
                    &trimmed_name,
                    &normalized_url,
                    &token,
                    req.auto_sync_configs,
                )
                .await
                .map(|view| (view, true))
        } else {
            state
                .workers
                .pair_node(
                    state,
                    WorkerPairReq {
                        name: trimmed_name.clone(),
                        tailscale_url: normalized_url.clone(),
                        pairing_token: token,
                        auto_sync_configs: req.auto_sync_configs,
                        routing_priority: None,
                        max_slots_override: None,
                        projects_root: clean_projects_root.clone(),
                        no_project_work: None,
                    },
                )
                .await
                .map(|view| (view, false))
        };

        match pair_outcome {
            Ok((view, updated_existing)) => {
                if let Some(ref root) = clean_projects_root {
                    forward_projects_root(state, &view.id, &normalized_url, &token_for_root, root)
                        .await;
                }
                let _ = self.secrets.remove(&token_secret_key(card_id));
                let updated_nodes = state.db.list_worker_nodes().unwrap_or_default();
                let refreshed_existing = find_existing_worker(&updated_nodes, &normalized_url);
                let mut cards = self.lock();
                let idx = cards
                    .iter()
                    .position(|c| c.id == card_id)
                    .ok_or_else(PairCardError::gone)?;
                cards[idx].existing_worker = refreshed_existing;
                cards[idx].state = WorkerPairCardStatus::Paired {
                    worker_id: view.id,
                    updated_existing,
                };
                cards[idx].error = None;
                cards[idx].updated_at = Utc::now().to_rfc3339();
                self.persist(&cards)?;
                let out = cards[idx].clone();
                Self::publish(state, &out.id, Some(out.clone()));
                Ok(out)
            }
            Err(err) => {
                let mut cards = self.lock();
                if let Some(idx) = cards.iter().position(|c| c.id == card_id) {
                    cards[idx].state = WorkerPairCardStatus::Pending;
                    cards[idx].error = Some(err.clone());
                    cards[idx].updated_at = Utc::now().to_rfc3339();
                    let _ = self.persist(&cards);
                    let snapshot = cards[idx].clone();
                    Self::publish(state, card_id, Some(snapshot));
                }
                Err(PairCardError::Invalid(err))
            }
        }
    }

    pub fn dismiss(&self, state: &AppState, card_id: &str) -> Result<(), PairCardError> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(PairCardError::Conflict(err));
        }
        let mut cards = self.lock();
        cards.retain(|c| c.id != card_id);
        self.persist(&cards)?;
        let _ = self.secrets.remove(&token_secret_key(card_id));
        Self::publish(state, card_id, None);
        Ok(())
    }

    fn resolve_token(
        &self,
        card_id: &str,
        override_token: Option<&str>,
    ) -> Result<String, PairCardError> {
        if let Some(token) = override_token.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(token.to_string());
        }
        let stored = self
            .secrets
            .get(&token_secret_key(card_id))
            .map_err(PairCardError::Failed)?;
        stored
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PairCardError::Invalid("Pairing token is required.".into()))
    }
}

pub fn open_tool(state: &AppState, auth: &AuthContext, args: &Value) -> ToolOutput {
    match open_from_tool(state, auth, args) {
        Ok(val) => ToolOutput::ok_json(&val),
        Err(err) => ToolOutput::err(err),
    }
}

fn open_from_tool(state: &AppState, auth: &AuthContext, args: &Value) -> Result<Value, String> {
    let name = arg_required_str(args, &["name"])?;
    let worker_url = arg_required_str(args, &["worker_url"])?;
    let pairing_token = arg_str(args, "pairing_token");
    let node_id = arg_str(args, "node_id");
    let auto_sync_configs = arg_bool(args, "auto_sync_configs").unwrap_or(true);
    let projects_root = arg_str(args, "projects_root");

    let (source_task_id, source_title) = match auth {
        AuthContext::AgentSession(info) if info.chat_id.starts_with("otask_") => {
            let title = store::get_task(&state.db, &info.chat_id)
                .ok()
                .flatten()
                .map(|t| t.title)
                .filter(|t| !t.trim().is_empty());
            (Some(info.chat_id.clone()), title)
        }
        _ => (None, None),
    };

    let card = state
        .worker_pair_cards
        .open_or_update(
            state,
            OpenPairCardReq {
                name,
                worker_url,
                pairing_token,
                node_id,
                auto_sync_configs,
                projects_root,
                source_task_id,
                source_title,
            },
        )
        .map_err(|e| e.message().to_string())?;

    let already_paired = card.existing_worker.is_some();
    let status = if already_paired {
        format!(
            "A Pair Worker card for {} is open in the card deck to update and reconnect the existing worker.",
            card.name
        )
    } else {
        format!(
            "A Pair Worker card for {} is open in the card deck; finish pairing there.",
            card.name
        )
    };

    Ok(json!({
        "opened": true,
        "card_id": card.id,
        "already_paired": already_paired,
        "status": status,
    }))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workers/pair-cards", get(list_cards).post(open_card))
        .route("/api/workers/pair-cards/{id}/probe", post(probe_card))
        .route("/api/workers/pair-cards/{id}/pair", post(pair_card))
        .route("/api/workers/pair-cards/{id}/dismiss", post(dismiss_card))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

pub(super) struct UiOnly;

impl<S: Send + Sync> FromRequestParts<S> for UiOnly {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        match parts.extensions.get::<AuthContext>() {
            Some(AuthContext::AgentSession(_)) => Err(error_response(
                StatusCode::FORBIDDEN,
                "Only you can do this, from the card in Roger.",
            )),
            _ => Ok(Self),
        }
    }
}

fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, PairCardError> {
    serde_json::from_slice(body)
        .map_err(|_| PairCardError::Invalid("Roger couldn't read that request.".into()))
}

fn respond<T: serde::Serialize>(result: Result<T, PairCardError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn list_cards(_: UiOnly, State(state): State<AppState>) -> Response {
    if !state.server.owns_workers() {
        return Json(Vec::<WorkerPairCard>::new()).into_response();
    }
    Json(state.worker_pair_cards.list(&state)).into_response()
}

async fn open_card(_: UiOnly, State(state): State<AppState>, body: Bytes) -> Response {
    respond(
        parse_body::<OpenPairCardReq>(&body)
            .and_then(|req| state.worker_pair_cards.open_or_update(&state, req)),
    )
}

async fn probe_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: WorkerPairProbeReq = if body.is_empty() {
                WorkerPairProbeReq::default()
            } else {
                parse_body(&body)?
            };
            state
                .worker_pair_cards
                .probe_card(&state, &id, req)
                .await
        }
        .await,
    )
}

async fn pair_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: WorkerPairSubmitReq = parse_body(&body)?;
            state.worker_pair_cards.pair_card(&state, &id, req).await
        }
        .await,
    )
}

async fn dismiss_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    respond(
        state
            .worker_pair_cards
            .dismiss(&state, &id)
            .map(|()| json!({ "dismissed": true })),
    )
}

fn token_secret_key(card_id: &str) -> String {
    format!("worker_pair_card/{card_id}/token")
}

fn format_token_preview(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if token.starts_with("rgw_") && chars.len() > 8 {
        let last4: String = chars[chars.len() - 4..].iter().collect();
        format!("rgw_••••••••{last4}")
    } else if chars.len() > 4 {
        let last4: String = chars[chars.len() - 4..].iter().collect();
        format!("••••••••{last4}")
    } else {
        "••••••••".to_string()
    }
}

fn normalize_url_key(url: &str) -> String {
    normalize_tailscale_url(url)
        .unwrap_or_else(|_| url.trim().trim_end_matches('/').to_string())
}

fn find_existing_worker(nodes: &[WorkerNodeRecord], normalized_url: &str) -> Option<ExistingWorkerRef> {
    nodes
        .iter()
        .find(|n| n.moved_to_hub.is_none() && normalize_url_key(&n.tailscale_url) == normalized_url)
        .map(|n| ExistingWorkerRef {
            id: n.id.clone(),
            name: n.name.clone(),
            status: to_protocol_status(n.status),
        })
}

fn load_cards(path: &Path) -> Vec<WorkerPairCard> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!(
            "[worker-pair-card] ignoring unreadable {}: {e}",
            path.display()
        );
        Vec::new()
    })
}

fn to_protocol_status(status: WorkerNodeStatus) -> ProtoWorkerNodeStatus {
    match status {
        WorkerNodeStatus::Online => ProtoWorkerNodeStatus::Online,
        WorkerNodeStatus::Degraded => ProtoWorkerNodeStatus::Degraded,
        WorkerNodeStatus::Draining => ProtoWorkerNodeStatus::Draining,
        WorkerNodeStatus::Offline => ProtoWorkerNodeStatus::Offline,
    }
}

fn to_protocol_capabilities(caps: WorkerCapabilities) -> ProtoWorkerCapabilities {
    ProtoWorkerCapabilities {
        agents: caps
            .agents
            .into_iter()
            .map(|a| ProtoWorkerAgentCapability {
                id: a.id,
                available: a.available,
                version: a.version,
                logged_in: a.logged_in,
                problem: a.problem,
            })
            .collect(),
        max_concurrent_tasks: caps.max_concurrent_tasks,
        max_heavy_commands: caps.max_heavy_commands,
        cached_project_ids: caps.cached_project_ids,
        supports_browser_capture: caps.supports_browser_capture,
        supports_projectless_tasks: caps.supports_projectless_tasks,
        supports_turbo_leads: caps.supports_turbo_leads,
        supports_terminal: caps.supports_terminal,
        worker_version: caps.worker_version,
        hostname: caps.hostname,
        os: caps.os,
        arch: caps.arch,
        target: caps.target,
        build_id: caps.build_id,
        commit: caps.commit,
        build_profile: caps.build_profile,
        commit_epoch: caps.commit_epoch,
        built_at_epoch: caps.built_at_epoch,
        git_dirty: caps.git_dirty,
        protocol_version: caps.protocol_version,
        can_self_update: caps.can_self_update,
        can_git_update: caps.can_git_update,
        cpu_model: caps.cpu_model,
        gpu_model: caps.gpu_model,
        gpu_vram_mb: caps.gpu_vram_mb,
        projects_root: caps.projects_root,
        repo_paths: caps.repo_paths,
        supports_block_run: caps.supports_block_run,
        supports_tool_install: caps.supports_tool_install,
        missing_tools: caps.missing_tools,
    }
}

fn to_protocol_telemetry(telemetry: WorkerTelemetry) -> ProtoWorkerTelemetry {
    ProtoWorkerTelemetry {
        cpu_pct: telemetry.cpu_pct,
        gpu_pct: telemetry.gpu_pct,
        ram_pct: telemetry.ram_pct,
        ram_used_gb: telemetry.ram_used_gb,
        ram_total_gb: telemetry.ram_total_gb,
        gpu_mem_used_mb: telemetry.gpu_mem_used_mb,
        gpu_mem_total_mb: telemetry.gpu_mem_total_mb,
        cpu_cores: telemetry.cpu_cores,
        throttled_metrics: telemetry.throttled_metrics,
        active_slots: telemetry.active_slots,
        max_slots: telemetry.max_slots,
        active_task_ids: telemetry.active_task_ids,
        open_terminals: telemetry.open_terminals,
        running_execs: telemetry.running_execs,
        load: telemetry.load,
    }
}

async fn forward_projects_root(
    state: &AppState,
    worker_id: &str,
    base_url: &str,
    token: &str,
    projects_root: &str,
) {
    let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    else {
        return;
    };
    let url = format!("{}/worker/projects-root", base_url.trim_end_matches('/'));
    let resp = client
        .put(&url)
        .bearer_auth(token)
        .json(&WorkerSetProjectsRootReq {
            projects_root: projects_root.to_string(),
        })
        .send()
        .await;
    let Ok(resp) = resp else {
        return;
    };
    if !resp.status().is_success() {
        return;
    }
    if let Ok(Some(node)) = state.db.get_worker_node(worker_id) {
        let mut caps = node.capabilities;
        caps.projects_root = Some(projects_root.to_string());
        let _ = state.db.update_worker_node_runtime(
            worker_id,
            node.status,
            Some(&caps),
            None,
            None,
            None,
            None,
            None,
        );
        state.workers.publish_views(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use crate::worker::protocol::{WorkerAgentCapability, WorkerProbeResponse};
    use axum::http::HeaderMap;
    use axum::routing::put;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn pair_card_accepts_and_forwards_projects_root() {
        let tmp = std::env::temp_dir().join(format!("roger-pair-card-root-{}", Uuid::new_v4()));
        let data = tmp.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let db = Database::open(&data).unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let state = AppState::new_with_data_dir(db, agents, data, 0);

        let token = "rgw_projects_root_test_1234";
        let received_root: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let received_root_clone = received_root.clone();
        let mock_app = Router::new()
            .route(
                "/worker/probe",
                get(move |headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != format!("Bearer {token}") {
                        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "unauthorized" })))
                            .into_response();
                    }
                    Json(WorkerProbeResponse {
                        ok: true,
                        node_id: "wkr_root_01".into(),
                        worker_version: "0.1.0".into(),
                        protocol_version: 1,
                        hostname: "mini-root".into(),
                        os: "macos".into(),
                        arch: "aarch64".into(),
                        target: None,
                        build_id: None,
                        commit: None,
                        can_self_update: Some(false),
                        can_git_update: Some(false),
                        capabilities: WorkerCapabilities {
                            agents: vec![WorkerAgentCapability {
                                id: "claude".into(),
                                available: true,
                                version: Some("1.0.0".into()),
                                logged_in: true,
                                problem: None,
                            }],
                            max_concurrent_tasks: 4,
                            max_heavy_commands: 2,
                            ..Default::default()
                        },
                        telemetry: WorkerTelemetry::default(),
                        synced_config_hash: None,
                        synced_config_at: None,
                    })
                    .into_response()
                }),
            )
            .route(
                "/worker/projects-root",
                put(move |Json(req): Json<WorkerSetProjectsRootReq>| {
                    let received = received_root_clone.clone();
                    async move {
                        *received.lock().unwrap() = Some(req.projects_root);
                        Json(json!({ "ok": true }))
                    }
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, mock_app).await;
        });
        let worker_url = format!("http://{addr}");

        let output = state.worker_pair_cards.open_tool(
            &state,
            &AuthContext::UiClient,
            &json!({
                "name": "Root Mini",
                "worker_url": worker_url,
                "pairing_token": token,
                "auto_sync_configs": false,
                "projects_root": "~/work"
            }),
        );
        let card_id = match output {
            ToolOutput::Json(val) => val["card_id"].as_str().unwrap().to_string(),
            ToolOutput::Error(err) => panic!("unexpected tool error: {err}"),
        };
        let cards = state.worker_pair_cards.list(&state);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].projects_root.as_deref(), Some("~/work"));

        let paired = state
            .worker_pair_cards
            .pair_card(
                &state,
                &card_id,
                WorkerPairSubmitReq {
                    name: "Root Mini".into(),
                    worker_url: worker_url.clone(),
                    pairing_token: None,
                    auto_sync_configs: false,
                    projects_root: Some("~/src".into()),
                },
            )
            .await
            .unwrap();
        assert_eq!(paired.projects_root.as_deref(), Some("~/src"));
        assert_eq!(received_root.lock().unwrap().as_deref(), Some("~/src"));

        let nodes = state.db.list_worker_nodes().unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].capabilities.projects_root.as_deref(), Some("~/src"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
