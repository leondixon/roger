use crate::state::{AppState, AuthContext};
use crate::orchestrator::runner;
use crate::orchestrator::store::{self, UpdateOrchTaskParams};
use crate::orchestrator::types::{
    compact_single_line, OrchEvent, OrchTask, OrchTaskStatus,
};
use crate::mcp::secrets::write_private;
use crate::mcp::server::protocol::{arg_bool, arg_required_str, arg_str, ToolOutput};
use crate::models::Project;
use crate::runtime::acp_manager::is_orchestrator_session;
use crate::vault::{validate_vault_key, StoredSecretOutcome};
use crate::worker::protocol::is_encrypted_or_local_worker_url;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use roger_protocol::{
    VaultApproveCardReq, VaultCard, VaultCardKind, VaultCardStatus, VaultCardUpdate,
    VaultSubmitCardReq,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

const CARDS_FILENAME: &str = "vault_cards.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultCardError {
    NotFound(String),
    Invalid(String),
    Conflict(String),
    Failed(String),
}

impl VaultCardError {
    pub fn message(&self) -> &str {
        match self {
            Self::NotFound(m) | Self::Invalid(m) | Self::Conflict(m) | Self::Failed(m) => m,
        }
    }

    fn gone() -> Self {
        Self::NotFound("That vault card is no longer available.".into())
    }
}

impl IntoResponse for VaultCardError {
    fn into_response(self) -> Response {
        let status = match self {
            VaultCardError::NotFound(_) => StatusCode::NOT_FOUND,
            VaultCardError::Invalid(_) => StatusCode::BAD_REQUEST,
            VaultCardError::Conflict(_) => StatusCode::CONFLICT,
            VaultCardError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(json!({ "error": self.message() }))).into_response()
    }
}

#[derive(Clone)]
pub struct VaultCardStore {
    path: Arc<PathBuf>,
    cards: Arc<Mutex<Vec<VaultCard>>>,
    resolving: Arc<tokio::sync::Mutex<()>>,
}

impl VaultCardStore {
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join(CARDS_FILENAME);
        let cards = load_cards(&path);
        Self {
            path: Arc::new(path),
            cards: Arc::new(Mutex::new(cards)),
            resolving: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<VaultCard>> {
        self.cards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn persist(&self, cards: &[VaultCard]) -> Result<(), VaultCardError> {
        let bytes = serde_json::to_vec_pretty(cards)
            .map_err(|e| VaultCardError::Failed(format!("Serialize vault cards: {e}")))?;
        write_private(&self.path, &bytes)
            .map_err(|e| VaultCardError::Failed(format!("Failed to persist vault cards: {e}")))
    }

    fn publish(state: &AppState, card_id: &str, card: Option<VaultCard>) {
        state.orchestrator.publish_event(
            state,
            OrchEvent::VaultCardUpdated {
                update: VaultCardUpdate {
                    card_id: card_id.to_string(),
                    card: card.map(Box::new),
                },
            },
        );
    }

    pub fn list_pending(&self) -> Vec<VaultCard> {
        self.lock()
            .iter()
            .filter(|c| c.status == VaultCardStatus::Pending)
            .cloned()
            .collect()
    }

    pub async fn tool_request_secret(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> ToolOutput {
        match self.request_secret_inner(state, auth, args).await {
            Ok(val) => ToolOutput::ok_json(&val),
            Err(err) => ToolOutput::err(err),
        }
    }

    async fn request_secret_inner(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> Result<Value, String> {
        let raw_key = arg_required_str(args, &["key"])?;
        let key = validate_vault_key(&raw_key)?;
        let task_id = resolve_caller_task_id(state, auth, args)?;
        let task = store::get_task(&state.db, &task_id)?
            .ok_or_else(|| format!("Task '{task_id}' not found"))?;

        let reason = arg_str(args, "reason").unwrap_or_default();
        let explicit_project_id = arg_str(args, "target_project_id");
        let grant_to_project = arg_bool(args, "grant_to_project").unwrap_or(false);
        let note = arg_str(args, "note");
        let replace = arg_bool(args, "replace").unwrap_or(false);
        let stored = !replace && key_is_stored(state, &task, &key).await;
        if stored && key_is_allowed(state, &task, &key) {
            return Ok(json!({
                "key": key,
                "status": "available",
                "hint": "Already in the vault and allowed here, so no card was opened. It is set as an environment variable from this thread's next turn if it is not set now. If the value is wrong or expired, call again with replace: true.",
            }));
        }
        let kind = if stored {
            VaultCardKind::AllowStored
        } else {
            VaultCardKind::RequestSecret
        };
        let target_project_id = resolve_target_project_id(state, &task, explicit_project_id);

        let now = Utc::now().to_rfc3339();
        let card = VaultCard {
            id: format!("vcard_{}", Uuid::new_v4().simple()),
            task_id: task.id.clone(),
            task_title: task.title.clone(),
            kind,
            key: key.clone(),
            reason,
            target_project_id,
            grant_to_project,
            note,
            drop_id: None,
            byte_len: None,
            sha256_prefix: None,
            backend: None,
            status: VaultCardStatus::Pending,
            error: None,
            created_at: now.clone(),
            updated_at: now,
        };

        {
            let mut cards = self.lock();
            cards.push(card.clone());
            self.persist(&cards)
                .map_err(|e| e.message().to_string())?;
        }

        pause_task_for_vault_card(state, &task.id).await;
        Self::publish(state, &card.id, Some(card.clone()));

        Ok(json!({
            "card_id": card.id,
            "key": card.key,
            "status": "pending",
        }))
    }

    pub async fn tool_prepare_drop(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> ToolOutput {
        match self.prepare_drop_inner(state, auth, args).await {
            Ok(val) => ToolOutput::ok_json(&val),
            Err(err) => ToolOutput::err(err),
        }
    }

    async fn prepare_drop_inner(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> Result<Value, String> {
        let task_id = resolve_caller_task_id(state, auth, args)?;
        let task = store::get_task(&state.db, &task_id)?
            .ok_or_else(|| format!("Task '{task_id}' not found"))?;

        let prepared = if let Some(node_id) = non_empty_ref(&task.node_id) {
            let drop_id = format!("vdrop_{}", Uuid::new_v4().simple());
            state
                .workers
                .vault_prepare_drop(node_id, &task_id, &drop_id)
                .await?
        } else {
            state.vault.drops().prepare_drop(&task_id, None)?
        };

        Ok(json!({
            "drop_id": prepared.drop_id,
            "path": prepared.path,
        }))
    }

    pub async fn tool_capture_drop(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> ToolOutput {
        match self.capture_drop_inner(state, auth, args).await {
            Ok(val) => ToolOutput::ok_json(&val),
            Err(err) => ToolOutput::err(err),
        }
    }

    async fn capture_drop_inner(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> Result<Value, String> {
        let task_id = resolve_caller_task_id(state, auth, args)?;
        let task = store::get_task(&state.db, &task_id)?
            .ok_or_else(|| format!("Task '{task_id}' not found"))?;

        let drop_id = arg_required_str(args, &["drop_id"])?;
        let explicit_key = arg_str(args, "key");
        let reason = arg_str(args, "reason").unwrap_or_default();
        let explicit_project_id = arg_str(args, "target_project_id");
        let grant_to_project = arg_bool(args, "grant_to_project").unwrap_or(false);
        let note = arg_str(args, "note");

        let inspected = if let Some(node_id) = non_empty_ref(&task.node_id) {
            state
                .workers
                .vault_inspect_drop(node_id, &task_id, &drop_id, explicit_key.as_deref())
                .await?
        } else {
            state
                .vault
                .drops()
                .inspect_drop(&task_id, &drop_id, explicit_key.as_deref())?
        };

        validate_vault_key(&inspected.key)?;
        let target_project_id = resolve_target_project_id(state, &task, explicit_project_id);
        let now = Utc::now().to_rfc3339();
        let card = VaultCard {
            id: format!("vcard_{}", Uuid::new_v4().simple()),
            task_id: task.id.clone(),
            task_title: task.title.clone(),
            kind: VaultCardKind::AddToVault,
            key: inspected.key.clone(),
            reason,
            target_project_id,
            grant_to_project,
            note,
            drop_id: Some(inspected.drop_id.clone()),
            byte_len: Some(inspected.byte_len),
            sha256_prefix: Some(inspected.sha256_prefix.clone()),
            backend: None,
            status: VaultCardStatus::Pending,
            error: None,
            created_at: now.clone(),
            updated_at: now,
        };

        {
            let mut cards = self.lock();
            cards.push(card.clone());
            self.persist(&cards)
                .map_err(|e| e.message().to_string())?;
        }

        pause_task_for_vault_card(state, &task.id).await;
        Self::publish(state, &card.id, Some(card.clone()));

        Ok(json!({
            "card_id": card.id,
            "key": card.key,
            "drop_id": inspected.drop_id,
            "byte_len": inspected.byte_len,
            "sha256_prefix": inspected.sha256_prefix,
            "status": "pending",
        }))
    }

    pub async fn submit_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: VaultSubmitCardReq,
    ) -> Result<VaultCard, VaultCardError> {
        let resolving = self.resolving.lock().await;
        let card = {
            let cards = self.lock();
            let card = cards
                .iter()
                .find(|c| c.id == card_id)
                .cloned()
                .ok_or_else(VaultCardError::gone)?;
            if card.status != VaultCardStatus::Pending {
                return Err(VaultCardError::Conflict(
                    "This vault card has already been handled.".into(),
                ));
            }
            if card.kind != VaultCardKind::RequestSecret {
                return Err(VaultCardError::Invalid(
                    "Only secret request cards can be submitted with a value.".into(),
                ));
            }
            card
        };

        let target_project_id = req
            .target_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| card.target_project_id.clone());
        let grant_to_project = req.grant_to_project.unwrap_or(card.grant_to_project);

        let outcome = match state
            .vault
            .store_secret(
                &card.key,
                &req.value,
                target_project_id.as_deref(),
                card.note.as_deref(),
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(err) => {
                self.record_card_error(state, card_id, &err);
                return Err(VaultCardError::Invalid(err));
            }
        };

        grant_key_to_task_and_project(state, &card.task_id, &outcome.key, grant_to_project);
        forget_local_copy(state, &card.task_id, &outcome);

        let updated = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(VaultCardError::gone)?;
            cards[idx].status = VaultCardStatus::Stored;
            cards[idx].backend = Some(outcome.backend.clone());
            cards[idx].target_project_id = outcome.project_id.clone().or(target_project_id);
            cards[idx].grant_to_project = grant_to_project;
            cards[idx].error = None;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            cards[idx].clone()
        };
        drop(resolving);

        Self::publish(state, card_id, None);
        let _ = state.acp_manager.evict_chat_sessions(&card.task_id).await;

        let resume_prompt = format!(
            "Secret stored in vault (key: {}, backend: {}, env_injected: true). Continue using the injected environment variable.",
            outcome.key, outcome.backend
        );
        let _ = runner::continue_task_turn(
            state.clone(),
            card.task_id.clone(),
            resume_prompt,
            Vec::new(),
        )
        .await;

        Ok(updated)
    }

    pub async fn approve_card(
        &self,
        state: &AppState,
        card_id: &str,
        req: VaultApproveCardReq,
    ) -> Result<VaultCard, VaultCardError> {
        // why: reading a drop leaves it in place, so a second approve must wait and see Stored.
        let resolving = self.resolving.lock().await;
        let card = {
            let cards = self.lock();
            let card = cards
                .iter()
                .find(|c| c.id == card_id)
                .cloned()
                .ok_or_else(VaultCardError::gone)?;
            if card.status != VaultCardStatus::Pending {
                return Err(VaultCardError::Conflict(
                    "This vault card has already been handled.".into(),
                ));
            }
            if card.kind == VaultCardKind::RequestSecret {
                return Err(VaultCardError::Invalid(
                    "This card needs a value before it can be saved.".into(),
                ));
            }
            card
        };

        if card.kind == VaultCardKind::AllowStored {
            let allowed = self.allow_stored(state, &card, &req).await?;
            drop(resolving);
            Self::publish(state, card_id, None);
            let _ = state.acp_manager.evict_chat_sessions(&card.task_id).await;
            let resume_prompt = format!(
                "The user allowed {} from the vault. Continue using the injected environment variable.",
                card.key
            );
            let _ = runner::continue_task_turn(
                state.clone(),
                card.task_id.clone(),
                resume_prompt,
                Vec::new(),
            )
            .await;
            return Ok(allowed);
        }

        let drop_id = card
            .drop_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| VaultCardError::Invalid("Vault card has no drop_id.".into()))?;

        let task = store::get_task(&state.db, &card.task_id)
            .map_err(VaultCardError::Failed)?;
        let node_id = task
            .as_ref()
            .and_then(|t| non_empty_ref(&t.node_id))
            .map(str::to_string);

        let read = match node_id.as_deref() {
            Some(nid) => match require_secret_safe_worker(state, nid) {
                Ok(()) => {
                    state
                        .workers
                        .vault_read_drop(nid, &card.task_id, drop_id, Some(&card.key))
                        .await
                }
                Err(err) => Err(err),
            },
            None => state
                .vault
                .drops()
                .read_drop(&card.task_id, drop_id, Some(&card.key)),
        };
        let contents = read.map_err(|err| {
            self.record_card_error(state, card_id, &err);
            VaultCardError::Invalid(err)
        })?;

        let target_project_id = req
            .target_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| card.target_project_id.clone());
        let grant_to_project = req.grant_to_project.unwrap_or(card.grant_to_project);

        let outcome = match state
            .vault
            .store_secret(
                &contents.key,
                &contents.value,
                target_project_id.as_deref(),
                card.note.as_deref(),
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(err) => {
                self.record_card_error(state, card_id, &err);
                return Err(VaultCardError::Invalid(err));
            }
        };
        shred_card_drop(state, &card.task_id, drop_id).await;

        grant_key_to_task_and_project(state, &card.task_id, &outcome.key, grant_to_project);
        forget_local_copy(state, &card.task_id, &outcome);

        let updated = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(VaultCardError::gone)?;
            cards[idx].status = VaultCardStatus::Stored;
            cards[idx].backend = Some(outcome.backend.clone());
            cards[idx].target_project_id = outcome.project_id.clone().or(target_project_id);
            cards[idx].grant_to_project = grant_to_project;
            cards[idx].error = None;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            self.persist(&cards)?;
            cards[idx].clone()
        };
        drop(resolving);

        Self::publish(state, card_id, None);
        let _ = state.acp_manager.evict_chat_sessions(&card.task_id).await;

        let resume_prompt = format!(
            "Secret stored in vault (key: {}, backend: {}, env_injected: true). Continue using the injected environment variable.",
            outcome.key, outcome.backend
        );
        let _ = runner::continue_task_turn(
            state.clone(),
            card.task_id.clone(),
            resume_prompt,
            Vec::new(),
        )
        .await;

        Ok(updated)
    }

    pub async fn dismiss_card(
        &self,
        state: &AppState,
        card_id: &str,
    ) -> Result<(), VaultCardError> {
        let resolving = self.resolving.lock().await;
        let card = {
            let mut cards = self.lock();
            let idx = cards
                .iter()
                .position(|c| c.id == card_id)
                .ok_or_else(VaultCardError::gone)?;
            if cards[idx].status != VaultCardStatus::Pending {
                return Err(VaultCardError::Conflict(
                    "This vault card has already been handled.".into(),
                ));
            }
            cards[idx].status = VaultCardStatus::Dismissed;
            cards[idx].updated_at = Utc::now().to_rfc3339();
            let snapshot = cards[idx].clone();
            self.persist(&cards)?;
            snapshot
        };
        drop(resolving);

        if card.kind == VaultCardKind::AddToVault {
            if let Some(drop_id) = card.drop_id.as_deref() {
                shred_card_drop(state, &card.task_id, drop_id).await;
            }
        }

        Self::publish(state, card_id, None);

        if let Ok(Some(task)) = store::get_task(&state.db, &card.task_id) {
            if task.status == OrchTaskStatus::NeedsDecision {
                let resume_prompt = json!({
                    "stored": false,
                    "key": card.key,
                    "reason": "dismissed_by_user",
                })
                .to_string();
                let _ = runner::continue_task_turn(
                    state.clone(),
                    card.task_id.clone(),
                    resume_prompt,
                    Vec::new(),
                )
                .await;
            }
        }

        Ok(())
    }

    async fn allow_stored(
        &self,
        state: &AppState,
        card: &VaultCard,
        req: &VaultApproveCardReq,
    ) -> Result<VaultCard, VaultCardError> {
        let bitwarden_project =
            match store::get_task(&state.db, &card.task_id).map_err(VaultCardError::Failed)? {
                Some(task) => resolve_target_project_id(state, &task, None),
                None => state.vault.default_project_id(),
            };
        if let Err(err) = state
            .vault
            .confirm_stored(&card.key, bitwarden_project.as_deref())
            .await
        {
            let message = err.to_string();
            self.record_card_error(state, &card.id, &message);
            return Err(VaultCardError::Invalid(message));
        }
        let grant_to_project = req.grant_to_project.unwrap_or(card.grant_to_project);
        grant_key_to_task_and_project(state, &card.task_id, &card.key, grant_to_project);
        let mut cards = self.lock();
        let idx = cards
            .iter()
            .position(|c| c.id == card.id)
            .ok_or_else(VaultCardError::gone)?;
        cards[idx].status = VaultCardStatus::Stored;
        cards[idx].grant_to_project = grant_to_project;
        cards[idx].error = None;
        cards[idx].updated_at = Utc::now().to_rfc3339();
        self.persist(&cards)?;
        Ok(cards[idx].clone())
    }

    pub fn dismiss_for_task(&self, state: &AppState, task_id: &str) {
        let dismissed: Vec<VaultCard> = {
            let mut cards = self.lock();
            let mut removed = Vec::new();
            let now = Utc::now().to_rfc3339();
            for card in cards.iter_mut() {
                if card.task_id == task_id && card.status == VaultCardStatus::Pending {
                    card.status = VaultCardStatus::Dismissed;
                    card.updated_at = now.clone();
                    removed.push(card.clone());
                }
            }
            if !removed.is_empty() {
                let _ = self.persist(&cards);
            }
            removed
        };

        for card in dismissed {
            if card.kind == VaultCardKind::AddToVault {
                if let Some(drop_id) = card.drop_id.clone() {
                    let st = state.clone();
                    let tid = card.task_id.clone();
                    tokio::spawn(async move {
                        shred_card_drop(&st, &tid, &drop_id).await;
                    });
                }
            }
            Self::publish(state, &card.id, None);
        }
        state.vault.drops().shred_task_drops(task_id);
        #[cfg(feature = "desktop")]
        state.terminal_cards.forget_task(task_id);
    }

    fn record_card_error(&self, state: &AppState, card_id: &str, err: &str) {
        let mut cards = self.lock();
        if let Some(idx) = cards.iter().position(|c| c.id == card_id) {
            cards[idx].error = Some(err.to_string());
            cards[idx].updated_at = Utc::now().to_rfc3339();
            let _ = self.persist(&cards);
            let snapshot = cards[idx].clone();
            Self::publish(state, card_id, Some(snapshot));
        }
    }
}

fn non_empty_ref(raw: &Option<String>) -> Option<&str> {
    raw.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn resolve_caller_task_id(
    state: &AppState,
    auth: &AuthContext,
    args: &Value,
) -> Result<String, String> {
    let explicit = arg_str(args, "task_id").or_else(|| arg_str(args, "id"));
    match auth {
        AuthContext::UiClient => {
            explicit.ok_or_else(|| "Missing required string argument 'task_id'".to_string())
        }
        AuthContext::Device(_) => Err("Forbidden: paired devices cannot use vault cards".to_string()),
        AuthContext::AgentSession(info) => {
            if is_orchestrator_session(&state.db, &info.chat_id).unwrap_or(false) {
                return explicit
                    .ok_or_else(|| "Missing required string argument 'task_id'".to_string());
            }
            if !info.chat_id.starts_with("otask_") {
                return Err(
                    "Forbidden: caller session is not an orchestrator task worker".to_string(),
                );
            }
            match explicit {
                Some(tid) if tid != info.chat_id => Err(format!(
                    "Task worker '{}' cannot act on different task '{tid}'",
                    info.chat_id
                )),
                Some(tid) => Ok(tid),
                None => Ok(info.chat_id.clone()),
            }
        }
    }
}

fn resolve_target_project_id(
    state: &AppState,
    task: &OrchTask,
    explicit: Option<String>,
) -> Option<String> {
    if let Some(id) = explicit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    {
        return Some(id);
    }
    if let Some(pid) = non_empty_ref(&task.project_id) {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            if let Some(vid) = non_empty_ref(&proj.vault_project_id) {
                return Some(vid.to_string());
            }
        }
    }
    state.vault.default_project_id()
}

async fn key_is_stored(state: &AppState, task: &OrchTask, key: &str) -> bool {
    let project = resolve_target_project_id(state, task, None);
    match state.vault.list_secrets(project.as_deref()).await {
        Ok(secrets) => secrets.iter().any(|secret| secret.key == key),
        Err(err) => {
            eprintln!("[vault-cards] could not check for {key}, asking for it instead: {err}");
            false
        }
    }
}

fn key_is_allowed(state: &AppState, task: &OrchTask, key: &str) -> bool {
    let by_project = || {
        non_empty_ref(&task.project_id)
            .and_then(|id| state.db.get_project(id).ok().flatten())
            .is_some_and(|project| project.vault_secret_keys.iter().any(|k| k == key))
    };
    task.vault_secret_keys.iter().any(|k| k == key) || by_project()
}

async fn pause_task_for_vault_card(state: &AppState, task_id: &str) {
    state.orchestrator.clear_queued_merge_state(task_id).await;
    if let Ok(Some(updated)) = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            ..Default::default()
        },
    ) {
        state.orchestrator.mark_turn_handed_back(task_id).await;
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    }
}

fn grant_key_to_task_and_project(
    state: &AppState,
    task_id: &str,
    key: &str,
    grant_to_project: bool,
) {
    let _ = store::add_task_vault_secret_key(&state.db, task_id, key);
    if let Ok(Some(task)) = store::get_task(&state.db, task_id) {
        if grant_to_project {
            if let Some(pid) = non_empty_ref(&task.project_id) {
                let _ = state.db.add_project_vault_key(pid, key, None);
            }
        }
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
}

fn forget_local_copy(state: &AppState, task_id: &str, saved: &StoredSecretOutcome) {
    let Ok(Some(task)) = store::get_task(&state.db, task_id) else {
        return;
    };
    // why: a value saved outside the Bitwarden project this thread reads must not replace its copy.
    if resolve_target_project_id(state, &task, None) != saved.project_id {
        return;
    }
    state
        .vault
        .forget_local_copy(&state.db, &saved.key, task.project_id.as_deref());
}

async fn shred_card_drop(state: &AppState, task_id: &str, drop_id: &str) {
    let node_id = store::get_task(&state.db, task_id)
        .ok()
        .flatten()
        .and_then(|t| non_empty_ref(&t.node_id).map(str::to_string));
    let shredded = match node_id {
        Some(nid) => state.workers.vault_shred_drop(&nid, task_id, drop_id).await,
        None => state.vault.drops().shred_drop(task_id, drop_id),
    };
    if let Err(err) = shredded {
        eprintln!("[vault-cards] could not shred drop-file {drop_id} of task {task_id}: {err}");
    }
}

pub async fn resolve_turn_secrets(
    state: &AppState,
    task: &OrchTask,
    project: Option<&Project>,
) -> (BTreeMap<String, String>, Option<String>) {
    let keys: Vec<String> = project
        .into_iter()
        .flat_map(|p| &p.vault_secret_keys)
        .chain(&task.vault_secret_keys)
        .cloned()
        .collect();
    #[cfg(feature = "desktop")]
    let passed = state.terminal_cards.passed_env(&task.id);
    #[cfg(not(feature = "desktop"))]
    let passed = BTreeMap::new();
    let mut resolved = state
        .vault
        .resolve_env_for_keys(&keys, project.and_then(|p| p.vault_project_id.as_deref()))
        .await;
    resolved.missing.retain(|key| !passed.contains_key(key));
    // why: the user passed it to this thread just now, so it is newer than the vault's copy.
    resolved.env.extend(passed);
    if resolved.missing.is_empty() {
        return (resolved.env, None);
    }
    let mut note = format!(
        "## Missing vault secrets\nThese environment variables are NOT set for this turn: {}.",
        resolved.missing.join(", ")
    );
    if let Some(reason) = resolved.reason {
        note.push_str(&format!(
            "\nBitwarden could not be read: {}",
            compact_single_line(&reason, 200)
        ));
    }
    (resolved.env, Some(note))
}

pub(crate) fn require_secret_safe_worker(state: &AppState, node_id: &str) -> Result<(), String> {
    let node = state
        .db
        .get_worker_node(node_id)?
        .ok_or_else(|| format!("Worker '{node_id}' not found."))?;
    if is_encrypted_or_local_worker_url(&node.tailscale_url) {
        return Ok(());
    }
    Err(format!(
        "Refusing to move vault secrets to or from worker '{}' over an unencrypted non-local URL. Use https or a Tailscale address.",
        node.name
    ))
}

fn load_cards(path: &Path) -> Vec<VaultCard> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("[vault-cards] ignoring unreadable {}: {e}", path.display());
        Vec::new()
    })
}
