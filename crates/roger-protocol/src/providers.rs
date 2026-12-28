use crate::TierChoice;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TierChoices {
    #[serde(default)]
    pub dispatch: TierChoice,
    #[serde(default)]
    pub easy: TierChoice,
    #[serde(default)]
    pub medium: TierChoice,
    #[serde(default)]
    pub hard: TierChoice,
    #[serde(default)]
    pub hardest: TierChoice,
    #[serde(default, rename = "3d_build")]
    pub build_3d: TierChoice,
    #[serde(default, rename = "3d_design")]
    pub design_3d: TierChoice,
    #[serde(default)]
    pub chat: TierChoice,
    #[serde(default)]
    pub chat_fast: TierChoice,
    #[serde(default)]
    pub define: TierChoice,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProfileDefaults {
    #[serde(default)]
    pub claude_limit: Option<TierChoices>,
    #[serde(default)]
    pub antigravity_limit: Option<TierChoices>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProviderLimitState {
    #[serde(default)]
    pub exhausted: bool,
    #[serde(default)]
    pub in_credit_usage: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub detected_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProviderLimitsStatus {
    #[serde(default)]
    pub auto_switch: bool,
    #[serde(default)]
    pub claude: ProviderLimitState,
    #[serde(default)]
    pub antigravity: ProviderLimitState,
    #[serde(default)]
    pub active_profile: String,
    #[serde(default)]
    pub all_exhausted: bool,
    #[serde(default)]
    pub effective: TierChoices,
    #[serde(default)]
    pub defaults: ProfileDefaults,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct IntegrationCheck {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub active_transport: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub binary_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct IntegrationsStatusResponse {
    #[serde(default)]
    pub antigravity: IntegrationCheck,
    #[serde(default)]
    pub claude_code: IntegrationCheck,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProviderModelOption {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProviderPermissionModeOption {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProviderModelsGroup {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub current_model_id: Option<String>,
    #[serde(default)]
    pub models: Vec<ProviderModelOption>,
    #[serde(default)]
    pub permission_modes: Vec<ProviderPermissionModeOption>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct IntegrationsModelsResponse {
    #[serde(default)]
    pub antigravity: ProviderModelsGroup,
    #[serde(default)]
    pub claude_code: ProviderModelsGroup,
    #[serde(default)]
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AntigravityQuotaBucket {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub window: String,
    #[serde(default)]
    pub remaining_fraction: f64,
    #[serde(default)]
    pub remaining_pct: f64,
    #[serde(default)]
    pub used_pct: f64,
    #[serde(default)]
    pub reset_time: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AntigravityQuotaGroup {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub buckets: Vec<AntigravityQuotaBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AntigravityUsageResponse {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub groups: Vec<AntigravityQuotaGroup>,
    #[serde(default)]
    pub fetched_at: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AgentStatusView {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub resolved_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpsertAgentReq {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AgentComponentUpdate {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AgentUpdateInfo {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub attached: bool,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub components: Vec<AgentComponentUpdate>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AgentUpdatesStatusResponse {
    #[serde(default)]
    pub agents: Vec<AgentUpdateInfo>,
    #[serde(default)]
    pub checked_at: String,
    #[serde(default)]
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AgentUpdateOutcome {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub previous_version: Option<String>,
    #[serde(default)]
    pub new_version: Option<String>,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateAgentsResponse {
    #[serde(default)]
    pub outcomes: Vec<AgentUpdateOutcome>,
    #[serde(default)]
    pub status: AgentUpdatesStatusResponse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SetupGroup {
    #[default]
    Required,
    Optional,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetupInstallAction {
    Auto { label: String },
    Link { label: String, url: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SetupTool {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub group: SetupGroup,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub install: Option<SetupInstallAction>,
    #[serde(default)]
    pub can_sign_in: bool,
    #[serde(default)]
    pub installing: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SetupEngineState {
    #[default]
    Ready,
    NotInstalled,
    NeedsSignIn,
    NeedsRuntime,
    Error,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SetupEngine {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub state: SetupEngineState,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub action_tool_id: Option<String>,
    #[serde(default)]
    pub install: Option<SetupInstallAction>,
    #[serde(default)]
    pub can_sign_in: bool,
    #[serde(default)]
    pub installing: bool,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub models: Vec<ProviderModelOption>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub orchestrator_model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SetupStatus {
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub homebrew: bool,
    #[serde(default)]
    pub tools: Vec<SetupTool>,
    #[serde(default)]
    pub engines: Vec<SetupEngine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SkillInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub argument_hint: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SkillsResponse {
    #[serde(default)]
    pub skills: Vec<SkillInfo>,
    #[serde(default)]
    pub workspace_dir: Option<String>,
}
