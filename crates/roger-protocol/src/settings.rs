use crate::common::default_true;
use crate::routing::WorkTypeIndexOverrides;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NodeRoutingMode {
    #[default]
    Balanced,
    PreferWorkers,
    LocalFirst,
}

impl NodeRoutingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::PreferWorkers => "prefer_workers",
            Self::LocalFirst => "local_first",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TierChoice {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TierFallbackProfile {
    #[serde(default)]
    pub dispatch: Option<TierChoice>,
    #[serde(default)]
    pub easy: Option<TierChoice>,
    #[serde(default)]
    pub medium: Option<TierChoice>,
    #[serde(default)]
    pub hard: Option<TierChoice>,
    #[serde(default)]
    pub hardest: Option<TierChoice>,
    #[serde(default, rename = "3d_build")]
    pub build_3d: Option<TierChoice>,
    #[serde(default, rename = "3d_design")]
    pub design_3d: Option<TierChoice>,
    #[serde(default)]
    pub chat: Option<TierChoice>,
    #[serde(default)]
    pub chat_fast: Option<TierChoice>,
    #[serde(default)]
    pub define: Option<TierChoice>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ModelPreset {
    pub id: String,
    #[serde(default)]
    pub name: String,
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
pub struct AppSettings {
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub send_with_cmd_enter: bool,
    #[serde(default)]
    pub execution_mode: String,
    #[serde(default)]
    pub antigravity_cli_path: String,
    #[serde(default)]
    pub antigravity_model: String,
    #[serde(default)]
    pub antigravity_agent: String,
    #[serde(default)]
    pub antigravity_minimal_customizations: bool,
    #[serde(default)]
    pub antigravity_working_dir: String,
    #[serde(default)]
    pub antigravity_permission_mode: String,
    #[serde(default)]
    pub claude_cli_path: String,
    #[serde(default)]
    pub claude_model: String,
    #[serde(default)]
    pub claude_permission_mode: String,
    #[serde(default)]
    pub acp_permission_mode: String,
    #[serde(default)]
    pub claude_minimal_mode: bool,
    #[serde(default)]
    pub linear_api_key: String,
    #[serde(default)]
    pub slack_bot_token: String,
    #[serde(default)]
    pub slack_user_token: String,
    #[serde(default)]
    pub orchestration_dispatch_agent: String,
    #[serde(default)]
    pub orchestration_dispatch_model: String,
    #[serde(default)]
    pub orchestration_easy_agent: String,
    #[serde(default)]
    pub orchestration_easy_model: String,
    #[serde(default)]
    pub orchestration_medium_agent: String,
    #[serde(default)]
    pub orchestration_medium_model: String,
    #[serde(default)]
    pub orchestration_hard_agent: String,
    #[serde(default)]
    pub orchestration_hard_model: String,
    #[serde(default)]
    pub orchestration_hardest_agent: String,
    #[serde(default)]
    pub orchestration_hardest_model: String,
    #[serde(default)]
    pub orchestration_3d_build_agent: String,
    #[serde(default)]
    pub orchestration_3d_build_model: String,
    #[serde(default)]
    pub orchestration_3d_design_agent: String,
    #[serde(default)]
    pub orchestration_3d_design_model: String,
    #[serde(default)]
    pub orchestration_chat_agent: String,
    #[serde(default)]
    pub orchestration_chat_model: String,
    #[serde(default)]
    pub orchestration_chat_fast_agent: String,
    #[serde(default)]
    pub orchestration_chat_fast_model: String,
    #[serde(default)]
    pub orchestration_define_agent: String,
    #[serde(default)]
    pub orchestration_define_model: String,
    #[serde(default)]
    pub work_type_index_overrides: WorkTypeIndexOverrides,
    #[serde(default)]
    pub orchestrator_canvas_mode: String,
    #[serde(default = "default_true")]
    pub auto_resume_threads: bool,
    #[serde(default = "default_true")]
    pub auto_generate_plan_explainer_video: bool,
    #[serde(default)]
    pub onboarding_completed_at: String,
    #[serde(default = "default_true")]
    pub dev_auto_fix_errors: bool,
    #[serde(default = "default_true")]
    pub auto_switch_on_provider_limit: bool,
    #[serde(default)]
    pub fallback_on_claude_limit: TierFallbackProfile,
    #[serde(default)]
    pub fallback_on_antigravity_limit: TierFallbackProfile,
    #[serde(default)]
    pub model_presets: Vec<ModelPreset>,
    #[serde(default = "default_true")]
    pub compute_caps_enabled: bool,
    #[serde(default = "default_true")]
    pub compute_auto_pause_enabled: bool,
    #[serde(default)]
    pub compute_max_cpu_pct: u8,
    #[serde(default)]
    pub compute_max_gpu_pct: u8,
    #[serde(default)]
    pub compute_max_ram_pct: u8,
    #[serde(default)]
    pub compute_max_heavy_commands: u32,
    #[serde(default)]
    pub compute_sleep_idle_minutes: u32,
    #[serde(default)]
    pub compute_max_concurrent_tasks: u32,
    #[serde(default)]
    pub compute_queue_paused: bool,
    #[serde(default)]
    pub performance_strip_style: String,
    #[serde(default)]
    pub ticket_manager_autopilot: bool,
    #[serde(default)]
    pub ticket_manager_move_to_started: bool,
    #[serde(default)]
    pub node_routing_mode: NodeRoutingMode,
    #[serde(default)]
    pub node_routing_instructions: String,
    #[serde(default)]
    pub node_routing_excluded_nodes: Vec<String>,
    #[serde(default)]
    pub local_no_project_work: bool,
    #[serde(default)]
    pub projects_root: String,
}

impl AppSettings {
    /// Returns a copy with integration credentials stripped for safe snapshot export.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if !copy.linear_api_key.is_empty() {
            copy.linear_api_key = "[REDACTED]".to_string();
        }
        if !copy.slack_bot_token.is_empty() {
            copy.slack_bot_token = "[REDACTED]".to_string();
        }
        if !copy.slack_user_token.is_empty() {
            copy.slack_user_token = "[REDACTED]".to_string();
        }
        copy
    }
}
