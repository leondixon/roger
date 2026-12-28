use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VaultCardKind {
    #[default]
    RequestSecret,
    AddToVault,
    AllowStored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VaultCardStatus {
    #[default]
    Pending,
    Stored,
    Dismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultCard {
    pub id: String,
    pub task_id: String,
    #[serde(default)]
    pub task_title: String,
    #[serde(default)]
    pub kind: VaultCardKind,
    pub key: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project_id: Option<String>,
    #[serde(default)]
    pub grant_to_project: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_len: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default)]
    pub status: VaultCardStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultCardUpdate {
    pub card_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Box<VaultCard>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultStatus {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub bws_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_project_id: Option<String>,
    #[serde(default)]
    pub local_fallback_count: usize,
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultConfigUpdateReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bws_access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_project_id: Option<String>,
}

impl fmt::Debug for VaultConfigUpdateReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultConfigUpdateReq")
            .field(
                "bws_access_token",
                &self.bws_access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("default_project_id", &self.default_project_id)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultTestResponse {
    pub ok: bool,
    #[serde(default)]
    pub project_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultProjectSummary {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultSecretMeta {
    pub id: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub backend: String,
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultSubmitCardReq {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_to_project: Option<bool>,
}

impl fmt::Debug for VaultSubmitCardReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultSubmitCardReq")
            .field("value", &"[REDACTED]")
            .field("target_project_id", &self.target_project_id)
            .field("grant_to_project", &self.grant_to_project)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VaultApproveCardReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_to_project: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VaultState {
    Ready,
    #[default]
    NotConnected,
    NotLinked,
    Unreachable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSecretSource {
    Bitwarden,
    ThisMachine,
    Missing,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ProjectSecret {
    pub key: String,
    #[serde(default)]
    pub source: ProjectSecretSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ProjectSecrets {
    pub project_id: String,
    #[serde(default)]
    pub vault: VaultState,
    #[serde(default)]
    pub secrets: Vec<ProjectSecret>,
    #[serde(default)]
    pub available: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct PutProjectSecretReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default)]
    pub replace: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitwarden_project_id: Option<String>,
}

impl fmt::Debug for PutProjectSecretReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PutProjectSecretReq")
            .field("value", &self.value.as_ref().map(|_| "[REDACTED]"))
            .field("replace", &self.replace)
            .field("bitwarden_project_id", &self.bitwarden_project_id)
            .finish()
    }
}
