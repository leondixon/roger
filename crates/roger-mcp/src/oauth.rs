//! Roger's own browser sign-in to MCP servers. One sign-in serves every agent: the relay adds
//! the token to each request, so no agent process ever holds it.

use crate::registry::{host_label, is_secure_url, same_origin};
use crate::secrets::SecretStore;
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

const PENDING_LIFETIME: Duration = Duration::from_secs(10 * 60);
const REFRESH_WITHIN_SECS: u64 = 60;
const STALE_LINK: &str = "This sign-in link is no longer valid. Start again from Roger.";
const REPLACED: &str = "This sign-in was replaced by a newer one.";

/// Where a sign-in is kept. A draft belongs to a setup card, stays in memory only, and moves to
/// its server when the user presses Add.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GrantSlot {
    Draft(String),
    Server(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum GrantStatus {
    None,
    /// The browser is open on the provider's page.
    Waiting,
    SignedIn,
    /// Sign-in failed, or a saved sign-in stopped working and can't be refreshed.
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct GrantEvent {
    pub slot: GrantSlot,
    pub status: GrantStatus,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub iss: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredCredentials {
    client_id: String,
    #[serde(default)]
    token_response: Option<serde_json::Value>,
    #[serde(default)]
    token_received_at: Option<u64>,
    #[serde(default)]
    issuer: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Grant {
    /// The server the sign-in was given for; it is never sent to another origin.
    url: String,
    #[serde(default)]
    client_secret: Option<String>,
    credentials: StoredCredentials,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

impl Grant {
    fn tokens(&self) -> Option<Tokens> {
        let response = self.credentials.token_response.as_ref()?;
        serde_json::from_value(response.clone()).ok()
    }
}

#[derive(Clone, Deserialize)]
struct ProtectedResourceMetadata {
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Option<Vec<String>>,
}

#[derive(Clone, Deserialize)]
struct AuthServerMetadata {
    #[serde(default)]
    issuer: Option<String>,
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    registration_endpoint: Option<String>,
    #[serde(default)]
    scopes_supported: Option<Vec<String>>,
    #[serde(default)]
    code_challenge_methods_supported: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ClientRegistration {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
}

enum RefreshError {
    Rejected,
    Transient,
}

struct Pending {
    slot: GrantSlot,
    attempt: u64,
    url: String,
    client_id: String,
    client_secret: Option<String>,
    token_endpoint: String,
    issuer: Option<String>,
    code_verifier: String,
}

#[derive(Default)]
struct Slot {
    /// Held while a slot's stored sign-in is read, refreshed or written.
    lock: tokio::sync::Mutex<()>,
    /// Bumped on every new token, so callers that waited on a refresh reuse its result.
    generation: AtomicU64,
    /// Bumped by `begin` and `forget`, so a slow callback can't undo either.
    attempt: AtomicU64,
}

#[derive(Default)]
struct State {
    /// Only `Waiting` and `Failed`; signed in or not is read from the stored sign-in.
    status: HashMap<GrantSlot, GrantStatus>,
    pending: HashMap<String, Pending>,
    drafts: HashMap<String, Grant>,
    slots: HashMap<GrantSlot, Arc<Slot>>,
}

#[derive(Clone)]
pub struct McpOAuth {
    events: broadcast::Sender<GrantEvent>,
    secrets: SecretStore,
    redirect_uri: String,
    http: reqwest::Client,
    state: Arc<Mutex<State>>,
}

pub fn grant_secret_name(server_id: &str) -> String {
    format!("mcp/{server_id}/oauth")
}

/// Deletes a saved sign-in that was given for a different origin than `url`.
pub fn drop_stale_grant(
    secrets: &SecretStore,
    server_id: &str,
    url: &str,
) -> Result<(), String> {
    let name = grant_secret_name(server_id);
    let Some(json) = secrets.get(&name)? else {
        return Ok(());
    };
    let stale =
        serde_json::from_str::<Grant>(&json).map_or(true, |grant| !same_origin(&grant.url, url));
    if stale {
        secrets.remove(&name)?;
    }
    Ok(())
}

impl McpOAuth {
    pub fn new(secrets: SecretStore, port: u16) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_default();
        Self {
            events: broadcast::channel(64).0,
            secrets,
            redirect_uri: format!("http://127.0.0.1:{port}/oauth/mcp/callback"),
            http,
            state: Arc::default(),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<GrantEvent> {
        self.events.subscribe()
    }

    /// Discovers `url`'s authorization server, registers Roger with it, and returns the page to
    /// open in the browser.
    pub async fn begin(&self, slot: GrantSlot, url: &str) -> Result<String, String> {
        if !is_secure_url(url) || url.contains("${") {
            return Err("Sign-in needs an https address".into());
        }
        let host = host_label(url);
        let attempt = self.supersede(&slot);
        let (auth_url, state_key, pending) = match self.authorize(&slot, attempt, url, &host).await {
            Ok(started) => started,
            Err(e) => {
                self.stop_waiting(&slot).await;
                return Err(e);
            }
        };

        {
            let mut state = self.state();
            if Self::slot_in(&mut state, &slot)
                .attempt
                .load(Ordering::SeqCst)
                != attempt
            {
                return Err(REPLACED.into());
            }
            state.pending.insert(state_key.clone(), pending);
            self.publish(&mut state, &slot, GrantStatus::Waiting);
        }

        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(PENDING_LIFETIME).await;
            this.expire(&state_key);
        });
        Ok(auth_url)
    }

    async fn authorize(
        &self,
        slot: &GrantSlot,
        attempt: u64,
        url: &str,
        host: &str,
    ) -> Result<(String, String, Pending), String> {
        let unreachable = || format!("Roger couldn't read {host}'s sign-in details.");
        let unregistrable = || {
            format!(
                "{host} only accepts apps registered with it in advance, which Roger doesn't support yet. Use an API key instead."
            )
        };

        let (metadata, resource_scopes) = self
            .discover(url)
            .await
            .map_err(|_| unreachable())?;
        let Some(registration_endpoint) = metadata.registration_endpoint.as_deref() else {
            return Err(unregistrable());
        };
        if let Some(methods) = &metadata.code_challenge_methods_supported {
            if !methods.iter().any(|m| m == "S256") {
                return Err(format!(
                    "{host} doesn't support the secure sign-in Roger needs."
                ));
            }
        }
        let scopes = resource_scopes
            .or(metadata.scopes_supported.clone())
            .unwrap_or_default();

        let mut reg_body = serde_json::json!({
            "client_name": "Roger",
            "redirect_uris": [&self.redirect_uri],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "client_secret_post",
        });
        if !scopes.is_empty() {
            reg_body["scope"] = serde_json::Value::String(scopes.join(" "));
        }
        let reg_resp = self
            .http
            .post(registration_endpoint)
            .json(&reg_body)
            .send()
            .await
            .map_err(|_| unreachable())?;
        if !reg_resp.status().is_success() {
            return Err(unregistrable());
        }
        let client: ClientRegistration = reg_resp.json().await.map_err(|_| unregistrable())?;

        let code_verifier = random_urlsafe(32)
            .map_err(|_| format!("Roger couldn't start a sign-in to {host}."))?;
        let digest = ring::digest::digest(&ring::digest::SHA256, code_verifier.as_bytes());
        let code_challenge =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.as_ref());
        let state_key = random_urlsafe(24)
            .map_err(|_| format!("Roger couldn't start a sign-in to {host}."))?;

        let mut auth_url = reqwest::Url::parse(&metadata.authorization_endpoint)
            .map_err(|_| format!("{host} returned an unusable sign-in page"))?;
        {
            let mut pairs = auth_url.query_pairs_mut();
            pairs.append_pair("response_type", "code");
            pairs.append_pair("client_id", &client.client_id);
            pairs.append_pair("redirect_uri", &self.redirect_uri);
            pairs.append_pair("state", &state_key);
            pairs.append_pair("code_challenge", &code_challenge);
            pairs.append_pair("code_challenge_method", "S256");
            if !scopes.is_empty() {
                pairs.append_pair("scope", &scopes.join(" "));
            }
        }

        let pending = Pending {
            slot: slot.clone(),
            attempt,
            url: url.to_string(),
            client_id: client.client_id,
            client_secret: client.client_secret,
            token_endpoint: metadata.token_endpoint,
            issuer: metadata.issuer,
            code_verifier,
        };
        Ok((auth_url.to_string(), state_key, pending))
    }

    async fn discover(&self, url: &str) -> Result<(AuthServerMetadata, Option<Vec<String>>), ()> {
        let parsed = reqwest::Url::parse(url).map_err(|_| ())?;
        let origin = url_origin(&parsed).ok_or(())?;
        let path = parsed.path().trim_end_matches('/');

        let mut prm_urls = Vec::new();
        if !path.is_empty() {
            prm_urls.push(format!("{origin}/.well-known/oauth-protected-resource{path}"));
        }
        prm_urls.push(format!("{origin}/.well-known/oauth-protected-resource"));

        let mut auth_base = origin.clone();
        let mut resource_scopes = None;
        for candidate in prm_urls {
            if let Ok(resp) = self.http.get(&candidate).send().await {
                if resp.status().is_success() {
                    if let Ok(prm) = resp.json::<ProtectedResourceMetadata>().await {
                        if let Some(first) = prm.authorization_servers.into_iter().next() {
                            auth_base = first;
                        }
                        resource_scopes = prm.scopes_supported;
                        break;
                    }
                }
            }
        }

        let as_parsed = reqwest::Url::parse(&auth_base).map_err(|_| ())?;
        let as_origin = url_origin(&as_parsed).ok_or(())?;
        let as_path = as_parsed.path().trim_end_matches('/');
        let as_urls = if as_path.is_empty() {
            vec![
                format!("{as_origin}/.well-known/oauth-authorization-server"),
                format!("{as_origin}/.well-known/openid-configuration"),
            ]
        } else {
            vec![
                format!("{as_origin}/.well-known/oauth-authorization-server{as_path}"),
                format!("{as_origin}/.well-known/openid-configuration{as_path}"),
                format!("{as_origin}{as_path}/.well-known/openid-configuration"),
            ]
        };

        for candidate in as_urls {
            if let Ok(resp) = self.http.get(&candidate).send().await {
                if resp.status().is_success() {
                    if let Ok(meta) = resp.json::<AuthServerMetadata>().await {
                        return Ok((meta, resource_scopes));
                    }
                }
            }
        }
        Err(())
    }

    /// Handles the browser's return. `state` is single use and names the slot.
    pub async fn finish(&self, query: CallbackQuery) -> Result<GrantSlot, String> {
        let pending = query
            .state
            .as_deref()
            .and_then(|key| self.state().pending.remove(key))
            .ok_or(STALE_LINK)?;
        let slot = pending.slot.clone();
        let attempt = pending.attempt;
        match self.complete(pending, query).await {
            Ok(()) => Ok(slot),
            Err(message) => {
                let mut state = self.state();
                if Self::slot_in(&mut state, &slot)
                    .attempt
                    .load(Ordering::SeqCst)
                    == attempt
                {
                    self.publish(
                        &mut state,
                        &slot,
                        GrantStatus::Failed {
                            message: message.clone(),
                        },
                    );
                }
                Err(message)
            }
        }
    }

    async fn complete(&self, pending: Pending, query: CallbackQuery) -> Result<(), String> {
        let host = host_label(&pending.url);
        let failed = || format!("{host} didn't complete the sign-in. Try again.");
        if let Some(error) = query.error {
            return Err(if error == "access_denied" {
                format!("The sign-in to {host} was cancelled.")
            } else {
                failed()
            });
        }
        let code = query.code.filter(|c| !c.is_empty()).ok_or_else(failed)?;
        if let (Some(iss), Some(expected)) = (query.iss.as_deref(), pending.issuer.as_deref()) {
            if iss != expected {
                return Err(failed());
            }
        }
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("code_verifier", pending.code_verifier.as_str()),
            ("client_id", pending.client_id.as_str()),
        ];
        if let Some(secret) = pending.client_secret.as_deref() {
            form.push(("client_secret", secret));
        }
        let resp = self
            .http
            .post(&pending.token_endpoint)
            .form(&form)
            .send()
            .await
            .map_err(|_| failed())?;
        if !resp.status().is_success() {
            return Err(failed());
        }
        let token_response: serde_json::Value = resp.json().await.map_err(|_| failed())?;
        if token_response.get("access_token").and_then(|v| v.as_str()).is_none() {
            return Err(failed());
        }
        let credentials = StoredCredentials {
            client_id: pending.client_id,
            token_response: Some(token_response),
            token_received_at: Some(now_secs()),
            issuer: pending.issuer,
        };

        let entry = self.slot(&pending.slot);
        let _guard = entry.lock.lock().await;
        if entry.attempt.load(Ordering::SeqCst) != pending.attempt {
            return Err(REPLACED.into());
        }
        let grant = Grant {
            url: pending.url,
            client_secret: pending.client_secret,
            credentials,
        };
        self.save(&pending.slot, grant).await?;
        entry.generation.fetch_add(1, Ordering::SeqCst);
        self.publish(&mut self.state(), &pending.slot, GrantStatus::SignedIn);
        Ok(())
    }

    pub async fn status(&self, slot: &GrantSlot) -> GrantStatus {
        if let Some(status) = self.state().status.get(slot) {
            return status.clone();
        }
        match self.load(slot).await {
            Ok(Some(grant)) if grant.credentials.token_response.is_some() => GrantStatus::SignedIn,
            Ok(_) => GrantStatus::None,
            Err(message) => GrantStatus::Failed { message },
        }
    }

    /// A usable token for `url`, refreshed when close to expiry or when `force_refresh` is set.
    /// `None` when there is no sign-in for that URL's origin.
    pub async fn access_token(
        &self,
        slot: &GrantSlot,
        url: &str,
        force_refresh: bool,
    ) -> Result<Option<String>, String> {
        let entry = self.slot(slot);
        let seen = entry.generation.load(Ordering::SeqCst);
        let _guard = entry.lock.lock().await;
        let Some(mut grant) = self.load(slot).await? else {
            return Ok(None);
        };
        if !same_origin(&grant.url, url) {
            return Ok(None);
        }
        let Some(tokens) = grant.tokens() else {
            return Ok(None);
        };
        let remaining = tokens
            .expires_in
            .zip(grant.credentials.token_received_at)
            .map(|(lifetime, received)| {
                lifetime.saturating_sub(now_secs().saturating_sub(received))
            });
        let refreshed_while_waiting = entry.generation.load(Ordering::SeqCst) != seen;
        let due = !refreshed_while_waiting
            && (force_refresh || remaining.is_some_and(|secs| secs <= REFRESH_WITHIN_SECS));
        if !due {
            return Ok(Some(tokens.access_token));
        }

        let host = host_label(&grant.url);
        let ended = GrantStatus::Failed {
            message: format!("Your sign-in to {host} has ended. Sign in again."),
        };
        let still_valid = !force_refresh && remaining != Some(0);
        let Some(refresh_token) = tokens.refresh_token.as_deref() else {
            if still_valid {
                return Ok(Some(tokens.access_token));
            }
            self.publish(&mut self.state(), slot, ended);
            return Ok(None);
        };

        match self.refresh(&grant, refresh_token).await {
            Ok(credentials) => {
                grant.credentials = credentials;
                let fresh = grant.tokens().map(|t| t.access_token);
                self.save(slot, grant).await?;
                entry.generation.fetch_add(1, Ordering::SeqCst);
                let mut state = self.state();
                if matches!(state.status.get(slot), Some(GrantStatus::Failed { .. })) {
                    self.publish(&mut state, slot, GrantStatus::SignedIn);
                }
                Ok(fresh)
            }
            Err(RefreshError::Rejected) => {
                self.delete(slot).await?;
                self.publish(&mut self.state(), slot, ended);
                Ok(None)
            }
            Err(RefreshError::Transient) if still_valid => Ok(Some(tokens.access_token)),
            Err(RefreshError::Transient) => Err(format!(
                "Roger couldn't reach {host} to renew your sign-in."
            )),
        }
    }

    async fn refresh(
        &self,
        grant: &Grant,
        refresh_token: &str,
    ) -> Result<StoredCredentials, RefreshError> {
        let (metadata, _) = self
            .discover(&grant.url)
            .await
            .map_err(|_| RefreshError::Transient)?;
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", grant.credentials.client_id.as_str()),
        ];
        if let Some(secret) = grant.client_secret.as_deref() {
            form.push(("client_secret", secret));
        }
        let resp = self
            .http
            .post(&metadata.token_endpoint)
            .form(&form)
            .send()
            .await
            .map_err(|_| RefreshError::Transient)?;
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(RefreshError::Rejected);
        }
        if status == reqwest::StatusCode::BAD_REQUEST {
            let err_code = resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string));
            if matches!(
                err_code.as_deref(),
                Some("invalid_grant" | "invalid_client" | "unauthorized_client")
            ) {
                return Err(RefreshError::Rejected);
            }
            return Err(RefreshError::Transient);
        }
        if !status.is_success() {
            return Err(RefreshError::Transient);
        }
        let mut token_response: serde_json::Value =
            resp.json().await.map_err(|_| RefreshError::Transient)?;
        if token_response.get("access_token").and_then(|v| v.as_str()).is_none() {
            return Err(RefreshError::Transient);
        }
        if let Some(obj) = token_response.as_object_mut() {
            if !obj.contains_key("refresh_token") {
                obj.insert(
                    "refresh_token".into(),
                    serde_json::Value::String(refresh_token.to_string()),
                );
            }
        }
        Ok(StoredCredentials {
            client_id: grant.credentials.client_id.clone(),
            token_response: Some(token_response),
            token_received_at: Some(now_secs()),
            issuer: metadata.issuer.or_else(|| grant.credentials.issuer.clone()),
        })
    }

    /// Marks a sign-in as no longer working, unless the user is already signing in again.
    pub fn report_sign_in_needed(&self, slot: &GrantSlot, message: String) {
        let mut state = self.state();
        if state.status.get(slot) != Some(&GrantStatus::Waiting) {
            self.publish(&mut state, slot, GrantStatus::Failed { message });
        }
    }

    pub async fn signed_in_host(&self, slot: &GrantSlot) -> Option<String> {
        self.load(slot)
            .await
            .ok()
            .flatten()
            .map(|g| host_label(&g.url))
    }

    /// Moves a draft's sign-in to the saved server.
    pub async fn promote(&self, setup_id: &str, server_id: &str) -> Result<(), String> {
        let draft = GrantSlot::Draft(setup_id.to_string());
        let server = GrantSlot::Server(server_id.to_string());
        let grant = self
            .state()
            .drafts
            .get(setup_id)
            .cloned()
            .ok_or("There is no sign-in to save. Sign in again.")?;
        let entry = self.slot(&server);
        let _guard = entry.lock.lock().await;
        self.save(&server, grant).await?;
        entry.generation.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state();
        state.drafts.remove(setup_id);
        self.publish(&mut state, &draft, GrantStatus::None);
        self.publish(&mut state, &server, GrantStatus::SignedIn);
        Ok(())
    }

    pub async fn forget(&self, slot: &GrantSlot) -> Result<(), String> {
        self.supersede(slot);
        let entry = self.slot(slot);
        let _guard = entry.lock.lock().await;
        self.delete(slot).await?;
        self.publish(&mut self.state(), slot, GrantStatus::None);
        Ok(())
    }

    fn expire(&self, state_key: &str) {
        let mut state = self.state();
        if let Some(pending) = state.pending.remove(state_key) {
            let message = "The sign-in link expired.".to_string();
            self.publish(&mut state, &pending.slot, GrantStatus::Failed { message });
        }
    }

    /// Cancels any sign-in still open for `slot` and returns the new attempt number.
    fn supersede(&self, slot: &GrantSlot) -> u64 {
        let mut state = self.state();
        state.pending.retain(|_, pending| &pending.slot != slot);
        Self::slot_in(&mut state, slot)
            .attempt
            .fetch_add(1, Ordering::SeqCst)
            + 1
    }

    async fn stop_waiting(&self, slot: &GrantSlot) {
        if self.state().status.get(slot) != Some(&GrantStatus::Waiting) {
            return;
        }
        self.state().status.remove(slot);
        let status = self.status(slot).await;
        self.publish(&mut self.state(), slot, status);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn slot(&self, slot: &GrantSlot) -> Arc<Slot> {
        Self::slot_in(&mut self.state(), slot)
    }

    fn slot_in(state: &mut State, slot: &GrantSlot) -> Arc<Slot> {
        state.slots.entry(slot.clone()).or_default().clone()
    }

    fn publish(&self, state: &mut State, slot: &GrantSlot, status: GrantStatus) {
        match &status {
            GrantStatus::Waiting | GrantStatus::Failed { .. } => {
                state.status.insert(slot.clone(), status.clone());
            }
            GrantStatus::None | GrantStatus::SignedIn => {
                state.status.remove(slot);
            }
        }
        // Nobody listening is fine.
        let _ = self.events.send(GrantEvent {
            slot: slot.clone(),
            status,
        });
    }

    async fn load(&self, slot: &GrantSlot) -> Result<Option<Grant>, String> {
        match slot {
            GrantSlot::Draft(id) => Ok(self.state().drafts.get(id).cloned()),
            GrantSlot::Server(id) => {
                let secrets = self.secrets.clone();
                let name = grant_secret_name(id);
                let json = blocking(move || secrets.get(&name)).await?;
                json.map(|json| {
                    serde_json::from_str(&json)
                        .map_err(|_| "The saved sign-in can't be read. Sign in again.".to_string())
                })
                .transpose()
            }
        }
    }

    async fn save(&self, slot: &GrantSlot, grant: Grant) -> Result<(), String> {
        match slot {
            GrantSlot::Draft(id) => {
                self.state().drafts.insert(id.clone(), grant);
                Ok(())
            }
            GrantSlot::Server(id) => {
                let secrets = self.secrets.clone();
                let name = grant_secret_name(id);
                let json = serde_json::to_string(&grant).map_err(|e| e.to_string())?;
                blocking(move || secrets.set(&name, &json)).await
            }
        }
    }

    async fn delete(&self, slot: &GrantSlot) -> Result<(), String> {
        match slot {
            GrantSlot::Draft(id) => {
                self.state().drafts.remove(id);
                Ok(())
            }
            GrantSlot::Server(id) => {
                let secrets = self.secrets.clone();
                let name = grant_secret_name(id);
                blocking(move || secrets.remove(&name)).await
            }
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("secret store task failed: {e}"))?
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_urlsafe(len: usize) -> Result<String, ()> {
    let mut bytes = vec![0u8; len];
    SystemRandom::new().fill(&mut bytes).map_err(|_| ())?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

fn url_origin(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str()?;
    let origin = match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    };
    Some(origin)
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    //! An MCP server and its authorization server, in one local process.

    use axum::extract::State;
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{any, get, post};
    use axum::{Form, Json, Router};
    use base64::Engine;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub struct ProviderState {
        /// Number of the access token last issued.
        pub issued: u32,
        pub refreshes: u32,
        /// The S256 challenge of the sign-in under way.
        pub challenge: String,
        pub token_status: Option<StatusCode>,
        pub reject_refresh: bool,
        pub reject_every_token: bool,
        pub lifetime: Option<u64>,
    }

    #[derive(Clone)]
    pub struct Provider {
        pub base: String,
        pub state: Arc<Mutex<ProviderState>>,
    }

    impl Provider {
        pub async fn spawn() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("fake provider");
            let provider = Self {
                base: format!("http://{}", listener.local_addr().expect("fake provider")),
                state: Arc::default(),
            };
            let app = Router::new()
                .route("/mcp", any(mcp))
                .route(
                    "/.well-known/oauth-protected-resource/mcp",
                    get(resource_metadata),
                )
                .route(
                    "/.well-known/oauth-authorization-server",
                    get(server_metadata),
                )
                .route("/register", post(register))
                .route("/token", post(token))
                .with_state(provider.clone());
            tokio::spawn(async move { axum::serve(listener, app).await });
            provider
        }

        pub fn url(&self) -> String {
            format!("{}/mcp", self.base)
        }

        /// Plays the browser's part up to the redirect back: returns the `state` parameter.
        pub fn approve(&self, auth_url: &str) -> String {
            let url = reqwest::Url::parse(auth_url).expect("fake provider");
            let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(query["code_challenge_method"], "S256");
            assert!(query["redirect_uri"].ends_with("/oauth/mcp/callback"));
            self.state.lock().expect("fake provider").challenge = query["code_challenge"].clone();
            query["state"].clone()
        }
    }

    async fn mcp(State(provider): State<Provider>, headers: HeaderMap) -> Response {
        let state = provider.state.lock().expect("fake provider");
        let expected = format!("Bearer access-{}", state.issued);
        let sent = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        if state.reject_every_token || sent != Some(expected.as_str()) {
            let challenge = format!(
                "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"",
                provider.base
            );
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, challenge)],
            )
                .into_response();
        }
        Json(json!({ "jsonrpc": "2.0", "id": 1, "result": { "token": sent } })).into_response()
    }

    async fn resource_metadata(State(provider): State<Provider>) -> Response {
        Json(json!({
            "resource": provider.url(),
            "authorization_servers": [provider.base]
        }))
        .into_response()
    }

    async fn server_metadata(State(provider): State<Provider>) -> Response {
        let base = &provider.base;
        Json(json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/authorize"),
            "token_endpoint": format!("{base}/token"),
            "registration_endpoint": format!("{base}/register"),
            "response_types_supported": ["code"],
            "code_challenge_methods_supported": ["S256"]
        }))
        .into_response()
    }

    async fn register(Json(body): Json<serde_json::Value>) -> Response {
        assert_eq!(body["client_name"], "Roger");
        (
            StatusCode::CREATED,
            Json(json!({
                "client_id": "roger-client",
                "client_secret": "registered-secret",
                "redirect_uris": body["redirect_uris"]
            })),
        )
            .into_response()
    }

    async fn token(
        State(provider): State<Provider>,
        headers: HeaderMap,
        Form(form): Form<HashMap<String, String>>,
    ) -> Response {
        assert!(
            headers.contains_key(header::AUTHORIZATION) || form.contains_key("client_secret"),
            "the registered client secret is sent"
        );
        // Lets concurrent refreshes overlap.
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let mut state = provider.state.lock().expect("fake provider");
        if let Some(status) = state.token_status {
            return status.into_response();
        }
        match form["grant_type"].as_str() {
            "authorization_code" => {
                let digest =
                    ring::digest::digest(&ring::digest::SHA256, form["code_verifier"].as_bytes());
                let challenge =
                    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.as_ref());
                assert_eq!(challenge, state.challenge);
                assert_eq!(form["code"], "good-code");
            }
            "refresh_token" => {
                if state.reject_refresh {
                    let error = Json(json!({ "error": "invalid_grant" }));
                    return (StatusCode::BAD_REQUEST, error).into_response();
                }
                assert_eq!(form["refresh_token"], format!("refresh-{}", state.issued));
                state.refreshes += 1;
            }
            other => panic!("unexpected grant type {other}"),
        }
        state.issued += 1;
        Json(json!({
            "access_token": format!("access-{}", state.issued),
            "refresh_token": format!("refresh-{}", state.issued),
            "token_type": "bearer",
            "expires_in": state.lifetime.unwrap_or(3600)
        }))
        .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Provider;
    use super::*;
    use axum::http::StatusCode;

    fn secrets() -> SecretStore {
        SecretStore::open(
            &std::env::temp_dir().join(format!("roger-oauth-{}", uuid::Uuid::new_v4())),
        )
    }

    fn callback(state: &str) -> CallbackQuery {
        CallbackQuery {
            code: Some("good-code".into()),
            state: Some(state.into()),
            iss: None,
            error: None,
        }
    }

    async fn sign_in(oauth: &McpOAuth, provider: &Provider, slot: &GrantSlot) {
        let auth_url = oauth.begin(slot.clone(), &provider.url()).await.unwrap();
        let state = provider.approve(&auth_url);
        assert_eq!(oauth.finish(callback(&state)).await.unwrap(), *slot);
    }

    fn drain(events: &mut broadcast::Receiver<GrantEvent>) -> Vec<GrantStatus> {
        std::iter::from_fn(|| events.try_recv().ok())
            .map(|e| e.status)
            .collect()
    }

    #[tokio::test]
    async fn signs_in_refreshes_once_for_concurrent_callers_and_survives_a_restart() {
        let provider = Provider::spawn().await;
        let url = provider.url();
        let store = secrets();
        let oauth = McpOAuth::new(store.clone(), 47821);
        let mut events = oauth.subscribe();
        let slot = GrantSlot::Server("api".into());
        assert_eq!(oauth.status(&slot).await, GrantStatus::None);
        assert_eq!(oauth.access_token(&slot, &url, false).await, Ok(None));

        let auth_url = oauth.begin(slot.clone(), &url).await.unwrap();
        assert_eq!(oauth.status(&slot).await, GrantStatus::Waiting);
        let state = provider.approve(&auth_url);
        oauth.finish(callback(&state)).await.unwrap();
        assert_eq!(
            drain(&mut events),
            [GrantStatus::Waiting, GrantStatus::SignedIn]
        );
        assert_eq!(
            oauth.finish(callback(&state)).await,
            Err(STALE_LINK.to_string()),
            "state is single use"
        );
        assert_eq!(oauth.status(&slot).await, GrantStatus::SignedIn);
        assert_eq!(
            oauth.signed_in_host(&slot).await.as_deref(),
            Some("127.0.0.1")
        );

        let token = |force| oauth.access_token(&slot, &url, force);
        assert_eq!(token(false).await, Ok(Some("access-1".into())));
        assert_eq!(token(true).await, Ok(Some("access-2".into())));
        let (a, b) = tokio::join!(token(true), token(true));
        assert_eq!(a, Ok(Some("access-3".into())));
        assert_eq!(b, Ok(Some("access-3".into())));
        assert_eq!(provider.state.lock().unwrap().refreshes, 2);

        assert_eq!(
            oauth
                .access_token(&slot, "http://127.0.0.1:1/mcp", false)
                .await,
            Ok(None),
            "another origin gets no token"
        );

        let restarted = McpOAuth::new(store.clone(), 47821);
        assert_eq!(restarted.status(&slot).await, GrantStatus::SignedIn);
        assert_eq!(
            restarted.access_token(&slot, &url, true).await,
            Ok(Some("access-4".into()))
        );

        restarted.forget(&slot).await.unwrap();
        assert_eq!(restarted.status(&slot).await, GrantStatus::None);
        assert_eq!(store.get("mcp/api/oauth").unwrap(), None);
    }

    #[tokio::test]
    async fn refreshes_near_expiry_keeps_the_grant_through_outages_and_drops_it_when_rejected() {
        let provider = Provider::spawn().await;
        let url = provider.url();
        let store = secrets();
        let oauth = McpOAuth::new(store.clone(), 47821);
        let slot = GrantSlot::Server("api".into());
        provider.state.lock().unwrap().lifetime = Some(30);
        sign_in(&oauth, &provider, &slot).await;
        assert_eq!(
            oauth.access_token(&slot, &url, false).await,
            Ok(Some("access-2".into())),
            "under 60 seconds left"
        );

        provider.state.lock().unwrap().token_status = Some(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            oauth.access_token(&slot, &url, false).await,
            Ok(Some("access-2".into()))
        );
        assert!(oauth.access_token(&slot, &url, true).await.is_err());
        assert!(store.get("mcp/api/oauth").unwrap().is_some());

        {
            let mut state = provider.state.lock().unwrap();
            state.token_status = None;
            state.reject_refresh = true;
        }
        let mut events = oauth.subscribe();
        assert_eq!(oauth.access_token(&slot, &url, true).await, Ok(None));
        let ended = GrantStatus::Failed {
            message: "Your sign-in to 127.0.0.1 has ended. Sign in again.".into(),
        };
        assert_eq!(drain(&mut events), std::slice::from_ref(&ended));
        assert_eq!(oauth.status(&slot).await, ended);
        assert_eq!(store.get("mcp/api/oauth").unwrap(), None);
    }

    #[tokio::test]
    async fn a_draft_stays_in_memory_until_it_is_promoted() {
        let provider = Provider::spawn().await;
        let store = secrets();
        let oauth = McpOAuth::new(store.clone(), 47821);
        let draft = GrantSlot::Draft("setup-1".into());
        sign_in(&oauth, &provider, &draft).await;
        assert_eq!(oauth.status(&draft).await, GrantStatus::SignedIn);
        assert_eq!(store.get("mcp/api/oauth").unwrap(), None);

        oauth.promote("setup-1", "api").await.unwrap();
        let server = GrantSlot::Server("api".into());
        assert_eq!(oauth.status(&draft).await, GrantStatus::None);
        assert_eq!(oauth.status(&server).await, GrantStatus::SignedIn);
        assert!(store.get("mcp/api/oauth").unwrap().is_some());
        assert!(oauth.promote("setup-1", "api").await.is_err());

        drop_stale_grant(&store, "api", &provider.url()).unwrap();
        assert!(store.get("mcp/api/oauth").unwrap().is_some());
        drop_stale_grant(&store, "api", "https://elsewhere.example/mcp").unwrap();
        assert_eq!(store.get("mcp/api/oauth").unwrap(), None);
    }

    #[tokio::test]
    async fn cancelled_expired_and_replaced_attempts_fail_in_plain_words() {
        let provider = Provider::spawn().await;
        let oauth = McpOAuth::new(secrets(), 47821);
        let slot = GrantSlot::Draft("setup-1".into());

        let first = provider.approve(&oauth.begin(slot.clone(), &provider.url()).await.unwrap());
        let second = provider.approve(&oauth.begin(slot.clone(), &provider.url()).await.unwrap());
        assert!(oauth.finish(callback(&first)).await.is_err());
        assert_eq!(oauth.status(&slot).await, GrantStatus::Waiting);

        let mut cancelled = callback(&second);
        cancelled.code = None;
        cancelled.error = Some("access_denied".into());
        let message = "The sign-in to 127.0.0.1 was cancelled.".to_string();
        assert_eq!(oauth.finish(cancelled).await, Err(message.clone()));
        assert_eq!(oauth.status(&slot).await, GrantStatus::Failed { message });

        let third = provider.approve(&oauth.begin(slot.clone(), &provider.url()).await.unwrap());
        oauth.expire(&third);
        assert_eq!(
            oauth.status(&slot).await,
            GrantStatus::Failed {
                message: "The sign-in link expired.".into()
            }
        );
        assert!(oauth.finish(callback(&third)).await.is_err());

        assert!(oauth
            .begin(slot, "http://mcp.example.com/mcp")
            .await
            .is_err());
    }
}
