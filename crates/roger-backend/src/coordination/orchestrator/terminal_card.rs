use crate::app::{AppState, AuthContext};
use crate::coordination::orchestrator::runner::send_or_queue_task_message;
use crate::coordination::orchestrator::store;
use crate::coordination::orchestrator::terminal_handover::{
    report_when_done, validate_expected_keys, Handover, TerminalHandovers,
};
use crate::coordination::orchestrator::terminal_link::{
    RemoteTerminalOpenParams, RemoteTerminalRelay,
};
use crate::coordination::orchestrator::turbo;
use crate::coordination::orchestrator::vault_cards::require_secret_safe_worker;
use crate::coordination::orchestrator::types::{compact_single_line, AutonomyMode, OrchEvent};
use crate::events::ServerEvent;
use crate::mcp::secrets::write_private;
use crate::mcp::server::protocol::{arg_required_str, arg_str, ToolOutput};
use crate::vault::drops::DropFileStore;
use crate::worker::protocol::{
    is_encrypted_or_local_worker_url, validate_runtime_env_name, WorkerCreateTerminalReq,
    WorkerCreateTerminalResp, WorkerNodeStatus, WorkerSetRuntimeEnvReq,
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
    CloseTerminalCardReq, CreateTerminalCardReq, HandOverTerminalEnvReq, StartTerminalCardReq,
    TerminalBufferResponse, TerminalCard, TerminalCardCloseOutcome, TerminalCardStatus,
    TerminalCardUpdate, TerminalEndReason, TerminalTarget,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

const MAX_BODY: usize = 64 * 1024;
const CARDS_FILENAME: &str = "terminal_cards.json";
const MAX_LIVE_LOCAL_TERMINALS: usize = 4;
const LOCAL_HANDOVER_POLL: Duration = Duration::from_millis(500);
const WORKER_HANDOVER_POLL: Duration = Duration::from_secs(2);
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

#[derive(Default)]
pub struct AskingThread {
    pub task_id: String,
    pub title: Option<String>,
    pub expected_keys: Vec<String>,
}

#[derive(Clone)]
pub struct TerminalCards {
    path: Arc<PathBuf>,
    cards: Arc<Mutex<Vec<TerminalCard>>>,
    relay: RemoteTerminalRelay,
    exit_watcher_started: Arc<AtomicBool>,
    http: reqwest::Client,
    sandbox_mode: bool,
    handovers: TerminalHandovers,
}

impl TerminalCards {
    pub fn open(data_dir: &Path, sandbox_mode: bool) -> Self {
        let path = data_dir.join(CARDS_FILENAME);
        let mut cards = load_cards(&path);
        let now = Utc::now().to_rfc3339();
        let mut changed = false;
        for card in &mut cards {
            if matches!(
                card.state,
                TerminalCardStatus::Connecting
                    | TerminalCardStatus::Live { .. }
                    | TerminalCardStatus::Reconnecting { .. }
            ) {
                card.state = TerminalCardStatus::Ended {
                    reason: TerminalEndReason::RogerRestarted,
                    exit_code: None,
                };
                card.updated_at = now.clone();
                changed = true;
            }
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
            handovers: TerminalHandovers::default(),
        };
        DropFileStore::new(data_dir).shred_leftover_handovers();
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

    pub(crate) fn on_remote_exit(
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
    ) -> Result<(String, String, String), TerminalCardError> {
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
        Ok((url, token, view.name))
    }

    pub fn create_card_ready(
        &self,
        state: &AppState,
        target: TerminalTarget,
        reason: String,
        command: Option<String>,
        asking: Option<AskingThread>,
    ) -> Result<TerminalCard, TerminalCardError> {
        self.ensure_sandbox_allowed()?;
        let clean_cmd = normalize_optional_command(command).map_err(TerminalCardError::Invalid)?;
        let (machine_name, account) = match &target {
            TerminalTarget::Local => (local_machine_name(), local_account_name()),
            TerminalTarget::Worker { node_id } => {
                let (_, _, name) = self.validate_worker_target(state, node_id)?;
                (name, None)
            }
            TerminalTarget::Unknown => {
                return Err(TerminalCardError::Invalid(
                    "Unknown terminal target.".into(),
                ));
            }
        };

        let (source_task_id, source_title, expected_keys) = match asking {
            Some(asking) => (Some(asking.task_id), asking.title, asking.expected_keys),
            None => (None, None, Vec::new()),
        };
        let now = Utc::now().to_rfc3339();
        let card = TerminalCard {
            id: format!("tcard-{}", Uuid::new_v4()),
            target,
            machine_name,
            account,
            reason: compact_single_line(&reason, 240),
            command: clean_cmd,
            source_task_id,
            source_title,
            state: TerminalCardStatus::Ready,
            error: None,
            handed_over_keys: Vec::new(),
            expected_keys,
            passed_keys: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };

        {
            let mut cards = self.lock();
            cards.push(card.clone());
            self.persist(&cards)?;
        }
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
        let card = self.create_card_ready(state, req.target, reason, req.command, None)?;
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

    pub async fn start_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: StartTerminalCardReq,
    ) -> Result<TerminalCard, TerminalCardError> {
        self.ensure_sandbox_allowed()?;

        let (target, command, source_task_id, expected_keys) = {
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

            if cards[idx].target == TerminalTarget::Local {
                let live_local = cards
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| {
                        *i != idx
                            && c.target == TerminalTarget::Local
                            && matches!(
                                c.state,
                                TerminalCardStatus::Connecting
                                    | TerminalCardStatus::Live { .. }
                                    | TerminalCardStatus::Reconnecting { .. }
                            )
                    })
                    .count();
                if live_local >= MAX_LIVE_LOCAL_TERMINALS {
                    return Err(TerminalCardError::Conflict(format!(
                        "At most {MAX_LIVE_LOCAL_TERMINALS} local terminals can be open at once. End one before starting another."
                    )));
                }
            }

            cards[idx].state = TerminalCardStatus::Connecting;
            cards[idx].error = None;
            cards[idx].passed_keys.clear();
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            let snapshot = cards[idx].clone();
            Self::publish(state, card_id, Some(snapshot.clone()));
            (
                snapshot.target,
                snapshot.command,
                snapshot.source_task_id,
                snapshot.expected_keys,
            )
        };

        let cols = req.cols.unwrap_or(80).clamp(10, 500);
        let rows = req.rows.unwrap_or(24).clamp(2, 200);

        let run = match (&command, &source_task_id) {
            (Some(_), Some(task_id)) if !expected_keys.is_empty() => {
                let prepared = self
                    .handovers
                    .prepare(state, card_id, task_id, &target, &expected_keys)
                    .await;
                match prepared {
                    Ok(run) => Some(run),
                    Err(err) => {
                        let msg = format!(
                            "Roger couldn't make a private file for {}: {err}",
                            expected_keys.join(", ")
                        );
                        self.mark_failed(state, card_id, &msg);
                        return Err(TerminalCardError::Failed(msg));
                    }
                }
            }
            _ => None,
        };
        let command = match &run {
            Some(_) => command.as_deref().map(report_when_done),
            None => command,
        };
        let key_files = run.as_ref().map(|run| run.env.clone()).unwrap_or_default();
        let started = self
            .open_session(state, card_id, target.clone(), command, source_task_id, key_files, (cols, rows))
            .await;
        if let Some(run) = run {
            if started.is_ok() {
                self.watch_handover(state, card_id, run.run_id, &target);
            } else {
                self.handovers.finish(state, card_id, Some(&run.run_id)).await;
            }
        }
        started
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    async fn open_session(
        &self,
        state: &AppState,
        card_id: &str,
        target: TerminalTarget,
        command: Option<String>,
        source_task_id: Option<String>,
        key_files: BTreeMap<String, String>,
        (cols, rows): (u16, u16),
    ) -> Result<TerminalCard, TerminalCardError> {
        match target {
            TerminalTarget::Local => {
                self.ensure_local_exit_watcher(state);
                let home = dirs::home_dir().map(|p| p.to_string_lossy().to_string());
                let env: Vec<(&str, &str)> = key_files
                    .iter()
                    .map(|(name, path)| (name.as_str(), path.as_str()))
                    .collect();
                match state
                    .terminals
                    .create_session_with_env(
                        CreateTerminalReq {
                            chat_id: source_task_id,
                            cwd: home,
                            initial_command: command,
                            cols: Some(cols),
                            rows: Some(rows),
                        },
                        &env,
                    )
                    .await
                {
                    Ok(info) => {
                        let account = local_account_name();
                        self.mark_live(state, card_id, info.id, account)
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
                    key_files,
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
                self.mark_live(state, card_id, created.id, account)
            }
            TerminalTarget::Unknown => {
                let msg = "Unknown terminal target.".to_string();
                self.mark_failed(state, card_id, &msg);
                Err(TerminalCardError::Invalid(msg))
            }
        }
    }

    pub fn passed_env(&self, task_id: &str) -> BTreeMap<String, String> {
        self.handovers.env_for_task(task_id)
    }

    pub fn forget_task(&self, task_id: &str) {
        self.handovers.forget_task(task_id);
    }

    fn update_card(&self, state: &AppState, card_id: &str, change: impl FnOnce(&mut TerminalCard)) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards.iter_mut().find(|c| c.id == card_id) else {
                return;
            };
            let before = card.clone();
            change(card);
            if *card == before {
                return;
            }
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            if let Err(err) = self.persist(&cards) {
                eprintln!("[terminal-card] {}", err.message());
            }
            snapshot
        };
        Self::publish(state, card_id, Some(updated));
    }

    fn watch_handover(
        &self,
        state: &AppState,
        card_id: &str,
        run_id: String,
        target: &TerminalTarget,
    ) {
        let poll = match target {
            TerminalTarget::Worker { .. } => WORKER_HANDOVER_POLL,
            _ => LOCAL_HANDOVER_POLL,
        };
        let (cards, state, card_id) = (self.clone(), state.clone(), card_id.to_string());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(poll).await;
                // why: read before collecting, so an ended terminal still gets one last look.
                let running = cards
                    .lock()
                    .iter()
                    .any(|c| c.id == card_id && active_terminal_id(&c.state).is_some());
                match cards.collect_handover(&state, &card_id, Some(&run_id)).await {
                    Handover::Gone | Handover::Passed { .. } => return,
                    Handover::Waiting | Handover::Refused(_) if running => {}
                    Handover::Waiting | Handover::Refused(_) => {
                        cards.handovers.finish(&state, &card_id, Some(&run_id)).await;
                        cards.update_card(&state, &card_id, |card| {
                            card.error.get_or_insert_with(|| {
                                "The terminal ended before the command finished, so nothing was passed. Start it again or use Share key….".into()
                            });
                        });
                        return;
                    }
                }
            }
        });
    }

    async fn collect_handover(
        &self,
        state: &AppState,
        card_id: &str,
        run_id: Option<&str>,
    ) -> Handover {
        let outcome = self.handovers.collect(state, card_id, run_id).await;
        match &outcome {
            Handover::Gone | Handover::Waiting => {}
            Handover::Refused(why) => self.update_card(state, card_id, |card| {
                card.error = Some(format!("{why} Run it again or use Share key…."));
            }),
            Handover::Passed { task_id, keys } => {
                self.update_card(state, card_id, |card| {
                    card.passed_keys = keys.clone();
                    card.error = None;
                });
                state.acp_manager.detach_idle_chat(task_id).await;
                let note = format!(
                    "The user ran the command. Now set as environment variables for this thread only, until Roger restarts: {}. Use them by name and never print them.",
                    keys.join(", ")
                );
                if let Err(err) =
                    send_or_queue_task_message(state.clone(), task_id.clone(), note, Vec::new())
                        .await
                {
                    eprintln!("[terminal-card] could not resume {task_id}: {err}");
                }
            }
        }
        outcome
    }

    fn mark_live(
        &self,
        state: &AppState,
        card_id: &str,
        terminal_id: String,
        account: Option<String>,
    ) -> Result<TerminalCard, TerminalCardError> {
        let out = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(TerminalCardError::gone)?;
            if account.is_some() {
                cards[idx].account = account;
            }
            cards[idx].state = TerminalCardStatus::Live { terminal_id };
            cards[idx].error = None;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            cards[idx].clone()
        };
        Self::publish(state, card_id, Some(out.clone()));
        Ok(out)
    }

    fn mark_failed(&self, state: &AppState, card_id: &str, error: &str) {
        let updated = {
            let mut cards = self.lock();
            let Some(card) = cards.iter_mut().find(|c| c.id == card_id) else {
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
        if req.outcome == TerminalCardCloseOutcome::Done {
            self.collect_handover(state, card_id, None).await;
        }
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

        self.handovers.finish(state, card_id, None).await;

        Self::publish(state, card_id, None);

        let already_told = !removed.passed_keys.is_empty() && removed.handed_over_keys.is_empty();
        if let Some(task_id) = removed.source_task_id.clone().filter(|_| !already_told) {
            let note = format_close_notification(req.outcome, &removed);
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
        let keys: Vec<String> = match args.get("keys") {
            None | Some(Value::Null) => Vec::new(),
            Some(raw) => serde_json::from_value(raw.clone())
                .map_err(|_| "'keys' must be a list of environment variable names".to_string())?,
        };
        let expected_keys = validate_expected_keys(&keys, command.as_deref())?;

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

        if !expected_keys.is_empty() {
            if source_task_id.is_none() {
                return Err("Only a thread can ask for 'keys'.".to_string());
            }
            if let Some(node_id) = &caller_node_id {
                require_secret_safe_worker(state, node_id)?;
            }
        }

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
                target,
                reason,
                command,
                source_task_id.map(|task_id| AskingThread {
                    task_id,
                    title: source_title,
                    expected_keys,
                }),
            )
            .map_err(|e| e.message().to_string())?;

        Ok(json!({
            "opened": true,
            "card_id": card.id,
            "status": "Waiting for the user",
            "keys": card.expected_keys,
        }))
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/terminal-cards", get(list_cards).post(create_card))
        .route("/api/terminal-cards/{id}/start", post(start_card))
        .route("/api/terminal-cards/{id}/end", post(end_card))
        .route("/api/terminal-cards/{id}/close", post(close_card))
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

fn format_close_notification(outcome: TerminalCardCloseOutcome, card: &TerminalCard) -> String {
    let machine_name = &card.machine_name;
    if outcome == TerminalCardCloseOutcome::Dismissed {
        return format!("The user dismissed the terminal on {machine_name}.");
    }
    let mut note = format!("The user finished in the terminal on {machine_name}.");
    if !card.handed_over_keys.is_empty() {
        note.push_str(&format!(" Shared keys: {}.", card.handed_over_keys.join(", ")));
    }
    let missing: Vec<&str> = card
        .expected_keys
        .iter()
        .filter(|key| !card.passed_keys.contains(key) && !card.handed_over_keys.contains(key))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        note.push_str(&format!(" Not passed: {}.", missing.join(", ")));
    }
    note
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
    use tokio::net::TcpListener;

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
        let db = Database::open(&data).unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let state = AppState::new_with_data_dir(db, agents, data, 0);
        let app = crate::server::build_app(state.clone(), Arc::new(String::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Fixture {
            base: format!("http://{addr}"),
            client: reqwest::Client::new(),
            state,
            tmp,
        }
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
            expected_keys: Vec::new(),
            passed_keys: Vec::new(),
            created_at: now.clone(),
            updated_at: now.clone(),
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
            .create_card_ready(&fx.state, TerminalTarget::Local, "Sign in".into(), None, None)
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
            .create_card_ready(&fx.state, TerminalTarget::Local, "Paste key".into(), None, None)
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
        use crate::worker::protocol::{WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus};
        use crate::worker::server::{build_worker_router, WorkerServerConfig, WorkerServerState};
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use std::net::IpAddr;

        let fx = setup_fixture().await;
        let worker_dir = fx.tmp.join("worker_data");
        std::fs::create_dir_all(&worker_dir).unwrap();
        let worker_token = "rgw_e2e_terminal_token".to_string();
        let node_id = "wkr_e2e_term".to_string();

        let cfg = WorkerServerConfig {
            node_id: node_id.clone(),
            worker_name: "Omarchy Test".to_string(),
            bind_ip: IpAddr::from([127, 0, 0, 1]),
            port: 0,
            data_dir: worker_dir.clone(),
            token: worker_token.clone(),
            max_concurrent_tasks: 2,
            max_heavy_commands: 2,
            register_mock_agent: false,
            update_target: None,
            source_dir: None,
            allow_terminals: true,
            config_path: None,
            projects_root: None,
        };
        let (worker_state, proxy_handle) = WorkerServerState::new(cfg).await.unwrap();
        let worker_app = build_worker_router(worker_state.clone());
        let worker_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let worker_addr = worker_listener.local_addr().unwrap();
        let worker_handle = tokio::spawn(async move {
            let _ = axum::serve(worker_listener, worker_app).await;
            proxy_handle.abort();
        });

        let caps = WorkerCapabilities {
            supports_terminal: true,
            ..Default::default()
        };
        let now = Utc::now().to_rfc3339();
        let secret_key = format!("worker/{node_id}/token");
        fx.state
            .db
            .insert_worker_node(&WorkerNodeRecord {
                id: node_id.clone(),
                name: "Omarchy Test".into(),
                tailscale_url: format!("http://{worker_addr}"),
                token_secret_key: secret_key.clone(),
                enabled: true,
                auto_sync_configs: false,
                routing_priority: 0,
                max_slots_override: None,
                status: WorkerNodeStatus::Online,
                capabilities: caps,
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
            .set(&secret_key, &worker_token)
            .unwrap();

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
                TerminalTarget::Worker {
                    node_id: node_id.clone(),
                },
                "Run interactive login".into(),
                None,
                Some(AskingThread {
                    task_id: task.id.clone(),
                    title: Some(task.title.clone()),
                    ..Default::default()
                }),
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

        worker_handle.abort();
    }

    fn asking_task(fx: &Fixture, title: &str) -> (String, AuthContext) {
        let task = store::create_task(
            &fx.state.db,
            CreateOrchTaskParams {
                title: title.into(),
                goal: title.into(),
                agent_id: "no-such-agent".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let session = fx.state.session_tokens.mint(&task.id, "no-such-agent", "/tmp");
        (task.id, AuthContext::AgentSession(session))
    }

    async fn run_for_keys(fx: &Fixture, auth: &AuthContext, command: &str) -> TerminalCard {
        let cards = &fx.state.terminal_cards;
        let opened = match cards.open_tool(
            &fx.state,
            auth,
            &json!({ "reason": "Sign in", "command": command, "keys": ["DEMO_SESSION"] }),
        ) {
            ToolOutput::Json(value) => value,
            ToolOutput::Error(err) => panic!("{err}"),
        };
        let card_id = opened["card_id"].as_str().unwrap();
        cards
            .start_card(&fx.state, card_id, StartTerminalCardReq::default())
            .await
            .unwrap()
    }

    async fn wait_for_card(
        fx: &Fixture,
        card_id: &str,
        ready: impl Fn(&TerminalCard) -> bool,
    ) -> TerminalCard {
        // why: a login shell sources the user's profile, which takes seconds on a loaded machine.
        for _ in 0..300 {
            let found = fx.state.terminal_cards.list().into_iter().find(|c| c.id == card_id);
            if let Some(card) = found.filter(|card| ready(card)) {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("card never got there: {:?}", fx.state.terminal_cards.list());
    }

    fn files_holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(files_holding(&path, needle));
            } else if fs::read(&path)
                .unwrap()
                .windows(needle.len())
                .any(|part| part == needle.as_bytes())
            {
                found.push(path);
            }
        }
        found
    }

    fn key_files(fx: &Fixture, task_id: &str) -> usize {
        fs::read_dir(fx.state.data_dir.join("vault-drops").join(task_id))
            .map(|files| files.count())
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn a_command_hands_its_key_to_the_asking_thread_only() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let fx = setup_fixture().await;
        let (task_id, auth) = asking_task(&fx, "Unlock");
        let (other_id, _) = asking_task(&fx, "Unrelated");
        let value = "fake-session-value-314159";
        let source = fx.tmp.join("login-output");
        fs::write(&source, value).unwrap();

        let mut events = fx.state.events.subscribe();
        let seen = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = seen.clone();
        let listener = tokio::spawn(async move {
            while let Ok(event) = events.recv().await {
                let mut sink = sink.lock().unwrap();
                if let ServerEvent::TerminalOutput { data_b64, .. } = &event {
                    sink.extend(STANDARD.decode(data_b64).unwrap());
                } else {
                    sink.extend(format!("{event:?}").into_bytes());
                }
            }
        });

        let command = format!("cat {} > \"$ROGER_KEY_FILE_DEMO_SESSION\"", source.display());
        let card = run_for_keys(&fx, &auth, &command).await;
        assert_eq!(card.expected_keys, ["DEMO_SESSION"]);
        let card = wait_for_card(&fx, &card.id, |c| !c.passed_keys.is_empty()).await;
        assert_eq!(card.passed_keys, ["DEMO_SESSION"]);
        assert_eq!(card.error, None);

        let cards = &fx.state.terminal_cards;
        assert_eq!(
            cards.passed_env(&task_id).get("DEMO_SESSION").map(String::as_str),
            Some(value)
        );
        assert!(cards.passed_env(&other_id).is_empty());
        assert!(!fx.state.acp_manager.runtime_env_snapshot().contains_key("DEMO_SESSION"));
        let task = store::get_task(&fx.state.db, &task_id).unwrap().unwrap();
        let (env, note) =
            crate::coordination::orchestrator::vault_cards::resolve_turn_secrets(&fx.state, &task, None)
                .await;
        assert_eq!(env.get("DEMO_SESSION").map(String::as_str), Some(value));
        assert!(note.is_none());

        let mut told = String::new();
        for _ in 0..50 {
            told = serde_json::to_string(&store::list_task_messages(&fx.state.db, &task_id).unwrap())
                .unwrap();
            if told.contains("DEMO_SESSION") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(told.contains("DEMO_SESSION"));

        cards.end_card(&fx.state, &card.id).await.unwrap();
        listener.abort();
        let seen = String::from_utf8_lossy(&seen.lock().unwrap()).into_owned();
        assert!(seen.contains("ROGER_KEYS_DONE"), "the listener saw the terminal");
        assert!(!seen.contains(value));
        assert_eq!(files_holding(&fx.state.data_dir, value), Vec::<PathBuf>::new());
        assert_eq!(key_files(&fx, &task_id), 0);
    }

    #[tokio::test]
    async fn a_failed_command_passes_nothing_and_leaves_no_file() {
        let fx = setup_fixture().await;
        let (task_id, auth) = asking_task(&fx, "Unlock");
        let command = "sh -c 'echo fake-partial-value; exit 3' > \"$ROGER_KEY_FILE_DEMO_SESSION\"";
        let card = run_for_keys(&fx, &auth, command).await;
        let failed = wait_for_card(&fx, &card.id, |c| c.error.is_some()).await;
        assert!(failed.error.unwrap().contains("Share key"));
        assert!(failed.passed_keys.is_empty());
        assert!(fx.state.terminal_cards.passed_env(&task_id).is_empty());

        fx.state
            .terminal_cards
            .close_card(
                &fx.state,
                &card.id,
                CloseTerminalCardReq {
                    outcome: TerminalCardCloseOutcome::Done,
                },
            )
            .await
            .unwrap();
        assert_eq!(key_files(&fx, &task_id), 0);
        assert!(fx.state.terminal_cards.passed_env(&task_id).is_empty());
        let told =
            serde_json::to_string(&store::list_task_messages(&fx.state.db, &task_id).unwrap()).unwrap();
        assert!(told.contains("Not passed: DEMO_SESSION"));
    }

    #[tokio::test]
    async fn keys_need_a_command_that_writes_them_and_an_allowed_name() {
        let fx = setup_fixture().await;
        let (_, auth) = asking_task(&fx, "Unlock");
        for (keys, command) in [
            (json!(["DEMO_SESSION"]), "some-login"),
            (json!(["NODE_OPTIONS"]), "x > $ROGER_KEY_FILE_NODE_OPTIONS"),
            (json!(["BWS_ACCESS_TOKEN"]), "x > $ROGER_KEY_FILE_BWS_ACCESS_TOKEN"),
            (json!("DEMO_SESSION"), "x > $ROGER_KEY_FILE_DEMO_SESSION"),
        ] {
            let out = fx.state.terminal_cards.open_tool(
                &fx.state,
                &auth,
                &json!({ "reason": "Sign in", "command": command, "keys": keys }),
            );
            assert!(matches!(out, ToolOutput::Error(_)), "{keys} with {command}");
        }
        assert!(fx.state.terminal_cards.list().is_empty());
    }
}
