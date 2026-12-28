pub mod bws;
pub mod drops;

use crate::mcp::secrets::SecretStore;
use crate::vault::bws::BwsClient;
use crate::vault::drops::DropFileStore;
use roger_protocol::{
    VaultConfigUpdateReq, VaultProjectSummary, VaultSecretMeta, VaultStatus, VaultTestResponse,
};
use roger_runtime::acp_transport::is_forbidden_injected_env_key;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const BWS_ACCESS_TOKEN_KEY: &str = "vault/bws_access_token";
pub const BWS_DEFAULT_PROJECT_KEY: &str = "vault/bws_default_project_id";
pub const LOCAL_SECRET_PREFIX: &str = "vault/local/";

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
        }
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
        let key = validate_vault_key(raw_key)?;
        if value.is_empty() {
            return Err("Secret value cannot be empty".to_string());
        }

        if let Some(token) = self.access_token()? {
            let project_id = self
                .resolve_project_id(target_project_id)
                .ok_or_else(|| {
                    "Bitwarden project ID is required when BWS access token is configured"
                        .to_string()
                })?;
            let meta = self
                .bws
                .upsert_secret(&token, &key, value, &project_id, note)
                .await?;
            return Ok(StoredSecretOutcome {
                key: meta.key,
                backend: "bitwarden".to_string(),
                project_id: meta.project_id,
            });
        }

        self.secrets
            .set(&format!("{LOCAL_SECRET_PREFIX}{key}"), value)?;
        Ok(StoredSecretOutcome {
            key,
            backend: "local_secret_store".to_string(),
            project_id: None,
        })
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
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err("Secret key name must be 1..=128 characters".to_string());
    }
    let bytes = trimmed.as_bytes();
    let valid_first = bytes[0].is_ascii_uppercase() || bytes[0] == b'_';
    let valid_rest = bytes[1..]
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_');
    if !valid_first || !valid_rest {
        return Err(format!(
            "Invalid secret key '{trimmed}': expected uppercase env var name like GEMINI_API_KEY"
        ));
    }
    if is_forbidden_injected_env_key(trimmed) {
        return Err(format!(
            "Secret key '{trimmed}' is reserved and cannot be injected"
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests;
