pub mod bws;
pub mod drops;
mod project_keys;

use roger_db::Database;
use crate::secrets::SecretStore;
use crate::vault::bws::BwsClient;
use crate::vault::drops::DropFileStore;
use roger_protocol::{
    ProjectSecretSource, VaultConfigUpdateReq, VaultProjectSummary, VaultSecretMeta, VaultStatus,
    VaultTestResponse,
};
use roger_runtime::acp_transport::{is_forbidden_injected_env_key, validate_runtime_env_name};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const BWS_ACCESS_TOKEN_KEY: &str = "vault/bws_access_token";
pub const BWS_DEFAULT_PROJECT_KEY: &str = "vault/bws_default_project_id";
pub const REUSED_LOGIN_KEY: &str = "BW_SESSION";
pub const LOCAL_SECRET_PREFIX: &str = "vault/local/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    NotConnected,
    NoProject,
    Invalid(String),
    NotFound(String),
    AlreadyStored(String),
    Duplicate(String),
    Bitwarden(String),
    Storage(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected => {
                f.write_str("Connect Bitwarden in Settings → Integrations to save secrets.")
            }
            Self::NoProject => f.write_str("Choose a Bitwarden project first."),
            Self::NotFound(key) => write!(f, "{key} is not in that Bitwarden project."),
            Self::AlreadyStored(key) => write!(f, "{key} is already in Bitwarden."),
            Self::Duplicate(key) => write!(
                f,
                "Bitwarden has more than one secret named {key} in the same project. Keep one of them in Bitwarden, then try again."
            ),
            Self::Invalid(message) | Self::Bitwarden(message) | Self::Storage(message) => {
                f.write_str(message)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSecretOutcome {
    pub key: String,
    pub backend: String,
    pub project_id: Option<String>,
}

pub struct ResolvedSecrets {
    pub env: BTreeMap<String, String>,
    pub missing: Vec<String>,
    pub reason: Option<String>,
}

#[derive(Clone)]
pub struct VaultBroker {
    secrets: SecretStore,
    bws: BwsClient,
    drops: DropFileStore,
    writes: Arc<tokio::sync::Mutex<()>>,
}

impl VaultBroker {
    pub fn open(data_dir: &Path, secrets: SecretStore) -> Self {
        Self::open_with_bws(data_dir, secrets, None)
    }

    pub fn open_with_bws(
        data_dir: &Path,
        secrets: SecretStore,
        bws_bin_override: Option<PathBuf>,
    ) -> Self {
        Self {
            secrets,
            bws: BwsClient::new(bws_bin_override),
            drops: DropFileStore::new(data_dir),
            writes: Arc::default(),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_bws_timeout(&mut self, timeout: std::time::Duration) {
        self.bws.timeout = timeout;
    }

    pub fn drops(&self) -> &DropFileStore {
        &self.drops
    }

    pub fn status(&self) -> VaultStatus {
        let configured = self.secrets.contains(BWS_ACCESS_TOKEN_KEY);
        let default_project_id = self
            .secrets
            .get(BWS_DEFAULT_PROJECT_KEY)
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let local_fallback_count = self
            .secrets
            .export_prefix(LOCAL_SECRET_PREFIX)
            .map(|m| m.len())
            .unwrap_or(0);
        VaultStatus {
            configured,
            bws_available: self.bws.is_available(),
            default_project_id,
            local_fallback_count,
        }
    }

    pub fn save_config(&self, req: VaultConfigUpdateReq) -> Result<VaultStatus, String> {
        if let Some(token) = req.bws_access_token {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                self.secrets.remove(BWS_ACCESS_TOKEN_KEY)?;
            } else {
                self.secrets.set(BWS_ACCESS_TOKEN_KEY, trimmed)?;
            }
        }
        if let Some(project_id) = req.default_project_id {
            let trimmed = project_id.trim();
            if trimmed.is_empty() {
                self.secrets.remove(BWS_DEFAULT_PROJECT_KEY)?;
            } else {
                self.secrets.set(BWS_DEFAULT_PROJECT_KEY, trimmed)?;
            }
        }
        Ok(self.status())
    }

    pub fn clear_config(&self) -> Result<VaultStatus, String> {
        self.secrets.remove(BWS_ACCESS_TOKEN_KEY)?;
        self.secrets.remove(BWS_DEFAULT_PROJECT_KEY)?;
        Ok(self.status())
    }

    pub async fn test_connection(&self) -> VaultTestResponse {
        let token = match self.access_token() {
            Ok(Some(t)) => t,
            Ok(None) => {
                return VaultTestResponse {
                    ok: false,
                    project_count: 0,
                    error: Some("Bitwarden Secrets Manager access token is not configured".into()),
                };
            }
            Err(err) => {
                return VaultTestResponse {
                    ok: false,
                    project_count: 0,
                    error: Some(err),
                };
            }
        };
        match self.bws.list_projects(&token).await {
            Ok(projects) => VaultTestResponse {
                ok: true,
                project_count: projects.len(),
                error: None,
            },
            Err(err) => VaultTestResponse {
                ok: false,
                project_count: 0,
                error: Some(err),
            },
        }
    }

    pub async fn list_projects(&self) -> Result<Vec<VaultProjectSummary>, String> {
        let Some(token) = self.access_token()? else {
            return Ok(Vec::new());
        };
        self.bws.list_projects(&token).await
    }

    pub async fn list_secrets(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<VaultSecretMeta>, String> {
        let mut out = Vec::new();
        if let Some(token) = self.access_token()? {
            let effective_project = self.resolve_project_id(project_id);
            let records = self
                .bws
                .list_secrets(&token, effective_project.as_deref())
                .await?;
            for rec in records {
                out.push(VaultSecretMeta {
                    id: rec.id,
                    key: rec.key,
                    project_id: rec.project_id,
                    backend: "bitwarden".to_string(),
                });
            }
        }
        if let Ok(local) = self.secrets.export_prefix(LOCAL_SECRET_PREFIX) {
            for full_key in local.keys() {
                if let Some(key) = full_key.strip_prefix(LOCAL_SECRET_PREFIX) {
                    if !out.iter().any(|item| item.key == key) {
                        out.push(VaultSecretMeta {
                            id: format!("local:{key}"),
                            key: key.to_string(),
                            project_id: None,
                            backend: "local_secret_store".to_string(),
                        });
                    }
                }
            }
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    pub async fn store_secret(
        &self,
        raw_key: &str,
        value: &str,
        target_project_id: Option<&str>,
        note: Option<&str>,
    ) -> Result<StoredSecretOutcome, String> {
        let project_id = self.resolve_project_id(target_project_id);
        self.save_to_bitwarden(raw_key, value, project_id.as_deref(), note, true)
            .await
            .map_err(|err| err.to_string())
    }

    async fn save_to_bitwarden(
        &self,
        raw_key: &str,
        value: &str,
        project_id: Option<&str>,
        note: Option<&str>,
        replace: bool,
    ) -> Result<StoredSecretOutcome, VaultError> {
        let key = validate_vault_key(raw_key).map_err(VaultError::Invalid)?;
        if value.is_empty() {
            return Err(VaultError::Invalid(
                "Secret value cannot be empty".to_string(),
            ));
        }
        let token = self.connected_token()?;
        let project_id = project_id.ok_or(VaultError::NoProject)?;

        // why: looking the name up and then writing it must not interleave with another save.
        let _writing = self.writes.lock().await;
        let mut existing = self
            .bws
            .list_secrets(&token, Some(project_id))
            .await
            .map_err(VaultError::Bitwarden)?
            .into_iter()
            .filter(|record| record.key == key);
        let found = existing.next();
        if existing.next().is_some() {
            return Err(VaultError::Duplicate(key));
        }
        if found.is_some() && !replace {
            return Err(VaultError::AlreadyStored(key));
        }
        let existing_id = found.as_ref().map(|record| record.id.as_str());
        let meta = self
            .bws
            .write_secret(&token, existing_id, &key, value, project_id, note)
            .await
            .map_err(VaultError::Bitwarden)?;
        Ok(StoredSecretOutcome {
            key: meta.key,
            backend: "bitwarden".to_string(),
            project_id: meta.project_id,
        })
    }

    pub async fn confirm_stored(
        &self,
        key: &str,
        project_id: Option<&str>,
    ) -> Result<ProjectSecretSource, VaultError> {
        if let Some(token) = self.access_token().map_err(VaultError::Storage)? {
            let records = self
                .bws
                .list_secrets(&token, project_id)
                .await
                .map_err(VaultError::Bitwarden)?;
            let mut holders = HashSet::new();
            for record in records.into_iter().filter(|record| record.key == key) {
                if !holders.insert(record.project_id) {
                    return Err(VaultError::Duplicate(key.to_string()));
                }
            }
            if !holders.is_empty() {
                return Ok(ProjectSecretSource::Bitwarden);
            }
        }
        if self.has_local_copy(key) {
            return Ok(ProjectSecretSource::ThisMachine);
        }
        Err(VaultError::NotFound(key.to_string()))
    }

    pub fn forget_local_copy(&self, db: &Database, key: &str, saved_for_project: Option<&str>) {
        if !self.has_local_copy(key) {
            return;
        }
        let removed = db.list_projects().and_then(|projects| {
            let used_elsewhere = projects.iter().any(|project| {
                Some(project.id.as_str()) != saved_for_project
                    && project.vault_secret_keys.iter().any(|k| k == key)
            });
            if used_elsewhere || db.threads_outside_project_hold_vault_key(saved_for_project, key)? {
                Ok(())
            } else {
                self.secrets.remove(&format!("{LOCAL_SECRET_PREFIX}{key}"))
            }
        });
        if let Err(err) = removed {
            eprintln!("[vault] {key} is in Bitwarden, but its local copy was not removed: {err}");
        }
    }

    fn has_local_copy(&self, key: &str) -> bool {
        self.secrets
            .contains(&format!("{LOCAL_SECRET_PREFIX}{key}"))
    }

    fn connected_token(&self) -> Result<String, VaultError> {
        self.access_token()
            .map_err(VaultError::Storage)?
            .ok_or(VaultError::NotConnected)
    }

    pub async fn resolve_env_for_keys(
        &self,
        keys: &[String],
        project_id: Option<&str>,
    ) -> ResolvedSecrets {
        let mut requested = Vec::new();
        for raw in keys {
            if let Ok(valid) = validate_vault_key(raw) {
                if !requested.contains(&valid) {
                    requested.push(valid);
                }
            }
        }
        let mut env = BTreeMap::new();
        let mut reason = None;
        if requested.is_empty() {
            return ResolvedSecrets {
                env,
                missing: requested,
                reason,
            };
        }

        let listed = match self.access_token() {
            Ok(Some(token)) => {
                let effective_project = self.resolve_project_id(project_id);
                self.bws
                    .list_secrets(&token, effective_project.as_deref())
                    .await
            }
            Ok(None) => Ok(Vec::new()),
            Err(err) => Err(err),
        };
        match listed {
            Ok(records) => {
                for rec in records {
                    if requested.iter().any(|k| k == &rec.key) {
                        env.insert(rec.key, rec.value);
                    }
                }
            }
            Err(err) => reason = Some(err),
        }

        for key in &requested {
            if env.contains_key(key) {
                continue;
            }
            if let Ok(Some(val)) = self.secrets.get(&format!("{LOCAL_SECRET_PREFIX}{key}")) {
                if !val.is_empty() {
                    env.insert(key.clone(), val);
                }
            }
        }

        requested.retain(|key| !env.contains_key(key));
        ResolvedSecrets {
            env,
            missing: requested,
            reason,
        }
    }

    pub fn default_project_id(&self) -> Option<String> {
        self.secrets
            .get(BWS_DEFAULT_PROJECT_KEY)
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn resolve_project_id(&self, override_id: Option<&str>) -> Option<String> {
        override_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| self.default_project_id())
    }

    fn access_token(&self) -> Result<Option<String>, String> {
        Ok(self
            .secrets
            .get(BWS_ACCESS_TOKEN_KEY)?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()))
    }
}

pub fn validate_vault_key(raw: &str) -> Result<String, String> {
    let key = validate_runtime_env_name(raw)?;
    if key == REUSED_LOGIN_KEY || is_forbidden_injected_env_key(&key) {
        return Err(match key.as_str() {
            "ANTHROPIC_API_KEY" | "ANTHROPIC_AUTH_TOKEN" => format!(
                "'{key}' cannot be kept in the vault: it could switch Claude to paid API billing."
            ),
            name if name == "LINEAR_API_KEY" || name.starts_with("SLACK_") => {
                format!("Save '{key}' in Settings → Integrations instead.")
            }
            _ => format!("Secret key '{key}' is reserved and cannot be kept in the vault"),
        });
    }
    Ok(key)
}

