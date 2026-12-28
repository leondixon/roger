use crate::app::{AppState, AuthContext};
use crate::coordination::orchestrator::runner::send_or_queue_task_message;
use crate::coordination::orchestrator::store;
use crate::coordination::orchestrator::terminal_link::{
    RemoteTerminalOpenParams, RemoteTerminalRelay,
};
use crate::coordination::orchestrator::turbo;
use crate::coordination::orchestrator::types::{compact_single_line, AutonomyMode, OrchEvent};
use crate::events::ServerEvent;
use crate::mcp::secrets::write_private;
use crate::mcp::server::protocol::{arg_required_str, arg_str, ToolOutput};
use crate::worker::protocol::{
    is_encrypted_or_local_worker_url, validate_runtime_env_name, WorkerCreateTerminalReq,
    WorkerCreateTerminalResp, WorkerNodeStatus, WorkerNodeView, WorkerSetRuntimeEnvReq,
};
use crate::workspace::terminal::CreateTerminalReq;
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
    CloseTerminalCardReq, CreateTerminalCardReq, HandOverTerminalEnvReq, RenameTerminalCardReq,
    StartTerminalCardReq, TerminalBufferResponse, TerminalCard, TerminalCardCloseOutcome,
    TerminalCardOrigin, TerminalCardStatus, TerminalCardUpdate, TerminalEndReason, TerminalTarget,
    MAX_TERMINALS_PER_MACHINE, MAX_TERMINAL_TITLE_CHARS, USER_TERMINAL_IDLE_SECS,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

const MAX_BODY: usize = 64 * 1024;
const CARDS_FILENAME: &str = "terminal_cards.json";
const LOCAL_IDLE_REAP_INTERVAL: Duration = Duration::from_secs(60);
const LOCAL_MACHINE_NAME: &str = "This Mac";
const UPDATE_WORKER_FOR_TERMINAL_ERR: &str = "Update this worker to open a terminal";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalCardError {
    NotFound(String),
    Invalid(String),
    Forbidden(String),
    Conflict(String),
    Failed(String),
}

impl TerminalCardError {
    pub fn message(&self) -> &str {
        match self {
            Self::NotFound(m)
            | Self::Invalid(m)
            | Self::Forbidden(m)
            | Self::Conflict(m)
            | Self::Failed(m) => m,
        }
    }

    fn gone() -> Self {
        Self::NotFound("That terminal card has already been closed.".into())
    }
}

impl IntoResponse for TerminalCardError {
    fn into_response(self) -> Response {
        let status = match self {
            TerminalCardError::NotFound(_) => StatusCode::NOT_FOUND,
            TerminalCardError::Invalid(_) => StatusCode::BAD_REQUEST,
            TerminalCardError::Forbidden(_) => StatusCode::FORBIDDEN,
            TerminalCardError::Conflict(_) => StatusCode::CONFLICT,
            TerminalCardError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        error_response(status, self.message())
    }
}

pub fn validate_command(raw: &str) -> Result<String, String> {
    for ch in raw.chars() {
        let cp = ch as u32;
        if ch == '\n' || ch == '\r' {
            return Err("Command must be a single line without line breaks.".to_string());
        }
        if cp < 0x20 || cp == 0x7f {
            return Err("Command cannot contain control characters.".to_string());
        }
        if is_bidi_control(ch) {
            return Err("Command cannot contain bidirectional override characters.".to_string());
        }
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Command cannot be empty.".to_string());
    }
    Ok(trimmed.to_string())
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
    )
}

fn normalize_optional_command(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.is_empty() || raw.chars().all(|c| c == ' ') {
        return Ok(None);
    }
    validate_command(&raw).map(Some)
}

pub fn validate_title(raw: &str) -> Result<String, String> {
    if raw
        .chars()
        .any(|ch| ch.is_control() || is_bidi_control(ch) || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(
            "Title must be a single line without control or bidirectional override characters."
                .to_string(),
        );
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Title cannot be empty.".to_string());
    }
    if trimmed.chars().count() > MAX_TERMINAL_TITLE_CHARS {
        return Err(format!(
            "Title can be at most {MAX_TERMINAL_TITLE_CHARS} characters."
        ));
    }
    Ok(trimmed.to_string())
}

fn is_running(state: &TerminalCardStatus) -> bool {
    matches!(
        state,
        TerminalCardStatus::Connecting
            | TerminalCardStatus::Live { .. }
            | TerminalCardStatus::Reconnecting { .. }
    )
}

fn ensure_machine_has_room(
    cards: &[TerminalCard],
    target: &TerminalTarget,
    machine_name: &str,
) -> Result<(), TerminalCardError> {
    let running = cards
        .iter()
        .filter(|c| c.target == *target && is_running(&c.state))
        .count();
    if running >= MAX_TERMINALS_PER_MACHINE {
        return Err(TerminalCardError::Conflict(format!(
            "{machine_name} has {running} terminals open. Close one."
        )));
    }
    Ok(())
}

fn next_shell_title(cards: &[TerminalCard], target: &TerminalTarget) -> String {
    let mut number = 1;
    loop {
        let title = format!("Shell {number}");
        if !cards
            .iter()
            .any(|c| c.target == *target && c.title.as_deref() == Some(title.as_str()))
        {
            return title;
        }
        number += 1;
    }
}

pub struct NewTerminalCard {
    pub target: TerminalTarget,
    pub reason: String,
    pub command: Option<String>,
    pub source_task_id: Option<String>,
    pub source_title: Option<String>,
}

#[derive(Clone)]
pub struct TerminalCards {
    path: Arc<PathBuf>,
    cards: Arc<Mutex<Vec<TerminalCard>>>,
    relay: RemoteTerminalRelay,
    exit_watcher_started: Arc<AtomicBool>,
    http: reqwest::Client,
    sandbox_mode: bool,
}

impl TerminalCards {
    pub fn open(data_dir: &Path, sandbox_mode: bool) -> Self {
        let path = data_dir.join(CARDS_FILENAME);
        let mut cards = load_cards(&path);
        let now = Utc::now().to_rfc3339();
        let mut changed = false;
        for card in &mut cards {
            if !is_running(&card.state) {
                continue;
            }
            let worker_terminal_id = match card.target {
                TerminalTarget::Worker { .. } if !sandbox_mode => active_terminal_id(&card.state),
                _ => None,
            };
            card.state = match worker_terminal_id {
                Some(terminal_id) => TerminalCardStatus::Reconnecting {
                    terminal_id: terminal_id.to_string(),
                },
                None => TerminalCardStatus::Ended {
                    reason: TerminalEndReason::RogerRestarted,
                    exit_code: None,
                },
            };
            card.updated_at = now.clone();
            changed = true;
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let mgr = Self {
            path: Arc::new(path),
            cards: Arc::new(Mutex::new(cards)),
            relay: RemoteTerminalRelay::new(),
            exit_watcher_started: Arc::new(AtomicBool::new(false)),
            http,
            sandbox_mode,
        };
        if changed {
            let snapshot = mgr.lock().clone();
            let _ = mgr.persist(&snapshot);
        }
        mgr
    }

    fn lock(&self) -> MutexGuard<'_, Vec<TerminalCard>> {
        self.cards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn persist(&self, cards: &[TerminalCard]) -> Result<(), TerminalCardError> {
        let bytes = serde_json::to_vec_pretty(cards)
            .map_err(|e| TerminalCardError::Failed(format!("Serialize terminal cards: {e}")))?;
        write_private(&self.path, &bytes).map_err(|e| {
            TerminalCardError::Failed(format!("Roger couldn't save the terminal card: {e}"))
        })
    }

    fn publish(state: &AppState, card_id: &str, card: Option<TerminalCard>) {
        state.orchestrator.publish_event(
            state,
            OrchEvent::TerminalCardUpdated {
                update: TerminalCardUpdate {
                    card_id: card_id.to_string(),
                    card: card.map(Box::new),
                },
            },
        );
    }

    fn ensure_sandbox_allowed(&self) -> Result<(), TerminalCardError> {
        if self.sandbox_mode {
            return Err(TerminalCardError::Forbidden(
                "Interactive terminals are unavailable in sandbox mode.".into(),
            ));
        }
        Ok(())
    }

    fn ensure_local_exit_watcher(&self, state: &AppState) {
        if self
            .exit_watcher_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let st = state.clone();
        let mut rx = state.events.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ServerEvent::TerminalExit { id, exit_code }) => {
                        st.terminal_cards.on_local_exit(&st, &id, exit_code);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let st = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(LOCAL_IDLE_REAP_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                st.terminal_cards
                    .reap_idle_local(&st, Duration::from_secs(USER_TERMINAL_IDLE_SECS))
                    .await;
            }
        });
    }

    async fn reap_idle_local(&self, state: &AppState, idle_timeout: Duration) {
        let candidates: Vec<(String, String)> = self
            .lock()
            .iter()
            .filter(|c| c.origin == TerminalCardOrigin::User && c.target == TerminalTarget::Local)
            .filter_map(|c| Some((c.id.clone(), active_terminal_id(&c.state)?.to_string())))
            .collect();
        for (card_id, terminal_id) in candidates {
            let idle_for = state.terminals.idle_for(&terminal_id).await;
            if idle_for.is_none_or(|idle| idle < idle_timeout) {
                continue;
            }
            self.on_session_ended(state, &card_id, &terminal_id, TerminalEndReason::Idle, None);
            let _ = state.terminals.delete_session(&terminal_id).await;
        }
    }

    pub fn reattach_on_startup(&self, state: &AppState) {
        let pending: Vec<(String, String, String)> = self
            .lock()
            .iter()
            .filter_map(|c| match (&c.target, &c.state) {
                (
                    TerminalTarget::Worker { node_id },
                    TerminalCardStatus::Reconnecting { terminal_id },
                ) => Some((c.id.clone(), node_id.clone(), terminal_id.clone())),
                _ => None,
            })
            .collect();
        for (card_id, node_id, terminal_id) in pending {
            let reattached = state
                .workers
                .lookup_worker_for_terminal(state, &node_id)
                .and_then(|(worker_url, worker_token, _)| {
                    if !is_encrypted_or_local_worker_url(&worker_url) {
                        return Err("Unencrypted non-Tailscale worker URL".to_string());
                    }
                    self.relay.reattach_link(
                        state.clone(),
                        RemoteTerminalOpenParams {
                            card_id: card_id.clone(),
                            terminal_id: terminal_id.clone(),
                            worker_url,
                            worker_token,
                        },
                    )
                });
            if let Err(err) = reattached {
                eprintln!("[terminal-card] could not reattach {card_id}: {err}");
                self.on_session_ended(
                    state,
                    &card_id,
                    &terminal_id,
                    TerminalEndReason::LinkLost,
                    None,
                );
            }
        }
    }

    pub fn list(&self) -> Vec<TerminalCard> {
        self.lock().clone()
    }

    pub fn has_remote_terminal(&self, id: &str) -> bool {
        self.relay.has_terminal(id)
    }

    pub fn get_remote_buffer(&self, id: &str) -> Option<TerminalBufferResponse> {
        self.relay.get_buffer(id)
    }

    pub fn write_remote_input(&self, id: &str, data: &[u8]) -> Result<(), String> {
        self.relay.write_input(id, data)
    }

    pub fn resize_remote(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.relay.resize(id, cols, rows)
    }

    pub async fn delete_remote_terminal(&self, id: &str) -> bool {
        self.relay.close_and_delete(id, &self.http).await
    }

    pub(crate) fn on_remote_live(&self, state: &AppState, card_id: &str, terminal_id: &str) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards.iter_mut().find(|c| c.id == card_id) else {
                return;
            };
            let matches_tid = match &card.state {
                TerminalCardStatus::Connecting => true,
                TerminalCardStatus::Live { terminal_id: cur }
                | TerminalCardStatus::Reconnecting { terminal_id: cur } => cur == terminal_id,
                _ => false,
            };
            if !matches_tid {
                return;
            }
            card.state = TerminalCardStatus::Live {
                terminal_id: terminal_id.to_string(),
            };
            card.error = None;
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some(snapshot)
        };
        if let Some(card) = updated {
            Self::publish(state, card_id, Some(card));
        }
    }

    pub(crate) fn on_remote_reconnecting(
        &self,
        state: &AppState,
        card_id: &str,
        terminal_id: &str,
    ) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards.iter_mut().find(|c| c.id == card_id) else {
                return;
            };
            let matches_tid = matches!(
                &card.state,
                TerminalCardStatus::Live { terminal_id: cur }
                    | TerminalCardStatus::Reconnecting { terminal_id: cur }
                    if cur == terminal_id
            );
            if !matches_tid {
                return;
            }
            card.state = TerminalCardStatus::Reconnecting {
                terminal_id: terminal_id.to_string(),
            };
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some(snapshot)
        };
        if let Some(card) = updated {
            Self::publish(state, card_id, Some(card));
        }
    }

    pub(crate) fn on_session_ended(
        &self,
        state: &AppState,
        card_id: &str,
        terminal_id: &str,
        reason: TerminalEndReason,
        exit_code: Option<i32>,
    ) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards.iter_mut().find(|c| c.id == card_id) else {
                return;
            };
            let matches_tid = matches!(
                &card.state,
                TerminalCardStatus::Live { terminal_id: cur }
                    | TerminalCardStatus::Reconnecting { terminal_id: cur }
                    if cur == terminal_id
            );
            if !matches_tid {
                return;
            }
            card.state = TerminalCardStatus::Ended { reason, exit_code };
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some(snapshot)
        };
        if let Some(card) = updated {
            Self::publish(state, card_id, Some(card));
        }
    }

    fn on_local_exit(&self, state: &AppState, terminal_id: &str, exit_code: Option<i32>) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards.iter_mut().find(|c| {
                c.target == TerminalTarget::Local
                    && matches!(
                        &c.state,
                        TerminalCardStatus::Live { terminal_id: cur }
                            | TerminalCardStatus::Reconnecting { terminal_id: cur }
                            if cur == terminal_id
                    )
            }) else {
                return;
            };
            card.state = TerminalCardStatus::Ended {
                reason: TerminalEndReason::Exited,
                exit_code,
            };
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some(snapshot)
        };
        if let Some(card) = updated {
            let card_id = card.id.clone();
            Self::publish(state, &card_id, Some(card));
        }
    }

    fn validate_worker_target(
        &self,
        state: &AppState,
        node_id: &str,
    ) -> Result<(String, String, WorkerNodeView), TerminalCardError> {
        let (url, token, view) = state
            .workers
            .lookup_worker_for_terminal(state, node_id)
            .map_err(TerminalCardError::Invalid)?;
        if !is_encrypted_or_local_worker_url(&url) {
            return Err(TerminalCardError::Forbidden(
                "Refusing to open a terminal over an unencrypted non-Tailscale worker URL.".into(),
            ));
        }
        if !view.enabled || view.status == WorkerNodeStatus::Offline {
            return Err(TerminalCardError::Conflict(format!(
                "Worker '{}' is offline or disabled.",
                view.name
            )));
        }
        if !view.capabilities.supports_terminal {
            return Err(TerminalCardError::Invalid(
                UPDATE_WORKER_FOR_TERMINAL_ERR.to_string(),
            ));
        }
        Ok((url, token, view))
    }

    pub fn create_card_ready(
        &self,
        state: &AppState,
        new: NewTerminalCard,
    ) -> Result<TerminalCard, TerminalCardError> {
        self.insert_card(state, new, TerminalCardOrigin::Agent, false)
    }

    fn insert_card(
        &self,
        state: &AppState,
        new: NewTerminalCard,
        origin: TerminalCardOrigin,
        starts_now: bool,
    ) -> Result<TerminalCard, TerminalCardError> {
        self.ensure_sandbox_allowed()?;
        let clean_cmd =
            normalize_optional_command(new.command).map_err(TerminalCardError::Invalid)?;
        let (target, machine_name, account) = match new.target {
            TerminalTarget::Local => (
                TerminalTarget::Local,
                local_machine_name(),
                local_account_name(),
            ),
            TerminalTarget::Worker { node_id } => {
                let (_, _, view) = self.validate_worker_target(state, &node_id)?;
                (
                    TerminalTarget::Worker { node_id: view.id },
                    view.name,
                    None,
                )
            }
            TerminalTarget::Unknown => {
                return Err(TerminalCardError::Invalid(
                    "Unknown terminal target.".into(),
                ));
            }
        };

        let now = Utc::now().to_rfc3339();
        let card = {
            let mut cards = self.lock();
            if starts_now {
                ensure_machine_has_room(&cards, &target, &machine_name)?;
            }
            let title = (origin == TerminalCardOrigin::User)
                .then(|| next_shell_title(&cards, &target));
            let card = TerminalCard {
                id: format!("tcard-{}", Uuid::new_v4()),
                target,
                machine_name,
                account,
                reason: compact_single_line(&new.reason, 240),
                command: clean_cmd,
                source_task_id: new.source_task_id,
                source_title: new.source_title,
                state: TerminalCardStatus::Ready,
                error: None,
                handed_over_keys: Vec::new(),
                created_at: now.clone(),
                updated_at: now,
                title,
                origin,
            };
            cards.push(card.clone());
            self.persist(&cards)?;
            card
        };
        Self::publish(state, &card.id, Some(card.clone()));
        Ok(card)
    }

    pub async fn create_card_from_ui(
        &self,
        state: &AppState,
        req: CreateTerminalCardReq,
    ) -> Result<TerminalCard, TerminalCardError> {
        let reason = req
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Interactive terminal")
            .to_string();
        let card = self.insert_card(
            state,
            NewTerminalCard {
                target: req.target,
                reason,
                command: req.command,
                source_task_id: None,
                source_title: None,
            },
            TerminalCardOrigin::User,
            req.start_immediately,
        )?;
        if req.start_immediately {
            self.start_card(
                state,
                &card.id,
                StartTerminalCardReq {
                    cols: req.cols,
                    rows: req.rows,
                },
            )
            .await
        } else {
            Ok(card)
        }
    }

    pub fn rename_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: RenameTerminalCardReq,
    ) -> Result<TerminalCard, TerminalCardError> {
        let title = validate_title(&req.title).map_err(TerminalCardError::Invalid)?;
        let out = {
            let mut cards = self.lock();
            let card = cards
                .iter_mut()
                .find(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;
            card.title = Some(title);
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            self.persist(&cards)?;
            snapshot
        };
        Self::publish(state, card_id, Some(out.clone()));
        Ok(out)
    }

    pub async fn start_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: StartTerminalCardReq,
    ) -> Result<TerminalCard, TerminalCardError> {
        self.ensure_sandbox_allowed()?;

        let (target, command, source_task_id, origin) = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;

            match cards[idx].state {
                TerminalCardStatus::Ready | TerminalCardStatus::Ended { .. } => {}
                TerminalCardStatus::Connecting
                | TerminalCardStatus::Live { .. }
                | TerminalCardStatus::Reconnecting { .. } => {
                    return Err(TerminalCardError::Conflict(
                        "This terminal is already running.".into(),
                    ));
                }
                TerminalCardStatus::Unknown => {
                    return Err(TerminalCardError::Invalid(
                        "Terminal card is in an unknown state.".into(),
                    ));
                }
            }

            ensure_machine_has_room(&cards, &cards[idx].target, &cards[idx].machine_name)?;

            cards[idx].state = TerminalCardStatus::Connecting;
            cards[idx].error = None;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            let snapshot = cards[idx].clone();
            Self::publish(state, card_id, Some(snapshot.clone()));
            (
                snapshot.target,
                snapshot.command,
                snapshot.source_task_id,
                snapshot.origin,
            )
        };

        let cols = req.cols.unwrap_or(80).clamp(10, 500);
        let rows = req.rows.unwrap_or(24).clamp(2, 200);

        match target {
            TerminalTarget::Local => {
                self.ensure_local_exit_watcher(state);
                let home = dirs::home_dir().map(|p| p.to_string_lossy().to_string());
                match state
                    .terminals
                    .create_session(CreateTerminalReq {
                        chat_id: source_task_id,
                        cwd: home,
                        initial_command: command,
                        cols: Some(cols),
                        rows: Some(rows),
                    })
                    .await
                {
                    Ok(info) => {
                        let account = local_account_name();
                        self.mark_live(state, card_id, &TerminalTarget::Local, info.id, account)
                            .await
                    }
                    Err(err) => {
                        self.mark_failed(state, card_id, &err);
                        Err(TerminalCardError::Failed(err))
                    }
                }
            }
            TerminalTarget::Worker { node_id } => {
                let (worker_url, worker_token, _) = match self.validate_worker_target(state, &node_id)
                {
                    Ok(v) => v,
                    Err(err) => {
                        self.mark_failed(state, card_id, err.message());
                        return Err(err);
                    }
                };
                let terminal_id = format!("term-{}", Uuid::new_v4());
                let create_url = format!("{}/worker/terminals", worker_url.trim_end_matches('/'));
                let payload = WorkerCreateTerminalReq {
                    id: terminal_id.clone(),
                    command,
                    cols,
                    rows,
                    idle_timeout_secs: (origin == TerminalCardOrigin::User)
                        .then_some(USER_TERMINAL_IDLE_SECS),
                };
                let resp = match self
                    .http
                    .post(&create_url)
                    .header("Authorization", format!("Bearer {worker_token}"))
                    .json(&payload)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(err) => {
                        let msg = format!("Failed to reach worker terminal endpoint: {err}");
                        self.mark_failed(state, card_id, &msg);
                        return Err(TerminalCardError::Failed(msg));
                    }
                };
                if !resp.status().is_success() {
                    let status = resp.status();
                    let body_text = resp.text().await.unwrap_or_default();
                    let msg = serde_json::from_str::<Value>(&body_text)
                        .ok()
                        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_else(|| format!("Worker returned HTTP {status}"));
                    self.mark_failed(state, card_id, &msg);
                    return Err(TerminalCardError::Failed(msg));
                }
                let created: WorkerCreateTerminalResp = match resp.json().await {
                    Ok(c) => c,
                    Err(err) => {
                        let msg = format!("Invalid worker terminal response: {err}");
                        self.mark_failed(state, card_id, &msg);
                        return Err(TerminalCardError::Failed(msg));
                    }
                };

                let open_res = self
                    .relay
                    .open_link(
                        state.clone(),
                        RemoteTerminalOpenParams {
                            card_id: card_id.to_string(),
                            terminal_id: created.id.clone(),
                            worker_url: worker_url.clone(),
                            worker_token: worker_token.clone(),
                        },
                    )
                    .await;
                if let Err(err) = open_res {
                    let delete_url = format!(
                        "{}/worker/terminals/{}",
                        worker_url.trim_end_matches('/'),
                        created.id
                    );
                    let _ = self
                        .http
                        .delete(&delete_url)
                        .header("Authorization", format!("Bearer {worker_token}"))
                        .timeout(Duration::from_secs(5))
                        .send()
                        .await;
                    self.mark_failed(state, card_id, &err);
                    return Err(TerminalCardError::Failed(err));
                }

                let account = (!created.account.trim().is_empty()).then_some(created.account);
                let target = TerminalTarget::Worker { node_id };
                self.mark_live(state, card_id, &target, created.id, account)
                    .await
            }
            TerminalTarget::Unknown => {
                let msg = "Unknown terminal target.".to_string();
                self.mark_failed(state, card_id, &msg);
                Err(TerminalCardError::Invalid(msg))
            }
        }
    }

    async fn mark_live(
        &self,
        state: &AppState,
        card_id: &str,
        target: &TerminalTarget,
        terminal_id: String,
        account: Option<String>,
    ) -> Result<TerminalCard, TerminalCardError> {
        let rejected = {
            let mut cards = self.lock();
            match cards.iter().position(|c| c.id == card_id) {
                None => Err(TerminalCardError::gone()),
                Some(idx) => {
                    let connecting = cards[idx].state == TerminalCardStatus::Connecting;
                    if connecting || active_terminal_id(&cards[idx].state) == Some(&terminal_id) {
                        if account.is_some() {
                            cards[idx].account = account;
                        }
                        if connecting {
                            cards[idx].state = TerminalCardStatus::Live { terminal_id };
                        }
                        cards[idx].error = None;
                        cards[idx].updated_at = Utc::now().to_rfc3339();
                        self.persist(&cards)?;
                        let out = cards[idx].clone();
                        Self::publish(state, card_id, Some(out.clone()));
                        return Ok(out);
                    }
                    Ok(cards[idx].clone())
                }
            }
        };
        self.stop_session(state, target, &terminal_id).await;
        rejected
    }

    fn mark_failed(&self, state: &AppState, card_id: &str, error: &str) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards
                .iter_mut()
                .find(|c| c.id == card_id && c.state == TerminalCardStatus::Connecting)
            else {
                return;
            };
            card.state = TerminalCardStatus::Ended {
                reason: TerminalEndReason::Failed,
                exit_code: None,
            };
            card.error = Some(error.to_string());
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some(snapshot)
        };
        if let Some(card) = updated {
            Self::publish(state, card_id, Some(card));
        }
    }

    pub async fn end_card(
        &self,
        state: &AppState,
        card_id: &str,
    ) -> Result<TerminalCard, TerminalCardError> {
        let active_session = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;
            let tid = active_terminal_id(&cards[idx].state).map(str::to_string);
            let target = cards[idx].target.clone();
            cards[idx].state = TerminalCardStatus::Ended {
                reason: TerminalEndReason::EndedByUser,
                exit_code: None,
            };
            cards[idx].error = None;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            let snapshot = cards[idx].clone();
            Self::publish(state, card_id, Some(snapshot.clone()));
            (target, tid, snapshot)
        };

        let (target, tid, snapshot) = active_session;
        if let Some(terminal_id) = tid {
            self.stop_session(state, &target, &terminal_id).await;
        }
        Ok(snapshot)
    }

    pub async fn close_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: CloseTerminalCardReq,
    ) -> Result<(), TerminalCardError> {
        let removed = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;
            let card = cards.remove(idx);
            self.persist(&cards)?;
            card
        };

        if let Some(terminal_id) = active_terminal_id(&removed.state) {
            self.stop_session(state, &removed.target, terminal_id).await;
        }

        Self::publish(state, card_id, None);

        if let Some(task_id) = removed.source_task_id {
            let note = format_close_notification(
                req.outcome,
                &removed.machine_name,
                &removed.handed_over_keys,
            );
            let _ = send_or_queue_task_message(state.clone(), task_id, note, Vec::new()).await;
        }

        Ok(())
    }

    pub async fn handover_env(
        &self,
        state: &AppState,
        card_id: &str,
        req: HandOverTerminalEnvReq,
    ) -> Result<TerminalCard, TerminalCardError> {
        self.ensure_sandbox_allowed()?;
        let valid_name =
            validate_runtime_env_name(&req.name).map_err(TerminalCardError::Invalid)?;
        if req.value.is_empty() {
            return Err(TerminalCardError::Invalid(
                "Environment variable value cannot be empty.".into(),
            ));
        }

        let (target, source_task_id) = {
            let cards = self.lock();
            let card = cards
                .iter()
                .find(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;
            (card.target.clone(), card.source_task_id.clone())
        };

        match target {
            TerminalTarget::Local => {
                state.acp_manager.set_runtime_env(&valid_name, &req.value);
                if let Some(ref task_id) = source_task_id {
                    state.acp_manager.detach_idle_chat(task_id).await;
                }
            }
            TerminalTarget::Worker { node_id } => {
                let (worker_url, worker_token, _) = self.validate_worker_target(state, &node_id)?;
                let env_url = format!("{}/worker/env", worker_url.trim_end_matches('/'));
                let resp = self
                    .http
                    .post(&env_url)
                    .header("Authorization", format!("Bearer {worker_token}"))
                    .json(&WorkerSetRuntimeEnvReq {
                        name: valid_name.clone(),
                        value: req.value,
                    })
                    .send()
                    .await
                    .map_err(|err| {
                        TerminalCardError::Failed(format!(
                            "Failed to send environment variable to worker: {err}"
                        ))
                    })?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let body_text = resp.text().await.unwrap_or_default();
                    let msg = serde_json::from_str::<Value>(&body_text)
                        .ok()
                        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_else(|| format!("Worker returned HTTP {status}"));
                    return Err(TerminalCardError::Failed(msg));
                }
            }
            TerminalTarget::Unknown => {
                return Err(TerminalCardError::Invalid(
                    "Unknown terminal target.".into(),
                ));
            }
        }

        let out = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;
            if !cards[idx].handed_over_keys.iter().any(|k| k == &valid_name) {
                cards[idx].handed_over_keys.push(valid_name);
            }
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            cards[idx].clone()
        };
        Self::publish(state, card_id, Some(out.clone()));
        Ok(out)
    }

    async fn stop_session(&self, state: &AppState, target: &TerminalTarget, terminal_id: &str) {
        match target {
            TerminalTarget::Local => {
                let _ = state.terminals.delete_session(terminal_id).await;
            }
            TerminalTarget::Worker { .. } => {
                let _ = self.relay.close_and_delete(terminal_id, &self.http).await;
            }
            TerminalTarget::Unknown => {}
        }
    }

    pub fn open_tool(&self, state: &AppState, auth: &AuthContext, args: &Value) -> ToolOutput {
        match self.open_from_tool(state, auth, args) {
            Ok(val) => ToolOutput::ok_json(&val),
            Err(err) => ToolOutput::err(err),
        }
    }

    fn open_from_tool(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> Result<Value, String> {
        self.ensure_sandbox_allowed()
            .map_err(|e| e.message().to_string())?;

        let reason = arg_required_str(args, &["reason"])?;
        let command = arg_str(args, "command");
        let machine = arg_str(args, "machine");

        let (source_task_id, source_title, caller_node_id) = match auth {
            AuthContext::AgentSession(info) if info.chat_id.starts_with("otask_") => {
                let task = store::get_task(&state.db, &info.chat_id)
                    .ok()
                    .flatten();
                if let Some(ref task) = task {
                    if task.autonomy_mode == AutonomyMode::Turbo
                        || turbo::is_unattended(&state.db, task)
                    {
                        return Err(
                            "Turbo threads run unattended and cannot request interactive terminals."
                                .to_string(),
                        );
                    }
                }
                let title = task
                    .as_ref()
                    .map(|t| t.title.clone())
                    .filter(|t| !t.trim().is_empty());
                let node_id = task
                    .as_ref()
                    .and_then(|t| t.node_id.clone())
                    .filter(|n| !n.trim().is_empty() && !n.eq_ignore_ascii_case("local"));
                (Some(info.chat_id.clone()), title, node_id)
            }
            _ => (None, None, None),
        };

        let target = match machine
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            None => match caller_node_id {
                Some(node_id) => TerminalTarget::Worker { node_id },
                None => TerminalTarget::Local,
            },
            Some(m) if m.eq_ignore_ascii_case("local") => TerminalTarget::Local,
            Some(m) => {
                let (_, _, view) = state.workers.lookup_worker_for_terminal(state, m)?;
                TerminalTarget::Worker { node_id: view.id }
            }
        };

        let card = self
            .create_card_ready(
                state,
                NewTerminalCard {
                    target,
                    reason,
                    command,
                    source_task_id,
                    source_title,
                },
            )
            .map_err(|e| e.message().to_string())?;

        Ok(json!({
            "opened": true,
            "card_id": card.id,
            "status": "Waiting for the user",
        }))
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/terminal-cards", get(list_cards).post(create_card))
        .route("/api/terminal-cards/{id}/start", post(start_card))
        .route("/api/terminal-cards/{id}/end", post(end_card))
        .route("/api/terminal-cards/{id}/close", post(close_card))
        .route("/api/terminal-cards/{id}/rename", post(rename_card))
        .route(
            "/api/terminal-cards/{id}/handover-env",
            post(handover_env_card),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

pub(crate) struct UiOnly;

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

fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, TerminalCardError> {
    serde_json::from_slice(body)
        .map_err(|_| TerminalCardError::Invalid("Roger couldn't read that request.".into()))
}

fn respond<T: serde::Serialize>(result: Result<T, TerminalCardError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn list_cards(_: UiOnly, State(state): State<AppState>) -> Response {
    Json(state.terminal_cards.list()).into_response()
}

async fn create_card(_: UiOnly, State(state): State<AppState>, body: Bytes) -> Response {
    respond(
        async {
            let req: CreateTerminalCardReq = parse_body(&body)?;
            state.terminal_cards.create_card_from_ui(&state, req).await
        }
        .await,
    )
}

async fn start_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: StartTerminalCardReq = if body.is_empty() {
                StartTerminalCardReq::default()
            } else {
                parse_body(&body)?
            };
            state.terminal_cards.start_card(&state, &id, req).await
        }
        .await,
    )
}

async fn end_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    respond(state.terminal_cards.end_card(&state, &id).await)
}

async fn close_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: CloseTerminalCardReq = parse_body(&body)?;
            state
                .terminal_cards
                .close_card(&state, &id, req)
                .await
                .map(|()| json!({ "closed": true }))
        }
        .await,
    )
}

async fn rename_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        parse_body(&body)
            .and_then(|req| state.terminal_cards.rename_card(&state, &id, req)),
    )
}

async fn handover_env_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: HandOverTerminalEnvReq = parse_body(&body)?;
            state.terminal_cards.handover_env(&state, &id, req).await
        }
        .await,
    )
}

fn active_terminal_id(state: &TerminalCardStatus) -> Option<&str> {
    match state {
        TerminalCardStatus::Live { terminal_id }
        | TerminalCardStatus::Reconnecting { terminal_id } => Some(terminal_id.as_str()),
        _ => None,
    }
}

fn format_close_notification(
    outcome: TerminalCardCloseOutcome,
    machine_name: &str,
    handed_over_keys: &[String],
) -> String {
    match outcome {
        TerminalCardCloseOutcome::Done => {
            if handed_over_keys.is_empty() {
                format!("The user finished in the terminal on {machine_name}.")
            } else {
                format!(
                    "The user finished in the terminal on {machine_name}. Shared keys: {}.",
                    handed_over_keys.join(", ")
                )
            }
        }
        TerminalCardCloseOutcome::Dismissed => {
            format!("The user dismissed the terminal on {machine_name}.")
        }
    }
}

fn local_machine_name() -> String {
    LOCAL_MACHINE_NAME.to_string()
}

fn local_account_name() -> Option<String> {
    std::env::var("USER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn load_cards(path: &Path) -> Vec<TerminalCard> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("[terminal-card] ignoring unreadable {}: {e}", path.display());
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::store::CreateOrchTaskParams;
    use crate::db::Database;
    use crate::runtime::acp_manager::SessionTokenInfo;
    use crate::runtime::agent_registry::AgentRegistry;
    use crate::worker::protocol::{WorkerCapabilities, WorkerNodeRecord};
    use crate::worker::server::{build_worker_router, WorkerServerConfig, WorkerServerState};
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::net::IpAddr;
    use tokio::net::TcpListener;
    use tokio::sync::watch;

    const WORKER_TOKEN: &str = "rgw_e2e_terminal_token";
    const NODE_ID: &str = "wkr_e2e_term";

    struct Fixture {
        base: String,
        client: reqwest::Client,
        state: AppState,
        tmp: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    async fn setup_fixture() -> Fixture {
        let tmp = std::env::temp_dir().join(format!("roger-term-card-{}", Uuid::new_v4()));
        let data = tmp.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let state = open_hub_state(&data);
        let base = serve_hub(&state).await;
        Fixture {
            base,
            client: reqwest::Client::new(),
            state,
            tmp,
        }
    }

    fn open_hub_state(data: &Path) -> AppState {
        let db = Database::open(data).unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        AppState::new_with_data_dir(db, agents, data.to_path_buf(), 0)
    }

    async fn serve_hub(state: &AppState) -> String {
        let app = crate::server::build_app(state.clone(), Arc::new(String::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    struct TestWorker {
        state: WorkerServerState,
        handle: tokio::task::JoinHandle<()>,
        hold_creates: watch::Sender<bool>,
    }

    impl Drop for TestWorker {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn spawn_test_worker(fx: &Fixture) -> TestWorker {
        let worker_dir = fx.tmp.join("worker_data");
        std::fs::create_dir_all(&worker_dir).unwrap();
        let cfg = WorkerServerConfig {
            node_id: NODE_ID.to_string(),
            worker_name: "Omarchy Test".to_string(),
            bind_ip: IpAddr::from([127, 0, 0, 1]),
            port: 0,
            data_dir: worker_dir,
            token: WORKER_TOKEN.to_string(),
            max_concurrent_tasks: 2,
            max_heavy_commands: 2,
            register_mock_agent: false,
            update_target: None,
            source_dir: None,
            allow_terminals: true,
            config_path: None,
            projects_root: None,
        };
        let (state, proxy_handle) = WorkerServerState::new(cfg).await.unwrap();
        let (hold_creates, held) = watch::channel(false);
        let app = build_worker_router(state.clone()).layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let mut held = held.clone();
                async move {
                    if req.uri().path() == "/worker/terminals" {
                        let _ = held.wait_for(|held| !*held).await;
                    }
                    next.run(req).await
                }
            },
        ));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
            proxy_handle.abort();
        });

        let now = Utc::now().to_rfc3339();
        let secret_key = format!("worker/{NODE_ID}/token");
        fx.state
            .db
            .insert_worker_node(&WorkerNodeRecord {
                id: NODE_ID.to_string(),
                name: "Omarchy Test".into(),
                tailscale_url: format!("http://{addr}"),
                token_secret_key: secret_key.clone(),
                enabled: true,
                auto_sync_configs: false,
                routing_priority: 0,
                max_slots_override: None,
                status: WorkerNodeStatus::Online,
                capabilities: WorkerCapabilities {
                    supports_terminal: true,
                    ..Default::default()
                },
                telemetry: Default::default(),
                synced_config_hash: None,
                synced_config_at: None,
                last_seen_at: Some(now.clone()),
                last_error: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .unwrap();
        fx.state
            .mcp
            .secrets()
            .set(&secret_key, WORKER_TOKEN)
            .unwrap();
        TestWorker {
            state,
            handle,
            hold_creates,
        }
    }

    fn worker_target() -> TerminalTarget {
        TerminalTarget::Worker {
            node_id: NODE_ID.to_string(),
        }
    }

    fn new_card(target: TerminalTarget) -> NewTerminalCard {
        NewTerminalCard {
            target,
            reason: "Sign in".into(),
            command: None,
            source_task_id: None,
            source_title: None,
        }
    }

    fn ui_request(target: TerminalTarget, start_immediately: bool) -> CreateTerminalCardReq {
        CreateTerminalCardReq {
            target,
            reason: None,
            command: None,
            start_immediately,
            cols: None,
            rows: None,
        }
    }

    async fn create_from_ui(fx: &Fixture, target: TerminalTarget, start: bool) -> TerminalCard {
        fx.client
            .post(format!("{}/api/terminal-cards", fx.base))
            .json(&ui_request(target, start))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    fn live_terminal_id(card: &TerminalCard) -> String {
        match &card.state {
            TerminalCardStatus::Live { terminal_id } => terminal_id.clone(),
            other => panic!("expected Live state, got {other:?}"),
        }
    }

    fn card_state(state: &AppState, card_id: &str) -> TerminalCardStatus {
        state
            .terminal_cards
            .list()
            .into_iter()
            .find(|c| c.id == card_id)
            .expect("card exists")
            .state
    }

    async fn wait_for_state(
        state: &AppState,
        card_id: &str,
        wanted: impl Fn(&TerminalCardStatus) -> bool,
    ) {
        for _ in 0..200 {
            if wanted(&card_state(state, card_id)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("card stayed {:?}", card_state(state, card_id));
    }

    async fn send_input(client: &reqwest::Client, base: &str, terminal_id: &str, data: &str) {
        client
            .post(format!("{base}/api/terminals/{terminal_id}/input"))
            .json(&json!({ "data": data }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    async fn buffer_text(client: &reqwest::Client, base: &str, terminal_id: &str) -> String {
        let buf: TerminalBufferResponse = client
            .get(format!("{base}/api/terminals/{terminal_id}/buffer"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        String::from_utf8_lossy(&STANDARD.decode(&buf.data_b64).unwrap()).into_owned()
    }

    async fn wait_for_output(
        client: &reqwest::Client,
        base: &str,
        terminal_id: &str,
        marker: &str,
    ) -> String {
        for _ in 0..200 {
            let text = buffer_text(client, base, terminal_id).await;
            if text.contains(marker) {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never saw {marker} in terminal {terminal_id}");
    }

    #[test]
    fn validate_command_rejects_control_newlines_and_bidi() {
        assert_eq!(
            validate_command("gh auth login --web").unwrap(),
            "gh auth login --web"
        );
        assert!(validate_command("echo hi\nrm -rf /").is_err());
        assert!(validate_command("echo hi\rls").is_err());
        assert!(validate_command("echo\thi").is_err());
        assert!(validate_command("echo \x1b[31mred").is_err());
        assert!(validate_command("echo \x7f").is_err());
        assert!(validate_command("echo \u{202e}evil").is_err());
        assert!(validate_command("echo \u{2066}evil").is_err());
        assert!(validate_command("echo \u{200f}evil").is_err());
        assert!(validate_command("echo \u{061c}evil").is_err());
        assert!(validate_command("   ").is_err());
    }

    #[test]
    fn restart_recovery_transitions_active_states_to_roger_restarted() {
        let tmp = std::env::temp_dir().join(format!("roger-term-restart-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let now = Utc::now().to_rfc3339();
        let mk = |id: &str, state: TerminalCardStatus| TerminalCard {
            id: id.into(),
            target: TerminalTarget::Local,
            machine_name: "This Mac".into(),
            account: None,
            reason: "Auth".into(),
            command: None,
            source_task_id: None,
            source_title: None,
            state,
            error: None,
            handed_over_keys: Vec::new(),
            title: None,
            origin: Default::default(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let mk_worker = |id: &str, state: TerminalCardStatus| TerminalCard {
            target: worker_target(),
            ..mk(id, state)
        };
        let persisted = vec![
            mk("c-ready", TerminalCardStatus::Ready),
            mk("c-conn", TerminalCardStatus::Connecting),
            mk(
                "c-live",
                TerminalCardStatus::Live {
                    terminal_id: "t1".into(),
                },
            ),
            mk(
                "c-reconn",
                TerminalCardStatus::Reconnecting {
                    terminal_id: "t2".into(),
                },
            ),
            mk(
                "c-exited",
                TerminalCardStatus::Ended {
                    reason: TerminalEndReason::Exited,
                    exit_code: Some(0),
                },
            ),
            mk_worker("w-conn", TerminalCardStatus::Connecting),
            mk_worker(
                "w-live",
                TerminalCardStatus::Live {
                    terminal_id: "t3".into(),
                },
            ),
        ];
        std::fs::write(
            tmp.join(CARDS_FILENAME),
            serde_json::to_vec_pretty(&persisted).unwrap(),
        )
        .unwrap();

        let cards = TerminalCards::open(&tmp, false).list();
        assert_eq!(cards[0].state, TerminalCardStatus::Ready);
        assert_eq!(
            cards[1].state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::RogerRestarted,
                exit_code: None,
            }
        );
        assert_eq!(
            cards[2].state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::RogerRestarted,
                exit_code: None,
            }
        );
        assert_eq!(
            cards[3].state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::RogerRestarted,
                exit_code: None,
            }
        );
        assert_eq!(
            cards[4].state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::Exited,
                exit_code: Some(0),
            }
        );
        assert_eq!(
            cards[5].state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::RogerRestarted,
                exit_code: None,
            }
        );
        assert_eq!(
            cards[6].state,
            TerminalCardStatus::Reconnecting {
                terminal_id: "t3".into(),
            }
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ui_only_rejects_agent_session_on_terminal_card_and_terminal_routes() {
        let fx = setup_fixture().await;
        let tok = fx
            .state
            .session_tokens
            .mint("otask_agent", "claude", "/tmp")
            .token;

        let card = fx
            .state
            .terminal_cards
            .create_card_ready(&fx.state, new_card(TerminalTarget::Local))
            .unwrap();

        for (method, path) in [
            (reqwest::Method::GET, "/api/terminal-cards".to_string()),
            (reqwest::Method::POST, "/api/terminal-cards".to_string()),
            (
                reqwest::Method::POST,
                format!("/api/terminal-cards/{}/start", card.id),
            ),
            (
                reqwest::Method::POST,
                format!("/api/terminal-cards/{}/end", card.id),
            ),
            (
                reqwest::Method::POST,
                format!("/api/terminal-cards/{}/close", card.id),
            ),
            (
                reqwest::Method::POST,
                format!("/api/terminal-cards/{}/handover-env", card.id),
            ),
            (
                reqwest::Method::POST,
                format!("/api/terminal-cards/{}/rename", card.id),
            ),
            (reqwest::Method::GET, "/api/terminals".to_string()),
            (reqwest::Method::POST, "/api/terminals".to_string()),
        ] {
            let resp = fx
                .client
                .request(method, format!("{}{path}", fx.base))
                .header("Authorization", format!("Bearer {tok}"))
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "expected 403 on {path}");
        }
    }

    #[tokio::test]
    async fn terminal_open_refuses_turbo_threads() {
        let fx = setup_fixture().await;
        let task = store::create_task(
            &fx.state.db,
            CreateOrchTaskParams {
                title: "Turbo job".into(),
                goal: "Run unattended".into(),
                agent_id: "claude".into(),
                model: "sonnet".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &fx.state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                autonomy_mode: Some(AutonomyMode::Turbo),
                ..Default::default()
            },
        )
        .unwrap();

        let auth = AuthContext::AgentSession(SessionTokenInfo {
            token: "clks_turbo".into(),
            chat_id: task.id.clone(),
            provider_id: "claude".into(),
            workspace_dir: "/tmp".into(),
        });

        let out = fx.state.terminal_cards.open_tool(
            &fx.state,
            &auth,
            &json!({ "reason": "Sign in to gh" }),
        );
        match out {
            ToolOutput::Error(msg) => {
                assert!(msg.to_lowercase().contains("turbo"));
            }
            ToolOutput::Json(v) => panic!("expected turbo refusal, got {v}"),
        }
    }

    #[tokio::test]
    async fn handover_env_validates_name_and_records_keys_without_persisting_values() {
        let fx = setup_fixture().await;
        let card = fx
            .state
            .terminal_cards
            .create_card_ready(&fx.state, new_card(TerminalTarget::Local))
            .unwrap();

        let bad_names = ["", "lower_case", "ROGER_SECRET", "PATH", "LD_PRELOAD", "1ABC"];
        for bad in bad_names {
            let err = fx
                .state
                .terminal_cards
                .handover_env(
                    &fx.state,
                    &card.id,
                    HandOverTerminalEnvReq {
                        name: bad.into(),
                        value: "secret-val".into(),
                    },
                )
                .await
                .unwrap_err();
            assert!(matches!(err, TerminalCardError::Invalid(_)), "bad name {bad}");
        }

        let secret = "sk-super-secret-value-9999";
        let updated = fx
            .state
            .terminal_cards
            .handover_env(
                &fx.state,
                &card.id,
                HandOverTerminalEnvReq {
                    name: "MY_API_KEY".into(),
                    value: secret.into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.handed_over_keys, vec!["MY_API_KEY".to_string()]);

        let disk = std::fs::read_to_string(fx.state.data_dir.join(CARDS_FILENAME)).unwrap();
        assert!(!disk.contains(secret));
        assert!(disk.contains("MY_API_KEY"));
    }

    #[tokio::test]
    async fn remote_worker_terminal_card_e2e_stream_privacy_handover_and_wakeup() {
        let fx = setup_fixture().await;
        let worker = spawn_test_worker(&fx).await;
        let worker_state = worker.state.clone();

        let task = store::create_task(
            &fx.state.db,
            CreateOrchTaskParams {
                title: "Deploy auth".into(),
                goal: "Authenticate on Omarchy Test".into(),
                agent_id: "claude".into(),
                model: "sonnet".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let card = fx
            .state
            .terminal_cards
            .create_card_ready(
                &fx.state,
                NewTerminalCard {
                    source_task_id: Some(task.id.clone()),
                    source_title: Some(task.title.clone()),
                    ..new_card(worker_target())
                },
            )
            .unwrap();

        let started: TerminalCard = fx
            .client
            .post(format!("{}/api/terminal-cards/{}/start", fx.base, card.id))
            .json(&StartTerminalCardReq {
                cols: Some(80),
                rows: Some(24),
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let term_id = match started.state {
            TerminalCardStatus::Live { terminal_id } => terminal_id,
            other => panic!("expected Live state, got {other:?}"),
        };

        let secret_marker = "PRIVATE_PTY_MARKER_88421";
        let input_resp = fx
            .client
            .post(format!("{}/api/terminals/{term_id}/input", fx.base))
            .json(&json!({ "data": format!("echo {secret_marker}\n") }))
            .send()
            .await
            .unwrap();
        assert_eq!(input_resp.status(), StatusCode::OK);

        let mut saw_marker = false;
        for _ in 0..40 {
            let buf: TerminalBufferResponse = fx
                .client
                .get(format!("{}/api/terminals/{term_id}/buffer", fx.base))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let decoded = STANDARD.decode(&buf.data_b64).unwrap_or_default();
            if String::from_utf8_lossy(&decoded).contains(secret_marker) {
                saw_marker = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(saw_marker, "expected remote terminal buffer to echo marker");

        let bw_secret = "bw_session_secret_991122";
        let handed: TerminalCard = fx
            .client
            .post(format!(
                "{}/api/terminal-cards/{}/handover-env",
                fx.base, card.id
            ))
            .json(&HandOverTerminalEnvReq {
                name: "BW_SESSION".into(),
                value: bw_secret.into(),
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(handed.handed_over_keys, vec!["BW_SESSION".to_string()]);
        assert_eq!(
            worker_state
                .acp_manager
                .runtime_env_snapshot()
                .get("BW_SESSION")
                .map(String::as_str),
            Some(bw_secret)
        );

        let close_resp = fx
            .client
            .post(format!("{}/api/terminal-cards/{}/close", fx.base, card.id))
            .json(&CloseTerminalCardReq {
                outcome: TerminalCardCloseOutcome::Done,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(close_resp.status(), StatusCode::OK);

        let msgs = store::list_task_messages(&fx.state.db, &task.id).unwrap();
        let joined = msgs
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("Omarchy Test"));
        assert!(joined.contains("BW_SESSION"));
        assert!(!joined.contains(secret_marker));
        assert!(!joined.contains(bw_secret));

        let cards_json = std::fs::read_to_string(fx.state.data_dir.join(CARDS_FILENAME)).unwrap();
        assert!(!cards_json.contains(secret_marker));
        assert!(!cards_json.contains(bw_secret));
    }


    #[tokio::test]
    async fn two_terminals_on_one_worker_stay_independent() {
        let fx = setup_fixture().await;
        let worker = spawn_test_worker(&fx).await;

        let first = create_from_ui(&fx, worker_target(), true).await;
        let second = create_from_ui(&fx, worker_target(), true).await;
        assert_eq!(first.title.as_deref(), Some("Shell 1"));
        assert_eq!(second.title.as_deref(), Some("Shell 2"));
        let (first_tid, second_tid) = (live_terminal_id(&first), live_terminal_id(&second));
        assert_eq!(
            worker.state.terminals.idle_timeout_override(&first_tid),
            Some(Duration::from_secs(USER_TERMINAL_IDLE_SECS))
        );

        send_input(&fx.client, &fx.base, &first_tid, "echo FIRST_MARK\n").await;
        send_input(&fx.client, &fx.base, &second_tid, "echo SECOND_MARK\n").await;
        let first_out = wait_for_output(&fx.client, &fx.base, &first_tid, "FIRST_MARK").await;
        let second_out = wait_for_output(&fx.client, &fx.base, &second_tid, "SECOND_MARK").await;
        assert!(!first_out.contains("SECOND_MARK"));
        assert!(!second_out.contains("FIRST_MARK"));

        fx.state
            .terminal_cards
            .close_card(
                &fx.state,
                &first.id,
                CloseTerminalCardReq {
                    outcome: TerminalCardCloseOutcome::Done,
                },
            )
            .await
            .unwrap();
        assert_eq!(worker.state.terminals.open_count(), 1);
        send_input(&fx.client, &fx.base, &second_tid, "echo STILL_HERE\n").await;
        wait_for_output(&fx.client, &fx.base, &second_tid, "STILL_HERE").await;

        let agent = fx
            .state
            .terminal_cards
            .create_card_ready(&fx.state, new_card(worker_target()))
            .unwrap();
        let agent = fx
            .state
            .terminal_cards
            .start_card(&fx.state, &agent.id, StartTerminalCardReq::default())
            .await
            .unwrap();
        assert_eq!(
            worker
                .state
                .terminals
                .idle_timeout_override(&live_terminal_id(&agent)),
            None
        );
    }

    #[tokio::test]
    async fn worker_terminals_reattach_after_hub_restart_or_end_when_gone() {
        let fx = setup_fixture().await;
        let worker = spawn_test_worker(&fx).await;

        let kept = create_from_ui(&fx, worker_target(), true).await;
        let lost = create_from_ui(&fx, worker_target(), true).await;
        let (kept_tid, lost_tid) = (live_terminal_id(&kept), live_terminal_id(&lost));
        send_input(&fx.client, &fx.base, &kept_tid, "echo BEFORE_RESTART\n").await;
        wait_for_output(&fx.client, &fx.base, &kept_tid, "BEFORE_RESTART").await;

        fx.state.terminal_cards.relay.drop_links();
        assert!(worker.state.terminals.delete_session(&lost_tid).await);

        let restarted = open_hub_state(&fx.tmp.join("data"));
        let base = serve_hub(&restarted).await;
        assert_eq!(
            card_state(&restarted, &kept.id),
            TerminalCardStatus::Reconnecting {
                terminal_id: kept_tid.clone()
            }
        );
        restarted.terminal_cards.reattach_on_startup(&restarted);

        wait_for_state(&restarted, &kept.id, |s| {
            matches!(s, TerminalCardStatus::Live { .. })
        })
        .await;
        wait_for_output(&fx.client, &base, &kept_tid, "BEFORE_RESTART").await;
        send_input(&fx.client, &base, &kept_tid, "echo AFTER_RESTART\n").await;
        wait_for_output(&fx.client, &base, &kept_tid, "AFTER_RESTART").await;
        fx.client
            .post(format!("{base}/api/terminals/{kept_tid}/resize"))
            .json(&json!({ "cols": 100, "rows": 30 }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        wait_for_state(&restarted, &lost.id, |s| {
            *s == TerminalCardStatus::Ended {
                reason: TerminalEndReason::LinkLost,
                exit_code: None,
            }
        })
        .await;
    }

    #[tokio::test]
    async fn closing_or_ending_a_connecting_card_leaves_no_shell() {
        let fx = setup_fixture().await;
        let worker = spawn_test_worker(&fx).await;

        for close in [true, false] {
            let card = fx
                .state
                .terminal_cards
                .create_card_ready(&fx.state, new_card(worker_target()))
                .unwrap();
            worker.hold_creates.send(true).unwrap();
            let start = {
                let state = fx.state.clone();
                let id = card.id.clone();
                tokio::spawn(async move {
                    state
                        .terminal_cards
                        .start_card(&state, &id, StartTerminalCardReq::default())
                        .await
                })
            };
            wait_for_state(&fx.state, &card.id, |s| {
                *s == TerminalCardStatus::Connecting
            })
            .await;
            if close {
                fx.state
                    .terminal_cards
                    .close_card(
                        &fx.state,
                        &card.id,
                        CloseTerminalCardReq {
                            outcome: TerminalCardCloseOutcome::Dismissed,
                        },
                    )
                    .await
                    .unwrap();
            } else {
                fx.state
                    .terminal_cards
                    .end_card(&fx.state, &card.id)
                    .await
                    .unwrap();
            }
            worker.hold_creates.send(false).unwrap();
            let started = start.await.unwrap();

            assert_eq!(worker.state.terminals.open_count(), 0);
            if close {
                assert!(matches!(started, Err(TerminalCardError::NotFound(_))));
                assert!(fx.state.terminal_cards.list().is_empty());
            } else {
                let ended = TerminalCardStatus::Ended {
                    reason: TerminalEndReason::EndedByUser,
                    exit_code: None,
                };
                assert_eq!(started.unwrap().state, ended);
                assert_eq!(card_state(&fx.state, &card.id), ended);
            }
        }

        let local = fx
            .state
            .terminals
            .create_session(CreateTerminalReq {
                chat_id: None,
                cwd: None,
                initial_command: None,
                cols: None,
                rows: None,
            })
            .await
            .unwrap();
        let err = fx
            .state
            .terminal_cards
            .mark_live(
                &fx.state,
                "tcard-closed",
                &TerminalTarget::Local,
                local.id.clone(),
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, TerminalCardError::NotFound(_)));
        assert!(fx.state.terminals.get_buffer(&local.id).await.is_none());
    }

    #[tokio::test]
    async fn origin_and_shell_titles_follow_the_route() {
        let fx = setup_fixture().await;
        let forged: TerminalCard = fx
            .client
            .post(format!("{}/api/terminal-cards", fx.base))
            .json(&json!({
                "target": { "kind": "local" },
                "origin": "agent",
                "title": "Mine",
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(forged.origin, TerminalCardOrigin::User);
        assert_eq!(forged.title.as_deref(), Some("Shell 1"));
        let second = create_from_ui(&fx, TerminalTarget::Local, false).await;
        assert_eq!(second.title.as_deref(), Some("Shell 2"));

        let auth = AuthContext::AgentSession(SessionTokenInfo {
            token: "clks_agent".into(),
            chat_id: "chat-1".into(),
            provider_id: "claude".into(),
            workspace_dir: "/tmp".into(),
        });
        let out = fx.state.terminal_cards.open_tool(
            &fx.state,
            &auth,
            &json!({ "reason": "Sign in", "origin": "user" }),
        );
        assert!(matches!(out, ToolOutput::Json(_)));
        let agent = fx.state.terminal_cards.list().pop().unwrap();
        assert_eq!(agent.origin, TerminalCardOrigin::Agent);
        assert_eq!(agent.title, None);

        fx.state
            .terminal_cards
            .close_card(
                &fx.state,
                &forged.id,
                CloseTerminalCardReq {
                    outcome: TerminalCardCloseOutcome::Dismissed,
                },
            )
            .await
            .unwrap();
        let reused = create_from_ui(&fx, TerminalTarget::Local, false).await;
        assert_eq!(reused.title.as_deref(), Some("Shell 1"));
    }

    #[tokio::test]
    async fn rename_trims_persists_and_rejects_bad_titles() {
        let fx = setup_fixture().await;
        let card = create_from_ui(&fx, TerminalTarget::Local, false).await;
        let rename = |id: String, title: String| {
            fx.client
                .post(format!("{}/api/terminal-cards/{id}/rename", fx.base))
                .json(&RenameTerminalCardReq { title })
                .send()
        };

        let longest = "é".repeat(MAX_TERMINAL_TITLE_CHARS);
        for bad in [
            String::new(),
            "   ".to_string(),
            format!("{longest}x"),
            "two\nlines".to_string(),
            "trailing\n".to_string(),
            "tab\there".to_string(),
            "evil\u{202e}".to_string(),
            "line\u{2028}break".to_string(),
        ] {
            let resp = rename(card.id.clone(), bad.clone()).await.unwrap();
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "title {bad:?}");
        }
        let resp = rename(card.id.clone(), longest).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let renamed: TerminalCard = rename(card.id.clone(), "  Build logs  ".into())
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(renamed.title.as_deref(), Some("Build logs"));
        let disk = std::fs::read_to_string(fx.state.data_dir.join(CARDS_FILENAME)).unwrap();
        assert!(disk.contains("Build logs"));

        let missing = rename("tcard-nope".into(), "Name".into()).await.unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_machine_runs_at_most_eight_terminals_across_origins() {
        let fx = setup_fixture().await;
        let _worker = spawn_test_worker(&fx).await;
        for index in 0..MAX_TERMINALS_PER_MACHINE {
            let card = if index % 2 == 0 {
                create_from_ui(&fx, TerminalTarget::Local, false).await
            } else {
                fx.state
                    .terminal_cards
                    .create_card_ready(&fx.state, new_card(TerminalTarget::Local))
                    .unwrap()
            };
            let mut cards = fx.state.terminal_cards.lock();
            cards.iter_mut().find(|c| c.id == card.id).unwrap().state = TerminalCardStatus::Live {
                terminal_id: format!("fake-{index}"),
            };
        }

        let err = fx
            .state
            .terminal_cards
            .create_card_from_ui(&fx.state, ui_request(TerminalTarget::Local, true))
            .await
            .unwrap_err();
        assert_eq!(
            err,
            TerminalCardError::Conflict("This Mac has 8 terminals open. Close one.".into())
        );
        assert_eq!(
            fx.state.terminal_cards.list().len(),
            MAX_TERMINALS_PER_MACHINE
        );

        let waiting = fx
            .state
            .terminal_cards
            .create_card_ready(&fx.state, new_card(TerminalTarget::Local))
            .unwrap();
        let err = fx
            .state
            .terminal_cards
            .start_card(&fx.state, &waiting.id, StartTerminalCardReq::default())
            .await
            .unwrap_err();
        assert!(matches!(err, TerminalCardError::Conflict(_)));

        let elsewhere = create_from_ui(&fx, worker_target(), true).await;
        live_terminal_id(&elsewhere);
    }

    #[tokio::test]
    async fn idle_reaping_stops_only_user_terminals_on_this_machine() {
        let fx = setup_fixture().await;
        let user = create_from_ui(&fx, TerminalTarget::Local, true).await;
        let agent = fx
            .state
            .terminal_cards
            .create_card_ready(&fx.state, new_card(TerminalTarget::Local))
            .unwrap();
        let agent = fx
            .state
            .terminal_cards
            .start_card(&fx.state, &agent.id, StartTerminalCardReq::default())
            .await
            .unwrap();
        let user_tid = live_terminal_id(&user);

        fx.state
            .terminal_cards
            .reap_idle_local(&fx.state, Duration::from_secs(3600))
            .await;
        assert_eq!(card_state(&fx.state, &user.id), user.state);

        fx.state
            .terminal_cards
            .reap_idle_local(&fx.state, Duration::ZERO)
            .await;
        assert_eq!(
            card_state(&fx.state, &user.id),
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::Idle,
                exit_code: None,
            }
        );
        assert!(fx.state.terminals.get_buffer(&user_tid).await.is_none());
        assert_eq!(card_state(&fx.state, &agent.id), agent.state);

        fx.state
            .terminal_cards
            .end_card(&fx.state, &agent.id)
            .await
            .unwrap();
    }

    #[test]
    fn cards_saved_without_title_or_origin_still_load() {
        let tmp = std::env::temp_dir().join(format!("roger-term-old-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            tmp.join(CARDS_FILENAME),
            r#"[{"id":"tcard-old","target":{"kind":"local"},"machine_name":"This Mac",
                "reason":"Auth","state":{"status":"ready"},
                "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}]"#,
        )
        .unwrap();

        let cards = TerminalCards::open(&tmp, false).list();
        assert_eq!(cards[0].id, "tcard-old");
        assert_eq!(cards[0].title, None);
        assert_eq!(cards[0].origin, TerminalCardOrigin::Agent);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
