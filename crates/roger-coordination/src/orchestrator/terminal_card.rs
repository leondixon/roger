use crate::state::{AppState, AuthContext};
use crate::orchestrator::checkout_queue::{
    resolve_task_repo_name, resolve_task_repo_path,
};
use crate::orchestrator::nodes::slugify_branch_hint;
use crate::orchestrator::runner::send_or_queue_task_message;
use crate::orchestrator::store;
use crate::orchestrator::terminal_handover::{
    report_when_done, validate_expected_keys, Handover, TerminalHandovers,
};
use crate::orchestrator::terminal_link::{
    RemoteTerminalOpenParams, RemoteTerminalRelay,
};
use crate::orchestrator::turbo;
use crate::orchestrator::vault_cards::require_secret_safe_worker;
use crate::orchestrator::types::{
    compact_single_line, AutonomyMode, OrchEvent, OrchTask,
};
use crate::events::ServerEvent;
use crate::mcp::secrets::write_private;
use crate::mcp::server::protocol::{arg_required_str, arg_str, ToolOutput};
use crate::vault::drops::DropFileStore;
use crate::worker::protocol::{
    is_encrypted_or_local_worker_url, validate_runtime_env_name, WorkerCreateTerminalReq,
    WorkerCreateTerminalResp, WorkerNodeStatus, WorkerNodeView, WorkerSetRuntimeEnvReq,
    WorkerTerminalBlock, WorkerTerminalFolder,
};
use crate::models::Project;
use crate::workspace::terminal::{ActionProgram, CreateTerminalReq, PendingBlock};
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
    delivery_for, terminal_title_from, validate_block, ActionState, BlockDelivery, BlockRun,
    TerminalAction,
};
use roger_protocol::{
    CloseTerminalCardReq, CreateTerminalCardReq, HandOverTerminalEnvReq, RenameTerminalCardReq,
    StartTerminalCardReq, TerminalBufferResponse, TerminalCard, TerminalCardCloseOutcome,
    TerminalCardOrigin, TerminalCardStatus, TerminalCardUpdate, TerminalEndReason, TerminalTarget,
    MAX_TERMINALS_PER_MACHINE, MAX_TERMINAL_TITLE_CHARS, USER_TERMINAL_IDLE_SECS,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

const MAX_BODY: usize = 64 * 1024;
const CARDS_FILENAME: &str = "terminal_cards.json";
const LOCAL_HANDOVER_POLL: Duration = Duration::from_millis(500);
const WORKER_HANDOVER_POLL: Duration = Duration::from_secs(2);
const LOCAL_IDLE_REAP_INTERVAL: Duration = Duration::from_secs(60);
const LOCAL_MACHINE_NAME: &str = "This Mac";
const UPDATE_WORKER_FOR_TERMINAL_ERR: &str = "Update this worker to open a terminal";
const UPDATE_WORKER_FOR_BLOCK_ERR: &str = "Update this worker to run a block";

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
    pub expected_keys: Vec<String>,
    pub title: Option<String>,
    pub action: Option<TerminalAction>,
}

const DONE_SHOWN_FOR: Duration = Duration::from_secs(2);

fn settle_action(
    card: &mut TerminalCard,
    reason: TerminalEndReason,
    exit_code: Option<i32>,
) -> bool {
    if !card.action_state.is_some_and(ActionState::is_running) {
        return false;
    }
    let ended = match reason {
        TerminalEndReason::Exited => ActionState::from_exit(exit_code),
        _ => ActionState::Failed { exit_code },
    };
    card.action_state = Some(ended);
    ended == ActionState::Succeeded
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
            if !is_running(&card.state) {
                continue;
            }
            let worker_terminal_id = match card.target {
                // why: a pending key hand-over lives in memory, so it cannot survive the restart.
                TerminalTarget::Worker { .. }
                    if !sandbox_mode && card.expected_keys.len() == card.passed_keys.len() =>
                {
                    active_terminal_id(&card.state)
                }
                _ => None,
            };
            card.state = match worker_terminal_id {
                Some(terminal_id) => TerminalCardStatus::Reconnecting {
                    terminal_id: terminal_id.to_string(),
                },
                None => {
                    settle_action(card, TerminalEndReason::RogerRestarted, None);
                    TerminalCardStatus::Ended {
                        reason: TerminalEndReason::RogerRestarted,
                        exit_code: None,
                    }
                }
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
            let succeeded = settle_action(card, reason, exit_code);
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some((snapshot, succeeded))
        };
        if let Some((card, succeeded)) = updated {
            Self::publish(state, card_id, Some(card));
            if succeeded {
                self.finish_action(state, card_id);
            }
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
            let succeeded = settle_action(card, TerminalEndReason::Exited, exit_code);
            card.updated_at = Utc::now().to_rfc3339();
            let snapshot = card.clone();
            let _ = self.persist(&cards);
            Some((snapshot, succeeded))
        };
        if let Some((card, succeeded)) = updated {
            let card_id = card.id.clone();
            Self::publish(state, &card_id, Some(card));
            if succeeded {
                self.finish_action(state, &card_id);
            }
        }
    }

    pub(crate) fn on_action_state(
        &self,
        state: &AppState,
        card_id: &str,
        terminal_id: &str,
        action_state: ActionState,
    ) {
        let mut succeeded = false;
        self.update_card(state, card_id, |card| {
            let is_current = card.action_terminal_id.as_deref() == Some(terminal_id)
                && card.action_state.is_some_and(ActionState::is_running);
            if is_current {
                card.action_state = Some(action_state);
                succeeded = action_state == ActionState::Succeeded;
            }
        });
        if succeeded {
            self.finish_action(state, card_id);
        }
    }

    fn finish_action(&self, state: &AppState, card_id: &str) {
        let (cards, state, card_id) = (self.clone(), state.clone(), card_id.to_string());
        tokio::spawn(async move {
            let action = cards
                .lock()
                .iter()
                .find(|c| c.id == card_id)
                .and_then(|c| Some((c.target.clone(), c.action.clone()?)));
            let continued = async {
                if let Some((target, action)) = action {
                    if let TerminalAction::InstallTool { tool, then, .. } = *action {
                        super::tool_install::carry_on(&state, &target, tool, then).await;
                    }
                }
            };
            tokio::join!(continued, tokio::time::sleep(DONE_SHOWN_FOR));
            let req = CloseTerminalCardReq {
                outcome: TerminalCardCloseOutcome::Done,
            };
            // why: the user may have closed it already.
            let _ = cards.close_card(&state, &card_id, req).await;
        });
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
        self.insert_card(state, new, None, TerminalCardOrigin::Agent, false)
    }

    fn insert_card(
        &self,
        state: &AppState,
        new: NewTerminalCard,
        block: Option<Box<BlockRun>>,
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
                if block.is_some() {
                    ensure_runs_blocks(&view)?;
                }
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
                .then(|| next_shell_title(&cards, &target))
                .or(new.title);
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
                expected_keys: new.expected_keys,
                passed_keys: Vec::new(),
                created_at: now.clone(),
                updated_at: now,
                title,
                origin,
                block,
                folder: None,
                action: new.action.map(Box::new),
                action_state: None,
                action_terminal_id: None,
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
        let title = req
            .title
            .as_deref()
            .map(validate_title)
            .transpose()
            .map_err(TerminalCardError::Invalid)?;
        let mut command = req.command;
        let block = match req.block {
            Some(block) => {
                if normalize_optional_command(command.take())
                    .map_err(TerminalCardError::Invalid)?
                    .is_some()
                {
                    return Err(TerminalCardError::Invalid(
                        "A terminal card can't have both a command and a block.".into(),
                    ));
                }
                Some(checked_block(block)?)
            }
            None => None,
        };
        let source_id = req
            .source_task_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| block.as_ref().and_then(|block| block.origin.task_id.as_deref()));
        let source = source_id
            .map(|task_id| store::get_task(&state.db, task_id))
            .transpose()
            .map_err(TerminalCardError::Failed)?
            .flatten();
        let origin = if req.open_in_deck {
            TerminalCardOrigin::Agent
        } else {
            TerminalCardOrigin::User
        };
        if req.open_in_deck && block.is_none() {
            if let Some(ref task) = source {
                let clean_cmd = normalize_optional_command(command.clone())
                    .map_err(TerminalCardError::Invalid)?;
                if let Some(existing) = self.find_active_card_for_task(&task.id, &clean_cmd) {
                    if req.start_immediately && existing.state == TerminalCardStatus::Ready {
                        return self
                            .start_card(
                                state,
                                &existing.id,
                                StartTerminalCardReq {
                                    cols: req.cols,
                                    rows: req.rows,
                                },
                            )
                            .await;
                    }
                    return Ok(existing);
                }
            }
        }
        let action = if req.open_in_deck {
            self.command_action(state, &req.target, command.as_deref())
        } else {
            None
        };
        let card = self.insert_card(
            state,
            NewTerminalCard {
                target: req.target,
                reason,
                command,
                source_task_id: source.as_ref().map(|task| task.id.clone()),
                source_title: source.map(|task| task.title),
                expected_keys: Vec::new(),
                title,
                action,
            },
            block,
            origin,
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

    fn find_active_card_for_task(
        &self,
        task_id: &str,
        clean_cmd: &Option<String>,
    ) -> Option<TerminalCard> {
        let cards = self.lock();
        cards
            .iter()
            .find(|card| {
                card.source_task_id.as_deref() == Some(task_id)
                    && &card.command == clean_cmd
                    && !matches!(
                        card.state,
                        TerminalCardStatus::Ended { .. } | TerminalCardStatus::Unknown
                    )
            })
            .cloned()
    }

    fn command_action(
        &self,
        state: &AppState,
        target: &TerminalTarget,
        command: Option<&str>,
    ) -> Option<TerminalAction> {
        command.filter(|command| !command.trim().is_empty())?;
        let understood = match target {
            TerminalTarget::Worker { node_id } => state
                .workers
                .lookup_worker_for_terminal(state, node_id)
                .is_ok_and(|(_, _, view)| view.capabilities.supports_tool_install),
            _ => true,
        };
        understood.then_some(TerminalAction::Command)
    }

    pub(super) async fn run_install(
        &self,
        state: &AppState,
        target: TerminalTarget,
        source: Option<&OrchTask>,
        action: TerminalAction,
        size: StartTerminalCardReq,
    ) -> Result<TerminalCard, TerminalCardError> {
        let TerminalAction::InstallTool {
            tool,
            install,
            then,
        } = &action
        else {
            return Err(TerminalCardError::Invalid("That isn't an install.".into()));
        };
        let known = {
            let mut cards = self.lock();
            let known = cards.iter_mut().find(|card| {
                card.target == target
                    && matches!(
                        card.action.as_deref(),
                        Some(TerminalAction::InstallTool { tool: known, .. }) if known == tool
                    )
                    && card.action_state != Some(ActionState::Succeeded)
            });
            let known = known.map(|card| {
                let running = is_running(&card.state);
                if let Some(TerminalAction::InstallTool {
                    install: known_install,
                    then: known_then,
                    ..
                }) = card.action.as_deref_mut()
                {
                    if running {
                        for next in then {
                            if !known_then.contains(next) {
                                known_then.push(next.clone());
                            }
                        }
                    } else {
                        *known_install = install.clone();
                        *known_then = then.clone();
                    }
                }
                if !running {
                    card.command = Some(install.command_text());
                    card.source_task_id = source.map(|task| task.id.clone());
                    card.source_title = source.map(|task| task.title.clone());
                }
                card.clone()
            });
            if known.is_some() {
                self.persist(&cards)?;
            }
            known
        };
        if let Some(card) = known {
            Self::publish(state, &card.id, Some(card.clone()));
            if is_running(&card.state) {
                return Ok(card);
            }
            return self.start_card(state, &card.id, size).await;
        }
        let name = tool.name();
        let card = self.insert_card(
            state,
            NewTerminalCard {
                target,
                reason: format!("Install {name}"),
                command: Some(install.command_text()),
                source_task_id: source.map(|task| task.id.clone()),
                source_title: source.map(|task| task.title.clone()),
                expected_keys: Vec::new(),
                title: Some(format!("Install {name}")),
                action: Some(action),
            },
            None,
            TerminalCardOrigin::Agent,
            true,
        )?;
        self.start_card(state, &card.id, size).await
    }

    pub async fn open_for_decision_option(
        &self,
        state: &AppState,
        task: &super::types::OrchTask,
        reason: String,
        command: Option<String>,
    ) -> Result<TerminalCard, TerminalCardError> {
        let clean_cmd =
            normalize_optional_command(command).map_err(TerminalCardError::Invalid)?;
        if let Some(existing) = self.find_active_card_for_task(&task.id, &clean_cmd) {
            if existing.state == TerminalCardStatus::Ready {
                return self
                    .start_card(
                        state,
                        &existing.id,
                        StartTerminalCardReq {
                            cols: Some(80),
                            rows: Some(24),
                        },
                    )
                    .await;
            }
            return Ok(existing);
        }

        let node_id = task
            .node_id
            .as_deref()
            .or(task.requested_node_id.as_deref())
            .map(str::trim)
            .filter(|n| {
                !n.is_empty()
                    && !n.eq_ignore_ascii_case("local")
                    && !n.eq_ignore_ascii_case("auto")
            });
        let target = match node_id {
            Some(id) => TerminalTarget::Worker {
                node_id: id.to_string(),
            },
            None => TerminalTarget::Local,
        };

        let action = self.command_action(state, &target, clean_cmd.as_deref());
        let card = self.insert_card(
            state,
            NewTerminalCard {
                target,
                title: Some(terminal_title_from(&reason)).filter(|title| !title.is_empty()),
                action,
                reason,
                command: clean_cmd,
                source_task_id: Some(task.id.clone()),
                source_title: Some(task.title.clone()).filter(|t| !t.trim().is_empty()),
                expected_keys: Vec::new(),
            },
            None,
            TerminalCardOrigin::Agent,
            true,
        )?;
        self.start_card(
            state,
            &card.id,
            StartTerminalCardReq {
                cols: Some(80),
                rows: Some(24),
            },
        )
        .await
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

        let (target, command, block, source_task_id, expected_keys, origin, action, old_output) = {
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

            if matches!(cards[idx].state, TerminalCardStatus::Ended { .. }) {
                if let Some(block) = cards[idx].block.as_mut() {
                    block.delivery = BlockDelivery::Paste;
                }
            }
            cards[idx].state = TerminalCardStatus::Connecting;
            cards[idx].error = None;
            cards[idx].passed_keys.clear();
            cards[idx].action_state = cards[idx].action.is_some().then_some(ActionState::Running);
            let old_output = cards[idx].action_terminal_id.take();
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            let snapshot = cards[idx].clone();
            Self::publish(state, card_id, Some(snapshot.clone()));
            (
                snapshot.target,
                snapshot.command,
                snapshot.block,
                snapshot.source_task_id,
                snapshot.expected_keys,
                snapshot.origin,
                snapshot.action.map(|action| *action),
                old_output,
            )
        };
        if let Some(terminal_id) = old_output {
            self.stop_session(state, &target, &terminal_id).await;
        }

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
            .open_session(state, card_id, target.clone(), command, block, source_task_id, origin, action, key_files, (cols, rows))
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
        block: Option<Box<BlockRun>>,
        source_task_id: Option<String>,
        origin: TerminalCardOrigin,
        action: Option<TerminalAction>,
        key_files: BTreeMap<String, String>,
        (cols, rows): (u16, u16),
    ) -> Result<TerminalCard, TerminalCardError> {
        match target {
            TerminalTarget::Local => {
                self.ensure_local_exit_watcher(state);
                let cwd = match &block {
                    Some(_) => {
                        let folder = local_block_folder(state, source_task_id.as_deref());
                        self.update_card(state, card_id, |card| card.folder = folder.clone());
                        folder
                    }
                    None => dirs::home_dir().map(|p| p.to_string_lossy().to_string()),
                };
                let env: Vec<(&str, &str)> = key_files
                    .iter()
                    .map(|(name, path)| (name.as_str(), path.as_str()))
                    .collect();
                let program = action.and_then(|action| match action {
                    TerminalAction::InstallTool { install, .. } => {
                        Some(ActionProgram::Install(install))
                    }
                    TerminalAction::Command => command.clone().map(ActionProgram::Shell),
                });
                let req = CreateTerminalReq {
                    chat_id: source_task_id,
                    cwd,
                    initial_command: command,
                    cols: Some(cols),
                    rows: Some(rows),
                };
                let mut follow = None;
                let opened = match (program, block) {
                    (Some(program), _) => {
                        let (tx, rx) = mpsc::unbounded_channel();
                        follow = Some(rx);
                        let on_state = Arc::new(move |state| {
                            let _ = tx.send(state);
                        });
                        state
                            .terminals
                            .create_action_session(req, program, &env, on_state)
                            .await
                    }
                    (None, Some(block)) => {
                        let block = PendingBlock {
                            code: block.code,
                            delivery: block.delivery,
                        };
                        state.terminals.create_block_session(req, block).await
                    }
                    (None, None) => state.terminals.create_session_with_env(req, &env).await,
                };
                match opened {
                    Ok(info) => {
                        let account = local_account_name();
                        let terminal_id = info.id.clone();
                        let live = self
                            .mark_live(state, card_id, &TerminalTarget::Local, info.id, account)
                            .await;
                        if let (Ok(_), Some(mut states)) = (&live, follow) {
                            let (cards, state) = (self.clone(), state.clone());
                            let card_id = card_id.to_string();
                            tokio::spawn(async move {
                                while let Some(action) = states.recv().await {
                                    cards.on_action_state(&state, &card_id, &terminal_id, action);
                                }
                            });
                        }
                        live
                    }
                    Err(err) => {
                        self.mark_failed(state, card_id, &err);
                        Err(TerminalCardError::Failed(err))
                    }
                }
            }
            TerminalTarget::Worker { node_id } => {
                let checked = self.validate_worker_target(state, &node_id).and_then(|found| {
                    if block.is_some() {
                        ensure_runs_blocks(&found.2)?;
                    }
                    Ok(found)
                });
                let (worker_url, worker_token, _) = match checked {
                    Ok(v) => v,
                    Err(err) => {
                        self.mark_failed(state, card_id, err.message());
                        return Err(err);
                    }
                };
                let terminal_id = format!("term-{}", Uuid::new_v4());
                let create_url = format!("{}/worker/terminals", worker_url.trim_end_matches('/'));
                let folder = block
                    .as_ref()
                    .and_then(|_| worker_block_folder(state, source_task_id.as_deref()));
                let installs = matches!(action, Some(TerminalAction::InstallTool { .. }));
                if action.is_some() {
                    self.update_card(state, card_id, |card| {
                        card.action_terminal_id = Some(terminal_id.clone());
                    });
                }
                let payload = WorkerCreateTerminalReq {
                    id: terminal_id.clone(),
                    command: command.filter(|_| !installs),
                    cols,
                    rows,
                    key_files,
                    idle_timeout_secs: (origin == TerminalCardOrigin::User)
                        .then_some(USER_TERMINAL_IDLE_SECS),
                    run_as_action: matches!(action, Some(TerminalAction::Command)),
                    install: match action {
                        Some(TerminalAction::InstallTool { install, .. }) => Some(install),
                        _ => None,
                    },
                    block: block.map(|block| WorkerTerminalBlock {
                        lang: block.lang,
                        code: block.code,
                        delivery: block.delivery,
                    }),
                    folder,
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

                if let Some(folder) = created.folder {
                    self.update_card(state, card_id, |card| card.folder = Some(folder));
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
                    // why: a command can exit before this runs, and its card still shows the output.
                    if matches!(cards[idx].state, TerminalCardStatus::Ended { .. })
                        && cards[idx].action_terminal_id.as_deref() == Some(&terminal_id)
                    {
                        return Ok(cards[idx].clone());
                    }
                    let connecting = cards[idx].state == TerminalCardStatus::Connecting;
                    if connecting || active_terminal_id(&cards[idx].state) == Some(&terminal_id) {
                        if account.is_some() {
                            cards[idx].account = account;
                        }
                        if cards[idx].action.is_some() {
                            cards[idx].action_terminal_id = Some(terminal_id.clone());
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
            settle_action(card, TerminalEndReason::Failed, None);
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
            settle_action(&mut cards[idx], TerminalEndReason::EndedByUser, None);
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

        let terminal_id =
            active_terminal_id(&removed.state).or(removed.action_terminal_id.as_deref());
        if let Some(terminal_id) = terminal_id {
            self.stop_session(state, &removed.target, terminal_id).await;
        }

        self.handovers.finish(state, card_id, None).await;

        Self::publish(state, card_id, None);

        let already_told = !removed.passed_keys.is_empty() && removed.handed_over_keys.is_empty();
        let installs = matches!(
            removed.action.as_deref(),
            Some(TerminalAction::InstallTool { .. })
        );
        let notify = !already_told && removed.block.is_none() && !installs;
        if let Some(task_id) = removed.source_task_id.clone().filter(|_| notify) {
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

        let title = validate_title(&arg_required_str(args, &["title"])?)?;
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
                NewTerminalCard {
                    target,
                    reason,
                    command,
                    source_task_id,
                    source_title,
                    expected_keys,
                    title: Some(title),
                    action: None,
                },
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
        .route("/api/terminal-cards/{id}/rename", post(rename_card))
        .route(
            "/api/terminal-cards/{id}/handover-env",
            post(handover_env_card),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

pub struct UiOnly;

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

fn checked_block(mut block: Box<BlockRun>) -> Result<Box<BlockRun>, TerminalCardError> {
    block.code =
        validate_block(&block.lang, &block.code).map_err(TerminalCardError::Invalid)?;
    if block.delivery == BlockDelivery::Run {
        block.delivery = delivery_for(&block.code);
    }
    Ok(block)
}

fn ensure_runs_blocks(view: &WorkerNodeView) -> Result<(), TerminalCardError> {
    if !view.capabilities.supports_block_run {
        return Err(TerminalCardError::Invalid(
            UPDATE_WORKER_FOR_BLOCK_ERR.to_string(),
        ));
    }
    Ok(())
}

fn task_and_project(state: &AppState, task_id: Option<&str>) -> Option<(OrchTask, Option<Project>)> {
    let task = store::get_task(&state.db, task_id?)
        .inspect_err(|e| eprintln!("[terminal-card] could not load the thread: {e}"))
        .ok()??;
    let project = task.project_id.as_deref().and_then(|id| {
        state
            .db
            .get_project(id)
            .inspect_err(|e| eprintln!("[terminal-card] could not load the project: {e}"))
            .ok()?
    });
    Some((task, project))
}

fn local_block_folder(state: &AppState, task_id: Option<&str>) -> Option<String> {
    let found = task_and_project(state, task_id);
    let candidates = found.iter().flat_map(|(task, project)| {
        let repo = project
            .as_ref()
            .map(|p| resolve_task_repo_path(p, task.repo_id.as_deref()));
        let root = project.as_ref().map(|p| p.path.as_str());
        [task.worktree_path.as_deref(), repo, root]
    });
    let folder = candidates
        .flatten()
        .map(str::trim)
        .find(|path| !path.is_empty() && Path::new(path).is_dir())
        .map(str::to_string);
    folder
        .or_else(|| dirs::home_dir().map(|p| p.to_string_lossy().to_string()))
}

fn worker_block_folder(state: &AppState, task_id: Option<&str>) -> Option<WorkerTerminalFolder> {
    let (task, project) = task_and_project(state, task_id)?;
    let project = project?;
    // why: a worker checks a thread out on its base branch when the project doesn't use worktrees.
    let branch = if project.default_use_worktree {
        task.branch
    } else {
        task.base_branch
    }?;
    Some(WorkerTerminalFolder {
        repo_slug: slugify_branch_hint(resolve_task_repo_name(&project, task.repo_id.as_deref())),
        branch,
    })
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
    use crate::models::CreateProjectReq;
    use roger_protocol::BlockOrigin;
    use crate::orchestrator::store::CreateOrchTaskParams;
    use crate::db::Database;
    use crate::runtime::acp_manager::SessionTokenInfo;
    use crate::runtime::agent_registry::AgentRegistry;
    use crate::worker::protocol::{WorkerCapabilities, WorkerNodeRecord};
    use crate::worker::server::{build_worker_router, no_extra_routes, WorkerServerConfig, WorkerServerState};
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
        let app = crate::test_app::build_app(state.clone(), Arc::new(String::new()));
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
        let app = build_worker_router(state.clone(), no_extra_routes).layer(axum::middleware::from_fn(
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
                worker_id: None,
                moved_to_hub: None,
                name: "Omarchy Test".into(),
                tailscale_url: format!("http://{addr}"),
                token_secret_key: secret_key.clone(),
                enabled: true,
                auto_sync_configs: false,
                no_project_work: false,
                routing_priority: 0,
                max_slots_override: None,
                status: WorkerNodeStatus::Online,
                capabilities: WorkerCapabilities {
                    supports_terminal: true,
                    supports_block_run: true,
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
            expected_keys: Vec::new(),
            title: None,
            action: None,
        }
    }

    fn ui_request(target: TerminalTarget, start_immediately: bool) -> CreateTerminalCardReq {
        CreateTerminalCardReq {
            target,
            title: None,
            reason: None,
            command: None,
            block: None,
            source_task_id: None,
            open_in_deck: false,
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
            expected_keys: Vec::new(),
            passed_keys: Vec::new(),
            title: None,
            origin: Default::default(),
            created_at: now.clone(),
            updated_at: now.clone(),
            block: None,
            folder: None,
            action: None,
            action_state: None,
            action_terminal_id: None,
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
            &json!({ "title": "Sign in", "reason": "Sign in to gh" }),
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
            &json!({ "title": "Sign in", "reason": "Sign in", "origin": "user" }),
        );
        assert!(matches!(out, ToolOutput::Json(_)));
        let agent = fx.state.terminal_cards.list().pop().unwrap();
        assert_eq!(agent.origin, TerminalCardOrigin::Agent);
        assert_eq!(agent.title.as_deref(), Some("Sign in"));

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
    fn a_restart_ends_a_worker_terminal_still_waiting_for_its_key() {
        let tmp = std::env::temp_dir().join(format!("roger-term-keys-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let card = |id: &str, passed: Value| {
            json!({
                "id": id,
                "target": { "kind": "worker", "node_id": "node-1" },
                "state": { "status": "live", "terminal_id": id },
                "expected_keys": ["DEMO_SESSION"],
                "passed_keys": passed,
            })
        };
        std::fs::write(
            tmp.join(CARDS_FILENAME),
            json!([card("waiting", json!([])), card("passed", json!(["DEMO_SESSION"]))]).to_string(),
        )
        .unwrap();

        let cards = TerminalCards::open(&tmp, false).list();
        assert!(matches!(
            cards[0].state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::RogerRestarted,
                ..
            }
        ));
        assert!(matches!(cards[1].state, TerminalCardStatus::Reconnecting { .. }));
        let _ = std::fs::remove_dir_all(&tmp);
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

    #[tokio::test]
    async fn a_command_that_exits_before_its_card_goes_live_keeps_its_output() {
        let fx = setup_fixture().await;
        let _worker = spawn_test_worker(&fx).await;
        let mut node = fx.state.db.get_worker_node(NODE_ID).unwrap().unwrap();
        node.capabilities.supports_tool_install = true;
        fx.state.db.delete_worker_node(NODE_ID).unwrap();
        fx.state.db.insert_worker_node(&node).unwrap();
        let target = worker_target();
        let mut req = ui_request(target.clone(), true);
        req.command = Some("echo kept-output; exit 4".to_string());
        req.open_in_deck = true;
        let created: TerminalCard = post_card(&fx, &req)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let failed = wait_for_card(&fx, &created.id, |c| {
            c.action_state == Some(ActionState::Failed { exit_code: Some(4) })
        })
        .await;
        let terminal_id = failed.action_terminal_id.unwrap();

        fx.state
            .terminal_cards
            .mark_live(&fx.state, &created.id, &target, terminal_id.clone(), None)
            .await
            .unwrap();

        wait_for_output(&fx.client, &fx.base, &terminal_id, "kept-output").await;
    }

    async fn run_for_keys(fx: &Fixture, auth: &AuthContext, command: &str) -> TerminalCard {
        let cards = &fx.state.terminal_cards;
        let opened = match cards.open_tool(
            &fx.state,
            auth,
            &json!({ "title": "Sign in", "reason": "Sign in", "command": command, "keys": ["DEMO_SESSION"] }),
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
            crate::orchestrator::vault_cards::resolve_turn_secrets(&fx.state, &task, None)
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
                &json!({ "title": "Sign in", "reason": "Sign in", "command": command, "keys": keys }),
            );
            assert!(matches!(out, ToolOutput::Error(_)), "{keys} with {command}");
        }
        assert!(fx.state.terminal_cards.list().is_empty());
    }

    fn block_request(
        target: TerminalTarget,
        code: &str,
        delivery: BlockDelivery,
        task_id: Option<&str>,
    ) -> CreateTerminalCardReq {
        CreateTerminalCardReq {
            block: Some(Box::new(BlockRun {
                code: code.into(),
                lang: "bash".into(),
                delivery,
                origin: BlockOrigin {
                    card_id: "card-1".into(),
                    document: "reply".into(),
                    block: "0".into(),
                    task_id: task_id.map(str::to_string),
                },
            })),
            ..ui_request(target, true)
        }
    }

    async fn post_card(fx: &Fixture, req: &CreateTerminalCardReq) -> reqwest::Response {
        fx.client
            .post(format!("{}/api/terminal-cards", fx.base))
            .json(req)
            .send()
            .await
            .unwrap()
    }

    async fn start_block(fx: &Fixture, req: CreateTerminalCardReq) -> TerminalCard {
        post_card(fx, &req)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    fn thread_in(fx: &Fixture, project: Option<(&str, bool)>, branch: &str) -> OrchTask {
        let project_id = project.map(|(name, default_use_worktree)| {
            let path = fx.tmp.join(name);
            std::fs::create_dir_all(&path).unwrap();
            fx.state
                .db
                .create_project(CreateProjectReq {
                    name: name.into(),
                    path: Some(path.to_string_lossy().into_owned()),
                    default_use_worktree: Some(default_use_worktree),
                    ..Default::default()
                })
                .unwrap()
                .id
        });
        store::create_task(
            &fx.state.db,
            CreateOrchTaskParams {
                title: "Run a block".into(),
                goal: "Run it".into(),
                agent_id: "claude".into(),
                model: "sonnet".into(),
                project_id,
                branch: Some(branch.into()),
                ..Default::default()
            },
        )
        .unwrap()
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }

    async fn wait_for_paste(fx: &Fixture, terminal_id: &str) {
        wait_for_output(&fx.client, &fx.base, terminal_id, "\x1b[?2004h").await;
        settle().await;
    }

    #[tokio::test]
    async fn a_multi_line_block_waits_for_enter_then_runs_intact() {
        let fx = setup_fixture().await;
        let code = "# greet\ncat <<EOF\nheredoc-$((20+3))\nEOF\nread reply\necho \"got-$reply-$((40+2))\"\n";
        let card = start_block(
            &fx,
            block_request(TerminalTarget::Local, code, BlockDelivery::Run, None),
        )
        .await;
        let block = card.block.as_ref().unwrap();
        assert_eq!(block.delivery, BlockDelivery::Paste);
        assert_eq!(block.code, code.trim_end());
        let terminal = live_terminal_id(&card);

        wait_for_paste(&fx, &terminal).await;
        assert!(!buffer_text(&fx.client, &fx.base, &terminal).await.contains("heredoc-23"));

        send_input(&fx.client, &fx.base, &terminal, "\r").await;
        wait_for_output(&fx.client, &fx.base, &terminal, "heredoc-23").await;
        send_input(&fx.client, &fx.base, &terminal, "yes\r").await;
        let output = wait_for_output(&fx.client, &fx.base, &terminal, "got-yes-42").await;
        assert!(!output.contains("command not found"), "{output}");
        fx.state.terminal_cards.end_card(&fx.state, &card.id).await.unwrap();
    }

    #[tokio::test]
    async fn a_pasted_block_does_not_run_until_enter() {
        let fx = setup_fixture().await;
        let card = start_block(
            &fx,
            block_request(
                TerminalTarget::Local,
                "echo pasted-$((6*7))",
                BlockDelivery::Paste,
                None,
            ),
        )
        .await;
        let terminal = live_terminal_id(&card);

        wait_for_paste(&fx, &terminal).await;
        assert!(!buffer_text(&fx.client, &fx.base, &terminal).await.contains("pasted-42"));

        send_input(&fx.client, &fx.base, &terminal, "\r").await;
        wait_for_output(&fx.client, &fx.base, &terminal, "pasted-42").await;
        fx.state.terminal_cards.end_card(&fx.state, &card.id).await.unwrap();
    }

    #[tokio::test]
    async fn a_short_block_runs_in_the_thread_folder_and_closing_it_tells_nobody() {
        let fx = setup_fixture().await;
        let task = thread_in(&fx, None, "roger/x");
        let worktree = fx.tmp.join("thread-worktree");
        std::fs::create_dir_all(&worktree).unwrap();
        let worktree = worktree.canonicalize().unwrap().to_string_lossy().into_owned();
        store::update_task(
            &fx.state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                worktree_path: Some(Some(worktree.clone())),
                ..Default::default()
            },
        )
        .unwrap();

        let card = start_block(
            &fx,
            block_request(
                TerminalTarget::Local,
                "echo \"ran-$((6*7)) in $(pwd -P)\"",
                BlockDelivery::Run,
                Some(&task.id),
            ),
        )
        .await;
        assert_eq!(card.block.as_ref().unwrap().delivery, BlockDelivery::Run);
        assert_eq!(card.source_task_id.as_deref(), Some(task.id.as_str()));
        assert_eq!(card.source_title.as_deref(), Some("Run a block"));
        assert_eq!(card.folder.as_deref(), Some(worktree.as_str()));
        let terminal = live_terminal_id(&card);
        wait_for_output(&fx.client, &fx.base, &terminal, &format!("ran-42 in {worktree}")).await;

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
        assert!(store::list_task_messages(&fx.state.db, &task.id)
            .unwrap()
            .iter()
            .all(|m| !m.content.contains("terminal")));
    }

    #[tokio::test]
    async fn a_thread_without_a_worktree_runs_its_block_in_the_project_folder() {
        let fx = setup_fixture().await;
        let task = thread_in(&fx, Some(("Flat", false)), "roger/x");
        let card = start_block(
            &fx,
            block_request(TerminalTarget::Local, "true", BlockDelivery::Paste, Some(&task.id)),
        )
        .await;
        assert_eq!(card.folder, Some(fx.tmp.join("Flat").to_string_lossy().into_owned()));
        fx.state.terminal_cards.end_card(&fx.state, &card.id).await.unwrap();
    }

    #[tokio::test]
    async fn restarting_a_block_card_never_runs_it() {
        let fx = setup_fixture().await;
        let card = start_block(
            &fx,
            block_request(
                TerminalTarget::Local,
                "echo again-$((6*7))",
                BlockDelivery::Run,
                None,
            ),
        )
        .await;
        wait_for_output(&fx.client, &fx.base, &live_terminal_id(&card), "again-42").await;
        fx.state.terminal_cards.end_card(&fx.state, &card.id).await.unwrap();

        let restarted = fx
            .state
            .terminal_cards
            .start_card(&fx.state, &card.id, StartTerminalCardReq::default())
            .await
            .unwrap();
        assert_eq!(restarted.block.as_ref().unwrap().delivery, BlockDelivery::Paste);
        let terminal = live_terminal_id(&restarted);
        wait_for_paste(&fx, &terminal).await;
        assert!(!buffer_text(&fx.client, &fx.base, &terminal).await.contains("again-42"));
        send_input(&fx.client, &fx.base, &terminal, "\r").await;
        wait_for_output(&fx.client, &fx.base, &terminal, "again-42").await;
        fx.state.terminal_cards.end_card(&fx.state, &card.id).await.unwrap();
    }

    #[tokio::test]
    async fn the_hub_refuses_unsafe_blocks() {
        let fx = setup_fixture().await;
        let good = block_request(TerminalTarget::Local, "echo hi", BlockDelivery::Run, None);

        for code in [
            "echo \x1b[201~rm",
            "echo \u{202e}live",
            "echo a\recho b",
            "# only a comment",
        ] {
            let req = block_request(TerminalTarget::Local, code, BlockDelivery::Run, None);
            assert_eq!(post_card(&fx, &req).await.status(), StatusCode::BAD_REQUEST, "{code:?}");
        }
        let both = CreateTerminalCardReq {
            command: Some("ls".into()),
            ..good
        };
        assert_eq!(post_card(&fx, &both).await.status(), StatusCode::BAD_REQUEST);
        assert!(fx.state.terminal_cards.list().is_empty());
    }

    #[tokio::test]
    async fn a_worker_runs_a_block_in_the_thread_folder_and_refuses_unsafe_ones() {
        let fx = setup_fixture().await;
        let worker = spawn_test_worker(&fx).await;
        let task = thread_in(&fx, Some(("TargetRepo", true)), "roger/x");
        let folder = crate::worker::git_sync::worktree_path(
            &fx.tmp.join("worker_data"),
            "targetrepo",
            "roger/x",
        )
        .unwrap();
        std::fs::create_dir_all(&folder).unwrap();

        let card = start_block(
            &fx,
            block_request(
                worker_target(),
                "echo \"far-$((6*7)) in $(pwd -P)\"",
                BlockDelivery::Run,
                Some(&task.id),
            ),
        )
        .await;
        assert_eq!(card.folder.as_deref(), folder.to_str());
        let terminal = live_terminal_id(&card);
        let real = folder.canonicalize().unwrap().to_string_lossy().into_owned();
        wait_for_output(&fx.client, &fx.base, &terminal, &format!("far-42 in {real}")).await;
        fx.state.terminal_cards.end_card(&fx.state, &card.id).await.unwrap();

        let block = |code: &str| WorkerTerminalBlock {
            lang: "bash".into(),
            code: code.into(),
            delivery: BlockDelivery::Run,
        };
        let request = |id: &str| WorkerCreateTerminalReq {
            id: id.into(),
            command: None,
            cols: 80,
            rows: 24,
            key_files: Default::default(),
            idle_timeout_secs: None,
            install: None,
            run_as_action: false,
            block: Some(block("echo hi")),
            folder: None,
        };
        let refused = [
            WorkerCreateTerminalReq {
                block: Some(block("echo \u{2066}hi")),
                ..request("bidi")
            },
            WorkerCreateTerminalReq {
                block: Some(block("echo \x1b[31m")),
                ..request("escape")
            },
            WorkerCreateTerminalReq {
                command: Some("ls".into()),
                ..request("both")
            },
            WorkerCreateTerminalReq {
                folder: Some(WorkerTerminalFolder {
                    repo_slug: "repo".into(),
                    branch: "../../etc".into(),
                }),
                ..request("traversal")
            },
        ];
        for req in refused {
            assert!(worker.state.terminals.create_session(req).await.is_err());
        }
        assert_eq!(worker.state.terminals.open_count(), 0);
    }

    #[tokio::test]
    async fn an_old_worker_is_asked_to_update_before_it_runs_a_block() {
        let fx = setup_fixture().await;
        let _worker = spawn_test_worker(&fx).await;
        let mut node = fx.state.db.get_worker_node(NODE_ID).unwrap().unwrap();
        node.capabilities.supports_block_run = false;
        fx.state.db.delete_worker_node(NODE_ID).unwrap();
        fx.state.db.insert_worker_node(&node).unwrap();

        let req = block_request(worker_target(), "echo hi", BlockDelivery::Run, None);
        let resp = post_card(&fx, &req).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["error"], UPDATE_WORKER_FOR_BLOCK_ERR);
        assert!(fx.state.terminal_cards.list().is_empty());
    }

    #[tokio::test]
    async fn a_shell_without_bracketed_paste_is_never_sent_several_lines() {
        use crate::workspace::terminal::{block_input, BlockInput};
        let send = |code: &str, delivery| {
            let block = PendingBlock {
                code: code.into(),
                delivery,
            };
            async move { block_input(&block, || Some(false)).await.unwrap() }
        };
        assert_eq!(
            send("ls", BlockDelivery::Run).await,
            BlockInput::Type(b"ls\n".to_vec())
        );
        assert_eq!(
            send("ls", BlockDelivery::Paste).await,
            BlockInput::Type(b"ls".to_vec())
        );
        assert!(matches!(
            send("ls\npwd", BlockDelivery::Paste).await,
            BlockInput::Refuse(notice) if notice.contains("Use Copy instead.")
        ));
    }

    #[tokio::test]
    async fn resolving_decision_with_terminal_option_opens_live_terminal_on_task_worker() {
        let fx = setup_fixture().await;
        let _worker = spawn_test_worker(&fx).await;

        let task = store::create_task(
            &fx.state.db,
            CreateOrchTaskParams {
                title: "Upload mapgen.pack and configure Vercel env".into(),
                goal: "Authenticate Vercel and upload".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &fx.state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                node_id: Some(Some(NODE_ID.into())),
                ..Default::default()
            },
        )
        .unwrap();

        let decision = store::create_decision(
            &fx.state.db,
            store::CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("decision".into()),
                title: "Need Vercel auth".into(),
                question: "How should we authenticate?".into(),
                summary: String::new(),
                options: vec![
                    roger_protocol::OrchDecisionOption {
                        id: "opt_vercel_term".into(),
                        label: "Run `echo vercel-login-ok` in my terminal".into(),
                        description: Some("Authenticate interactively via `echo vercel-login-ok`.".into()),
                        recommended: true,
                        terminal_command: None,
                        routing: None,
                    },
                    roger_protocol::OrchDecisionOption {
                        id: "opt_token".into(),
                        label: "Use a `VERCEL_TOKEN` / project details".into(),
                        description: Some("Share `VERCEL_TOKEN` in the environment.".into()),
                        recommended: false,
                        terminal_command: None,
                        routing: None,
                    },
                ],
                questions: Vec::new(),
            },
        )
        .unwrap();

        super::super::decisions::resolve_decision_with_attachments(
            &fx.state,
            &decision.id,
            "Run `echo vercel-login-ok` in my terminal",
            Some("opt_vercel_term"),
            None,
            false,
            Vec::new(),
            None,
            None,
            None,
        )
        .await
        .unwrap();

        let cards = fx.state.terminal_cards.list();
        assert_eq!(cards.len(), 1);
        let card = &cards[0];
        assert_eq!(card.origin, TerminalCardOrigin::Agent);
        assert_eq!(card.target, worker_target());
        assert_eq!(card.command.as_deref(), Some("echo vercel-login-ok"));
        assert_eq!(card.source_task_id.as_deref(), Some(task.id.as_str()));
        assert!(
            matches!(card.state, TerminalCardStatus::Live { .. }),
            "expected Live terminal card, got {:?}",
            card.state
        );

        let dedup_resp = post_card(
            &fx,
            &CreateTerminalCardReq {
                title: None,
                target: worker_target(),
                reason: Some("Run `echo vercel-login-ok` in my terminal".into()),
                command: Some("echo vercel-login-ok".into()),
                block: None,
                source_task_id: Some(task.id.clone()),
                open_in_deck: true,
                start_immediately: true,
                cols: Some(80),
                rows: Some(24),
            },
        )
        .await;
        assert_eq!(dedup_resp.status(), StatusCode::OK);
        let dedup_card: TerminalCard = dedup_resp.json().await.unwrap();
        assert_eq!(dedup_card.id, card.id);
        assert_eq!(fx.state.terminal_cards.list().len(), 1);

        fx.state
            .terminal_cards
            .end_card(&fx.state, &card.id)
            .await
            .unwrap();

        let dec2 = store::create_decision(
            &fx.state.db,
            store::CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("decision".into()),
                title: "Second decision".into(),
                question: "Pick a non-terminal option".into(),
                summary: String::new(),
                options: vec![roger_protocol::OrchDecisionOption {
                    id: "opt_token_only".into(),
                    label: "Use a `VERCEL_TOKEN` / project details".into(),
                    description: Some("Share `VERCEL_TOKEN` in the environment.".into()),
                    recommended: true,
                    terminal_command: None,
                    routing: None,
                }],
                questions: Vec::new(),
            },
        )
        .unwrap();

        super::super::decisions::resolve_decision_with_attachments(
            &fx.state,
            &dec2.id,
            "Use a `VERCEL_TOKEN` / project details",
            Some("opt_token_only"),
            None,
            false,
            Vec::new(),
            None,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(fx.state.terminal_cards.list().len(), 1);
    }
}
