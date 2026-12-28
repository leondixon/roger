use roger_protocol::{VaultProjectSummary, VaultSecretMeta};
use serde::Deserialize;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const BWS_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct BwsClient {
    bin_override: Option<PathBuf>,
    pub(super) timeout: Duration,
}

#[derive(Debug, Deserialize)]
struct RawBwsProject {
    id: String,
    name: String,
}

#[derive(Deserialize)]
pub struct BwsSecretRecord {
    pub id: String,
    pub key: String,
    pub value: String,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

impl std::fmt::Debug for BwsSecretRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BwsSecretRecord")
            .field("id", &self.id)
            .field("key", &self.key)
            .field("value", &"[REDACTED]")
            .field("project_id", &self.project_id)
            .finish()
    }
}

impl Default for BwsClient {
    fn default() -> Self {
        Self::new(None)
    }
}

impl BwsClient {
    pub fn new(bin_override: Option<PathBuf>) -> Self {
        Self {
            bin_override,
            timeout: BWS_TIMEOUT,
        }
    }

    pub fn resolve_bin(&self) -> PathBuf {
        if let Some(path) = &self.bin_override {
            return path.clone();
        }
        if let Ok(env_bin) = std::env::var("ROGER_BWS_BIN") {
            let trimmed = env_bin.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        PathBuf::from("bws")
    }

    pub fn is_available(&self) -> bool {
        let bin = self.resolve_bin();
        if bin.is_absolute() || bin.components().count() > 1 {
            return bin.is_file();
        }
        let Some(path_var) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&path_var).any(|dir| dir.join(&bin).is_file())
    }

    async fn run_json(
        &self,
        token: &str,
        args: &[&str],
        redact_values: &[&str],
    ) -> Result<String, String> {
        let bin = self.resolve_bin();
        let mut cmd = Command::new(&bin);
        cmd.args(args)
            .arg("--output")
            .arg("json")
            .env("BWS_ACCESS_TOKEN", token)
            .env_remove("BW_SESSION")
            .env_remove("ROGER_AUTH_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let finished = tokio::time::timeout(self.timeout, cmd.output())
            .await
            .map_err(|_| format!("bws timed out after {:?}", self.timeout))?;
        let output = finished.map_err(|err| {
            let msg = format!("Failed to invoke bws ({}): {err}", bin.display());
            sanitize_error(&msg, token, redact_values)
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            let raw = if detail.is_empty() {
                format!("bws exited with status {}", output.status)
            } else {
                format!("bws error: {detail}")
            };
            return Err(sanitize_error(&raw, token, redact_values));
        }

        String::from_utf8(output.stdout)
            .map_err(|err| sanitize_error(&format!("bws returned invalid UTF-8: {err}"), token, redact_values))
    }

    pub async fn list_projects(&self, token: &str) -> Result<Vec<VaultProjectSummary>, String> {
        let raw = self.run_json(token, &["project", "list"], &[]).await?;
        let parsed: Vec<RawBwsProject> = serde_json::from_str(&raw)
            .map_err(|err| sanitize_error(&format!("Failed to parse bws projects: {err}"), token, &[]))?;
        Ok(parsed
            .into_iter()
            .map(|p| VaultProjectSummary {
                id: p.id,
                name: p.name,
            })
            .collect())
    }

    pub async fn list_secrets(
        &self,
        token: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<BwsSecretRecord>, String> {
        let mut args = vec!["secret", "list"];
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            args.push(pid);
        }
        let raw = self.run_json(token, &args, &[]).await?;
        serde_json::from_str(&raw).map_err(|err| parse_error("secrets", &err))
    }

    pub async fn upsert_secret(
        &self,
        token: &str,
        key: &str,
        value: &str,
        project_id: &str,
        note: Option<&str>,
    ) -> Result<VaultSecretMeta, String> {
        let existing = self
            .list_secrets(token, Some(project_id))
            .await?
            .into_iter()
            .find(|s| s.key == key);

        let raw = if let Some(record) = existing {
            let mut args = vec!["secret", "edit", record.id.as_str(), "--value", value];
            if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("--note");
                args.push(n);
            }
            self.run_json(token, &args, &[value]).await?
        } else {
            let mut args = vec!["secret", "create", key, value, project_id];
            if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("--note");
                args.push(n);
            }
            self.run_json(token, &args, &[value]).await?
        };

        let created: BwsSecretRecord =
            serde_json::from_str(&raw).map_err(|err| parse_error("upsert response", &err))?;
        Ok(VaultSecretMeta {
            id: created.id,
            key: created.key,
            project_id: created.project_id.or_else(|| Some(project_id.to_string())),
            backend: "bitwarden".to_string(),
        })
    }
}

// why: serde quotes the offending input in its message, which here can be a secret value.
fn parse_error(what: &str, err: &serde_json::Error) -> String {
    format!(
        "Failed to parse bws {what} at line {}, column {}",
        err.line(),
        err.column()
    )
}

pub fn sanitize_error(raw: &str, token: &str, secrets: &[&str]) -> String {
    let mut sanitized = raw.to_string();
    if !token.is_empty() {
        sanitized = sanitized.replace(token, "[REDACTED]");
    }
    for secret in secrets {
        if !secret.is_empty() {
            sanitized = sanitized.replace(secret, "[REDACTED]");
        }
    }
    sanitized
}
