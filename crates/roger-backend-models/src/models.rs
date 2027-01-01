pub use roger_protocol::{
    builtin_preset_binding, legacy_task_class_to_work_type, RoutingSlot, WorkTypeEntry,
    WorkTypeIndexOverrides,
};
use serde::{Deserialize, Serialize};

fn default_user_name() -> String {
    "Local User".to_string()
}

fn default_theme() -> String {
    "Follow system".to_string()
}

fn default_accent() -> String {
    "Indigo".to_string()
}

fn default_execution_mode() -> String {
    "Ask every time".to_string()
}

fn default_antigravity_cli_path() -> String {
    String::new()
}

fn default_antigravity_model() -> String {
    "neon".to_string()
}

fn default_antigravity_permission_mode() -> String {
    "default".to_string()
}

fn default_claude_permission_mode() -> String {
    "default".to_string()
}

fn default_acp_permission_mode() -> String {
    "default".to_string()
}

fn default_agent_id() -> String {
    "claude".to_string()
}

fn default_claude_model() -> String {
    "sonnet-high".to_string()
}

fn default_orchestration_dispatch_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_dispatch_model() -> String {
    "haiku".to_string()
}

fn default_orchestration_easy_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_easy_model() -> String {
    "sonnet-low".to_string()
}

fn default_orchestration_medium_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_medium_model() -> String {
    "sonnet-medium".to_string()
}

fn default_orchestration_hard_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_hard_model() -> String {
    "opus-medium".to_string()
}

fn default_orchestration_hardest_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_hardest_model() -> String {
    "opus-high".to_string()
}

fn default_orchestration_3d_build_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_3d_build_model() -> String {
    "opus-medium".to_string()
}

fn default_orchestration_3d_design_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_3d_design_model() -> String {
    "opus-high".to_string()
}

fn default_orchestration_chat_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_chat_model() -> String {
    "sonnet-medium".to_string()
}

fn default_orchestration_chat_fast_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_chat_fast_model() -> String {
    "sonnet-low".to_string()
}

fn default_orchestration_define_agent() -> String {
    "claude".to_string()
}

fn default_orchestration_define_model() -> String {
    "sonnet-medium".to_string()
}

fn default_project_color() -> String {
    "#1884fc".to_string()
}

pub fn normalize_claude_permission_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "acceptedits" | "accept-edits" | "accept_edits" => "acceptEdits".to_string(),
        "auto" => "auto".to_string(),
        "plan" => "plan".to_string(),
        "dontask" | "dont-ask" | "dont_ask" => "dontAsk".to_string(),
        "bypasspermissions" | "bypass" | "bypass-permissions" | "turbo" => {
            "bypassPermissions".to_string()
        }
        _ => "default".to_string(),
    }
}

pub fn normalize_antigravity_permission_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "accept-edits" | "acceptedits" | "accept_edits" => "accept-edits".to_string(),
        "auto" => "auto".to_string(),
        "plan" => "plan".to_string(),
        "bypass" | "turbo" | "dontask" | "dont_ask" | "dangerously-skip-permissions" => {
            "bypass".to_string()
        }
        _ => "default".to_string(),
    }
}

pub fn normalize_acp_permission_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "bypass" | "turbo" | "auto-approve" | "auto_approve" | "bypasspermissions" => {
            "bypass".to_string()
        }
        _ => "default".to_string(),
    }
}

impl AppSettings {
    pub fn skip_permission_prompts(&mut self) {
        self.antigravity_permission_mode = "bypass".to_string();
        self.claude_permission_mode = "bypassPermissions".to_string();
        self.acp_permission_mode = "bypass".to_string();
    }
}

fn default_orchestrator_canvas_mode() -> String {
    "orbit25".to_string()
}

fn default_auto_resume_threads() -> bool {
    true
}

pub fn normalize_orchestrator_canvas_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "network" => "network".to_string(),
        "orbit" | "classic" | "classic_orbit" => "orbit".to_string(),
        "orbit25light" => "orbit25light".to_string(),
        _ => default_orchestrator_canvas_mode(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierModelChoice {
    pub agent: String,
    pub model: String,
}

impl TierModelChoice {
    fn normalized(self) -> Option<Self> {
        let agent = self.agent.trim().to_string();
        let model = self.model.trim().to_string();
        (!agent.is_empty() && !model.is_empty()).then_some(Self { agent, model })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierFallbackProfile {
    #[serde(default)]
    pub dispatch: Option<TierModelChoice>,
    #[serde(default)]
    pub easy: Option<TierModelChoice>,
    #[serde(default)]
    pub medium: Option<TierModelChoice>,
    #[serde(default)]
    pub hard: Option<TierModelChoice>,
    #[serde(default)]
    pub hardest: Option<TierModelChoice>,
    #[serde(default, rename = "3d_build")]
    pub build_3d: Option<TierModelChoice>,
    #[serde(default, rename = "3d_design")]
    pub design_3d: Option<TierModelChoice>,
    #[serde(default)]
    pub chat: Option<TierModelChoice>,
    #[serde(default)]
    pub chat_fast: Option<TierModelChoice>,
    #[serde(default)]
    pub define: Option<TierModelChoice>,
}

impl TierFallbackProfile {
    pub fn normalized(self) -> Self {
        let clean = |choice: Option<TierModelChoice>| choice.and_then(TierModelChoice::normalized);
        Self {
            dispatch: clean(self.dispatch),
            easy: clean(self.easy),
            medium: clean(self.medium),
            hard: clean(self.hard),
            hardest: clean(self.hardest),
            build_3d: clean(self.build_3d),
            design_3d: clean(self.design_3d),
            chat: clean(self.chat),
            chat_fast: clean(self.chat_fast),
            define: clean(self.define),
        }
    }

    pub fn get(&self, slot: RoutingSlot) -> Option<&TierModelChoice> {
        match slot {
            RoutingSlot::Dispatch => self.dispatch.as_ref(),
            RoutingSlot::Easy => self.easy.as_ref(),
            RoutingSlot::Medium => self.medium.as_ref(),
            RoutingSlot::Hard => self.hard.as_ref(),
            RoutingSlot::Hardest => self.hardest.as_ref(),
            RoutingSlot::Build3d => self.build_3d.as_ref(),
            RoutingSlot::Design3d => self.design_3d.as_ref(),
            RoutingSlot::Chat => self.chat.as_ref(),
            RoutingSlot::ChatFast => self.chat_fast.as_ref(),
            RoutingSlot::Define => self.define.as_ref(),
        }
    }

    pub fn set(&mut self, slot: RoutingSlot, choice: Option<TierModelChoice>) {
        match slot {
            RoutingSlot::Dispatch => self.dispatch = choice,
            RoutingSlot::Easy => self.easy = choice,
            RoutingSlot::Medium => self.medium = choice,
            RoutingSlot::Hard => self.hard = choice,
            RoutingSlot::Hardest => self.hardest = choice,
            RoutingSlot::Build3d => self.build_3d = choice,
            RoutingSlot::Design3d => self.design_3d = choice,
            RoutingSlot::Chat => self.chat = choice,
            RoutingSlot::ChatFast => self.chat_fast = choice,
            RoutingSlot::Define => self.define = choice,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPreset {
    pub id: String,
    pub name: String,
    pub dispatch: TierModelChoice,
    pub easy: TierModelChoice,
    pub medium: TierModelChoice,
    pub hard: TierModelChoice,
    pub hardest: TierModelChoice,
    #[serde(rename = "3d_build")]
    pub build_3d: TierModelChoice,
    #[serde(rename = "3d_design")]
    pub design_3d: TierModelChoice,
    #[serde(default)]
    pub chat: TierModelChoice,
    #[serde(default)]
    pub chat_fast: TierModelChoice,
    #[serde(default)]
    pub define: TierModelChoice,
}

impl ModelPreset {
    pub fn normalized(self) -> Option<Self> {
        let id = self.id.trim().to_string();
        let name = self.name.trim().to_string();
        if id.is_empty() || name.is_empty() {
            return None;
        }
        let easy = self.easy.normalized()?;
        let hard = self.hard.normalized()?;
        let chat = self.chat.normalized().unwrap_or_else(|| hard.clone());
        let chat_fast = self.chat_fast.normalized().unwrap_or_else(|| easy.clone());
        let define = self.define.normalized().unwrap_or_else(|| {
            match chat_fast.agent.to_ascii_lowercase().as_str() {
                "agy" => TierModelChoice {
                    agent: "agy".to_string(),
                    model: "gemini-helium-high".to_string(),
                },
                "claude" | "claude-cli" => TierModelChoice {
                    agent: "claude".to_string(),
                    model: "sonnet-medium".to_string(),
                },
                _ => chat_fast.clone(),
            }
        });
        Some(Self {
            id,
            name,
            dispatch: self.dispatch.normalized()?,
            easy,
            medium: self.medium.normalized()?,
            hard,
            hardest: self.hardest.normalized()?,
            build_3d: self.build_3d.normalized()?,
            design_3d: self.design_3d.normalized()?,
            chat,
            chat_fast,
            define,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_user_name")]
    pub user_name: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default)]
    pub send_with_cmd_enter: bool,
    #[serde(default = "default_execution_mode")]
    pub execution_mode: String,
    #[serde(default = "default_antigravity_cli_path")]
    pub antigravity_cli_path: String,
    #[serde(default = "default_antigravity_model")]
    pub antigravity_model: String,
    #[serde(default)]
    pub antigravity_agent: String,
    #[serde(default)]
    pub antigravity_minimal_customizations: bool,
    #[serde(default)]
    pub antigravity_working_dir: String,
    #[serde(default = "default_antigravity_permission_mode")]
    pub antigravity_permission_mode: String,
    #[serde(default)]
    pub claude_cli_path: String,
    #[serde(default = "default_claude_model")]
    pub claude_model: String,
    #[serde(default = "default_claude_permission_mode")]
    pub claude_permission_mode: String,
    #[serde(default = "default_acp_permission_mode")]
    pub acp_permission_mode: String,
    #[serde(default)]
    pub claude_minimal_mode: bool,
    #[serde(default)]
    pub linear_api_key: String,
    #[serde(default)]
    pub slack_bot_token: String,
    #[serde(default)]
    pub slack_user_token: String,
    #[serde(default = "default_orchestration_dispatch_agent")]
    pub orchestration_dispatch_agent: String,
    #[serde(default = "default_orchestration_dispatch_model")]
    pub orchestration_dispatch_model: String,
    #[serde(default = "default_orchestration_easy_agent")]
    pub orchestration_easy_agent: String,
    #[serde(default = "default_orchestration_easy_model")]
    pub orchestration_easy_model: String,
    #[serde(default = "default_orchestration_medium_agent")]
    pub orchestration_medium_agent: String,
    #[serde(default = "default_orchestration_medium_model")]
    pub orchestration_medium_model: String,
    #[serde(default = "default_orchestration_hard_agent")]
    pub orchestration_hard_agent: String,
    #[serde(default = "default_orchestration_hard_model")]
    pub orchestration_hard_model: String,
    #[serde(default = "default_orchestration_hardest_agent")]
    pub orchestration_hardest_agent: String,
    #[serde(default = "default_orchestration_hardest_model")]
    pub orchestration_hardest_model: String,
    #[serde(default = "default_orchestration_3d_build_agent")]
    pub orchestration_3d_build_agent: String,
    #[serde(default = "default_orchestration_3d_build_model")]
    pub orchestration_3d_build_model: String,
    #[serde(default = "default_orchestration_3d_design_agent")]
    pub orchestration_3d_design_agent: String,
    #[serde(default = "default_orchestration_3d_design_model")]
    pub orchestration_3d_design_model: String,
    #[serde(default = "default_orchestration_chat_agent")]
    pub orchestration_chat_agent: String,
    #[serde(default = "default_orchestration_chat_model")]
    pub orchestration_chat_model: String,
    #[serde(default = "default_orchestration_chat_fast_agent")]
    pub orchestration_chat_fast_agent: String,
    #[serde(default = "default_orchestration_chat_fast_model")]
    pub orchestration_chat_fast_model: String,
    #[serde(default = "default_orchestration_define_agent")]
    pub orchestration_define_agent: String,
    #[serde(default = "default_orchestration_define_model")]
    pub orchestration_define_model: String,
    #[serde(default)]
    pub work_type_index_overrides: WorkTypeIndexOverrides,
    #[serde(default = "default_orchestrator_canvas_mode")]
    pub orchestrator_canvas_mode: String,
    #[serde(default = "default_auto_resume_threads")]
    pub auto_resume_threads: bool,
    #[serde(default = "default_true")]
    pub auto_generate_plan_explainer_video: bool,
    /// RFC3339 time first-run setup was finished; empty until then.
    #[serde(default)]
    pub onboarding_completed_at: String,
    /// In dev mode, app errors start a fix thread.
    #[serde(default = "default_dev_auto_fix_errors")]
    pub dev_auto_fix_errors: bool,
    #[serde(default = "default_auto_switch_on_provider_limit")]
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
    #[serde(default = "default_compute_max_cpu_pct")]
    pub compute_max_cpu_pct: u8,
    #[serde(default = "default_compute_max_gpu_pct")]
    pub compute_max_gpu_pct: u8,
    #[serde(default = "default_compute_max_ram_pct")]
    pub compute_max_ram_pct: u8,
    #[serde(default = "default_compute_max_heavy_commands")]
    pub compute_max_heavy_commands: u32,
    #[serde(default = "default_compute_sleep_idle_minutes")]
    pub compute_sleep_idle_minutes: u32,
    #[serde(default = "default_compute_max_concurrent_tasks")]
    pub compute_max_concurrent_tasks: u32,
    #[serde(default)]
    pub compute_queue_paused: bool,
    #[serde(default = "default_performance_strip_style")]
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

pub const MAX_NODE_ROUTING_INSTRUCTIONS_CHARS: usize = 4000;

pub fn normalize_node_routing_instructions(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= MAX_NODE_ROUTING_INSTRUCTIONS_CHARS {
        return trimmed.to_string();
    }
    trimmed
        .chars()
        .take(MAX_NODE_ROUTING_INSTRUCTIONS_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

pub fn normalize_node_routing_excluded_nodes(raw: &[String]) -> Vec<String> {
    let mut normalized = Vec::with_capacity(raw.len());
    for entry in raw {
        let trimmed = entry.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            continue;
        }
        let canonical = if trimmed.eq_ignore_ascii_case("local") {
            "local".to_string()
        } else {
            trimmed.to_string()
        };
        if !normalized
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&canonical))
        {
            normalized.push(canonical);
        }
    }
    normalized
}

pub fn is_node_excluded(excluded: &[String], node_id: &str) -> bool {
    let node_id = node_id.trim();
    excluded
        .iter()
        .any(|id| id.trim().eq_ignore_ascii_case(node_id))
}

pub fn excluded_node_refusal(machine_name: &str) -> String {
    format!(
        "{machine_name} is excluded, so no new work starts there. Pick another machine or include it again (right-click it in the machine menu)."
    )
}

fn default_compute_max_cpu_pct() -> u8 {
    90
}

fn default_compute_max_gpu_pct() -> u8 {
    85
}

fn default_compute_max_ram_pct() -> u8 {
    85
}

fn default_compute_max_heavy_commands() -> u32 {
    2
}

fn default_compute_sleep_idle_minutes() -> u32 {
    10
}

fn default_compute_max_concurrent_tasks() -> u32 {
    4
}

fn default_performance_strip_style() -> String {
    "chips".to_string()
}

pub fn normalize_performance_strip_style(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "compact" => "compact".to_string(),
        _ => "chips".to_string(),
    }
}

pub use roger_protocol::{ComputeSnapshot, NodeRoutingMode};

fn default_auto_switch_on_provider_limit() -> bool {
    true
}

fn default_dev_auto_fix_errors() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            user_name: default_user_name(),
            theme: default_theme(),
            accent: default_accent(),
            send_with_cmd_enter: false,
            execution_mode: default_execution_mode(),
            antigravity_cli_path: default_antigravity_cli_path(),
            antigravity_model: default_antigravity_model(),
            antigravity_agent: String::new(),
            antigravity_minimal_customizations: false,
            antigravity_working_dir: String::new(),
            antigravity_permission_mode: default_antigravity_permission_mode(),
            claude_cli_path: String::new(),
            claude_model: default_claude_model(),
            claude_permission_mode: default_claude_permission_mode(),
            acp_permission_mode: default_acp_permission_mode(),
            claude_minimal_mode: false,
            linear_api_key: String::new(),
            slack_bot_token: String::new(),
            slack_user_token: String::new(),
            orchestration_dispatch_agent: default_orchestration_dispatch_agent(),
            orchestration_dispatch_model: default_orchestration_dispatch_model(),
            orchestration_easy_agent: default_orchestration_easy_agent(),
            orchestration_easy_model: default_orchestration_easy_model(),
            orchestration_medium_agent: default_orchestration_medium_agent(),
            orchestration_medium_model: default_orchestration_medium_model(),
            orchestration_hard_agent: default_orchestration_hard_agent(),
            orchestration_hard_model: default_orchestration_hard_model(),
            orchestration_hardest_agent: default_orchestration_hardest_agent(),
            orchestration_hardest_model: default_orchestration_hardest_model(),
            orchestration_3d_build_agent: default_orchestration_3d_build_agent(),
            orchestration_3d_build_model: default_orchestration_3d_build_model(),
            orchestration_3d_design_agent: default_orchestration_3d_design_agent(),
            orchestration_3d_design_model: default_orchestration_3d_design_model(),
            orchestration_chat_agent: default_orchestration_chat_agent(),
            orchestration_chat_model: default_orchestration_chat_model(),
            orchestration_chat_fast_agent: default_orchestration_chat_fast_agent(),
            orchestration_chat_fast_model: default_orchestration_chat_fast_model(),
            orchestration_define_agent: default_orchestration_define_agent(),
            orchestration_define_model: default_orchestration_define_model(),
            work_type_index_overrides: WorkTypeIndexOverrides::default(),
            orchestrator_canvas_mode: default_orchestrator_canvas_mode(),
            auto_resume_threads: default_auto_resume_threads(),
            auto_generate_plan_explainer_video: true,
            onboarding_completed_at: String::new(),
            dev_auto_fix_errors: default_dev_auto_fix_errors(),
            auto_switch_on_provider_limit: default_auto_switch_on_provider_limit(),
            fallback_on_claude_limit: TierFallbackProfile::default(),
            fallback_on_antigravity_limit: TierFallbackProfile::default(),
            model_presets: Vec::new(),
            compute_caps_enabled: true,
            compute_auto_pause_enabled: true,
            compute_max_cpu_pct: default_compute_max_cpu_pct(),
            compute_max_gpu_pct: default_compute_max_gpu_pct(),
            compute_max_ram_pct: default_compute_max_ram_pct(),
            compute_max_concurrent_tasks: default_compute_max_concurrent_tasks(),
            compute_max_heavy_commands: default_compute_max_heavy_commands(),
            compute_sleep_idle_minutes: default_compute_sleep_idle_minutes(),
            compute_queue_paused: false,
            performance_strip_style: default_performance_strip_style(),
            ticket_manager_autopilot: false,
            ticket_manager_move_to_started: false,
            node_routing_mode: NodeRoutingMode::default(),
            node_routing_instructions: String::new(),
            node_routing_excluded_nodes: Vec::new(),
            local_no_project_work: false,
            projects_root: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PatchSettingsReq {
    pub user_name: Option<String>,
    pub theme: Option<String>,
    pub accent: Option<String>,
    pub send_with_cmd_enter: Option<bool>,
    pub execution_mode: Option<String>,
    pub antigravity_cli_path: Option<String>,
    pub antigravity_model: Option<String>,
    pub antigravity_agent: Option<String>,
    pub antigravity_minimal_customizations: Option<bool>,
    pub antigravity_working_dir: Option<String>,
    pub antigravity_permission_mode: Option<String>,
    pub claude_cli_path: Option<String>,
    pub claude_model: Option<String>,
    pub claude_permission_mode: Option<String>,
    pub acp_permission_mode: Option<String>,
    pub claude_minimal_mode: Option<bool>,
    pub linear_api_key: Option<String>,
    pub slack_bot_token: Option<String>,
    pub slack_user_token: Option<String>,
    pub orchestration_dispatch_agent: Option<String>,
    pub orchestration_dispatch_model: Option<String>,
    pub orchestration_easy_agent: Option<String>,
    pub orchestration_easy_model: Option<String>,
    pub orchestration_medium_agent: Option<String>,
    pub orchestration_medium_model: Option<String>,
    pub orchestration_hard_agent: Option<String>,
    pub orchestration_hard_model: Option<String>,
    pub orchestration_hardest_agent: Option<String>,
    pub orchestration_hardest_model: Option<String>,
    pub orchestration_3d_build_agent: Option<String>,
    pub orchestration_3d_build_model: Option<String>,
    pub orchestration_3d_design_agent: Option<String>,
    pub orchestration_3d_design_model: Option<String>,
    pub orchestration_chat_agent: Option<String>,
    pub orchestration_chat_model: Option<String>,
    pub orchestration_chat_fast_agent: Option<String>,
    pub orchestration_chat_fast_model: Option<String>,
    pub orchestration_define_agent: Option<String>,
    pub orchestration_define_model: Option<String>,
    pub work_type_index_overrides: Option<WorkTypeIndexOverrides>,
    pub orchestrator_canvas_mode: Option<String>,
    pub auto_resume_threads: Option<bool>,
    pub auto_generate_plan_explainer_video: Option<bool>,
    pub onboarding_completed_at: Option<String>,
    pub dev_auto_fix_errors: Option<bool>,
    pub auto_switch_on_provider_limit: Option<bool>,
    pub fallback_on_claude_limit: Option<TierFallbackProfile>,
    pub fallback_on_antigravity_limit: Option<TierFallbackProfile>,
    pub model_presets: Option<Vec<ModelPreset>>,
    pub compute_caps_enabled: Option<bool>,
    pub compute_auto_pause_enabled: Option<bool>,
    pub compute_max_cpu_pct: Option<u8>,
    pub compute_max_gpu_pct: Option<u8>,
    pub compute_max_ram_pct: Option<u8>,
    pub compute_max_concurrent_tasks: Option<u32>,
    #[serde(default)]
    pub compute_max_heavy_commands: Option<u32>,
    #[serde(default)]
    pub compute_sleep_idle_minutes: Option<u32>,
    pub compute_queue_paused: Option<bool>,
    pub performance_strip_style: Option<String>,
    pub ticket_manager_autopilot: Option<bool>,
    pub ticket_manager_move_to_started: Option<bool>,
    #[serde(default)]
    pub node_routing_mode: Option<NodeRoutingMode>,
    #[serde(default)]
    pub node_routing_instructions: Option<String>,
    #[serde(default)]
    pub node_routing_excluded_nodes: Option<Vec<String>>,
    #[serde(default)]
    pub local_no_project_work: Option<bool>,
    #[serde(default)]
    pub projects_root: Option<String>,
}

// ============================================================================
// Chats, Messages & Attachments
// ============================================================================

fn default_context_usage_source() -> String {
    "acp".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextWindowUsage {
    pub used: u64,
    pub size: u64,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub cached_read_tokens: Option<u64>,
    #[serde(default)]
    pub cached_write_tokens: Option<u64>,
    #[serde(default)]
    pub thought_tokens: Option<u64>,
    #[serde(default = "default_context_usage_source")]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub model: String,
    #[serde(default = "default_agent_id")]
    pub agent_id: String,
    pub project_id: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub is_orchestrator: bool,
    #[serde(default)]
    pub context_usage: Option<ContextWindowUsage>,
    pub last_message_preview: String,
    pub last_message_at: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CreateChatReq {
    pub title: Option<String>,
    pub model: Option<String>,
    pub agent_id: Option<String>,
    pub project_id: Option<String>,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateChatReq {
    pub title: Option<String>,
    pub model: Option<String>,
    pub agent_id: Option<String>,
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub filename: String,
    pub original_name: String,
    pub mime: String,
    pub size: u64,
    pub url: String,
    pub is_image: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UploadAttachmentReq {
    pub name: String,
    pub mime: String,
    pub base64: String,
}

fn default_plan_status() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanEntry {
    pub content: String,
    #[serde(default = "default_plan_status")]
    pub status: String, // "pending" | "in_progress" | "completed" | "skipped" | "failed"
    #[serde(default)]
    pub priority: Option<String>, // "high" | "medium" | "low"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
    #[serde(default)]
    pub output: Option<serde_json::Value>,
    #[serde(default)]
    pub diff: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachedContextItem {
    pub id: String,
    pub kind: String, // "linear" | "slack" | "diff" | "quote" | "side_chat" | "doc_comments" | "thread" | "custom"
    pub ref_id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub chat_id: String,
    pub role: String, // "user" | "assistant"
    pub content: String,
    pub model: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub plan: Vec<PlanEntry>,
    #[serde(default)]
    pub context_items: Vec<AttachedContextItem>,
    #[serde(default)]
    pub hidden: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SendChatMessageReq {
    #[serde(default)]
    pub content: String,
    pub model: Option<String>,
    pub agent_id: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub context_items: Vec<AttachedContextItem>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveStreamSnapshot {
    pub chat_id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub plan: Vec<PlanEntry>,
    #[serde(default)]
    pub context_usage: Option<ContextWindowUsage>,
    pub started_at_ms: i64,
}

// ============================================================================
// Projects (Local Repo Folders)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RunCommandSpec {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_rel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

pub fn sanitize_run_commands(raw: Vec<RunCommandSpec>) -> Vec<RunCommandSpec> {
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_keys = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in raw.into_iter().take(8) {
        let command: String = item.command.trim().chars().take(512).collect();
        if command.is_empty() {
            continue;
        }
        let cwd_rel = item
            .cwd_rel
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(240).collect::<String>());
        let dedup_key = (
            command.clone(),
            cwd_rel.as_deref().unwrap_or("").to_string(),
        );
        if !seen_keys.insert(dedup_key) {
            continue;
        }
        let raw_label: String = item.label.trim().chars().take(120).collect();
        let label = if raw_label.is_empty() {
            command.chars().take(48).collect()
        } else {
            raw_label
        };
        let url = item
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(|s| s.chars().take(240).collect::<String>());
        let mut id: String = item.id.trim().chars().take(64).collect();
        if id.is_empty() || !seen_ids.insert(id.clone()) {
            id = format!("run_{}", uuid::Uuid::new_v4().simple());
            seen_ids.insert(id.clone());
        }
        out.push(RunCommandSpec {
            id,
            label,
            command,
            cwd_rel,
            url,
        });
    }
    out
}

pub use roger_protocol::{
    AddWorkspaceRepoReq, CheckoutFailure, CheckoutState, GithubDiscoveryState, GithubRepoEntry,
    GithubReposResponse, SetWorkerProjectsRootReq, SetWorkerRepoPathReq, UpdateWorkspaceRepoReq,
    UpsertWorkerGithubTokenReq, WorkerGithubTokenStatus, WorkerGithubTokenView,
    WorkerGithubTokensResponse, WorkspaceRepo,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: String,
    pub color: String,
    #[serde(default)]
    pub ticket_prefix: String,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default = "default_true")]
    pub default_use_worktree: bool,
    #[serde(default = "default_true")]
    pub auto_push_on_merge: bool,
    #[serde(default = "default_true")]
    pub auto_merge_base: bool,
    #[serde(default)]
    pub linear_team_keys: Vec<String>,
    #[serde(default)]
    pub linear_project_ids: Vec<String>,
    #[serde(default)]
    pub run_commands: Vec<RunCommandSpec>,
    #[serde(default)]
    pub default_node_id: Option<String>,
    #[serde(default)]
    pub repos: Vec<WorkspaceRepo>,
    #[serde(default)]
    pub vault_secret_keys: Vec<String>,
    #[serde(default)]
    pub vault_project_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Project {
    pub fn main_repo(&self) -> Option<&WorkspaceRepo> {
        self.repos
            .iter()
            .find(|r| r.is_main)
            .or_else(|| self.repos.first())
    }

    pub fn repo_by_id(&self, repo_id: &str) -> Option<&WorkspaceRepo> {
        self.repos.iter().find(|r| r.repo_id == repo_id)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CreateProjectReq {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub github: Option<String>,
    #[serde(default = "default_project_color")]
    pub color: String,
    #[serde(default)]
    pub default_use_worktree: Option<bool>,
    #[serde(default)]
    pub auto_push_on_merge: Option<bool>,
    #[serde(default)]
    pub auto_merge_base: Option<bool>,
    #[serde(default)]
    pub linear_team_keys: Option<Vec<String>>,
    #[serde(default)]
    pub linear_project_ids: Option<Vec<String>>,
    #[serde(default)]
    pub ticket_prefix: Option<String>,
    #[serde(default)]
    pub run_commands: Option<Vec<RunCommandSpec>>,
    #[serde(default)]
    pub default_node_id: Option<String>,
    #[serde(default)]
    pub vault_secret_keys: Option<Vec<String>>,
    #[serde(default)]
    pub vault_project_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateProjectReq {
    pub name: Option<String>,
    pub description: Option<String>,
    pub path: Option<String>,
    pub color: Option<String>,
    /// Pass `Some("")` to clear `default_branch` to `None`.
    pub default_branch: Option<String>,
    pub default_use_worktree: Option<bool>,
    pub auto_push_on_merge: Option<bool>,
    #[serde(default)]
    pub auto_merge_base: Option<bool>,
    pub linear_team_keys: Option<Vec<String>>,
    pub linear_project_ids: Option<Vec<String>>,
    #[serde(default)]
    pub ticket_prefix: Option<String>,
    pub run_commands: Option<Vec<RunCommandSpec>>,
    #[serde(default)]
    pub default_node_id: Option<String>,
    #[serde(default)]
    pub vault_secret_keys: Option<Vec<String>>,
    #[serde(default)]
    pub vault_project_id: Option<String>,
}

// ============================================================================
// Search
// ============================================================================

// ============================================================================
// Integrations DTOs (used by integrations.rs)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationCheck {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub active_transport: String,
    pub version: Option<String>,
    pub detail: String,
    pub binary_path: Option<String>,
    #[serde(skip)]
    pub problem: Option<roger_protocol::AgentProblemKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationsStatusResponse {
    pub antigravity: IntegrationCheck,
    pub claude_code: IntegrationCheck,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TestIntegrationReq {
    pub integration: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderModelOption {
    pub id: String,
    pub name: String,
    pub provider: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderPermissionModeOption {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderModelsGroup {
    pub provider: String,
    pub available: bool,
    pub source: String,
    pub current_model_id: Option<String>,
    pub models: Vec<ProviderModelOption>,
    #[serde(default)]
    pub permission_modes: Vec<ProviderPermissionModeOption>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationsModelsResponse {
    pub antigravity: ProviderModelsGroup,
    pub claude_code: ProviderModelsGroup,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntigravityQuotaBucket {
    pub id: String,
    pub name: String,
    pub window: String,
    pub remaining_fraction: f64,
    pub remaining_pct: f64,
    pub used_pct: f64,
    pub reset_time: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntigravityQuotaGroup {
    pub name: String,
    pub description: Option<String>,
    pub buckets: Vec<AntigravityQuotaBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntigravityUsageResponse {
    pub available: bool,
    pub description: Option<String>,
    pub groups: Vec<AntigravityQuotaGroup>,
    pub fetched_at: String,
    pub error: Option<String>,
}

// ============================================================================
// ACP Agent Registry, Permissions, Git Diff, Handoff, Approvals & Screenshots
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_acp_transport")]
    pub transport: String, // "acp" | "claude_cli"
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
}

fn default_acp_transport() -> String {
    "acp".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStatusView {
    #[serde(flatten)]
    pub config: AgentConfig,
    pub available: bool,
    pub resolved_command: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertAgentReq {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_acp_transport")]
    pub transport: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: String, // "allow_once" | "allow_always" | "reject_once" | "reject_always"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionRequestEvent {
    pub id: String,
    pub chat_id: String,
    pub agent_id: String,
    pub tool_call_id: String,
    pub title: String,
    pub kind: String,
    pub options: Vec<PermissionOption>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionDecisionReq {
    pub outcome: String, // "selected" | "cancelled"
    pub option_id: Option<String>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitDiffFile {
    pub path: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitDiffResponse {
    pub available: bool,
    pub repo_root: Option<String>,
    pub branch: Option<String>,
    pub files: Vec<GitDiffFile>,
    pub raw_diff: String,
    pub truncated: bool,
    pub summary: String,
    pub error: Option<String>,
    #[serde(default)]
    pub commits_ahead: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequestRecord {
    pub id: String,
    pub chat_id: Option<String>,
    pub source: String, // "linear" | "slack"
    pub action: String, // "slack.post" | "linear.comment" | "linear.update"
    pub summary: String,
    pub payload: serde_json::Value,
    pub status: String, // "pending" | "approved" | "rejected" | "timed_out"
    pub reason: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalDecisionReq {
    pub decision: String, // "approve" | "reject"
    pub edited_payload: Option<serde_json::Value>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserScreenshot {
    pub id: String,
    pub chat_id: Option<String>,
    pub page_url: String,
    pub title: String,
    pub filename: String,
    pub path: String,
    pub url: String,
    pub created_at: String,
}

// ============================================================================
// Change Guide (Linear-style Review Guide with Risk × Reversibility)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewTier {
    LowPriority,
    Skim,
    MustReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Typical,
    High,
    VeryHigh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReversibilityLevel {
    TwoWay,
    Costly,
    OneWay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCategory {
    Implementation,
    SchemaMigration,
    ApiContract,
    SecurityAuth,
    InfraConfig,
    Ui,
    Test,
    Documentation,
    Lockfile,
    Generated,
    Formatting,
    Rename,
    Asset,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ChangeGuideStats {
    pub reviewable_additions: usize,
    pub reviewable_deletions: usize,
    pub total_additions: usize,
    pub total_deletions: usize,
    pub must_review_files: usize,
    pub skim_files: usize,
    pub low_priority_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeGuideFile {
    pub path: String,
    pub status: String,
    pub tier: ReviewTier,
    pub category: FileCategory,
    pub risk: RiskLevel,
    pub reversibility: ReversibilityLevel,
    pub additions: usize,
    pub deletions: usize,
    pub reason: String,
    #[serde(default)]
    pub signals: Vec<String>,
    pub default_collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeGuideChapter {
    pub id: String,
    pub index: usize,
    pub title: String,
    pub tier: ReviewTier,
    pub risk: RiskLevel,
    pub reversibility: ReversibilityLevel,
    pub narrative: String,
    pub why_review: String,
    pub intent_mismatch: Option<String>,
    pub files: Vec<ChangeGuideFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeGuideLowPriority {
    pub summary: String,
    pub files: Vec<ChangeGuideFile>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewLevel {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HunkVerdict {
    Review,
    #[default]
    Skim,
    Mechanical,
    Unranked,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReviewHunk {
    /// Stable across commits: derived from the path and the changed lines only.
    pub key: String,
    pub path: String,
    pub old_start: usize,
    pub new_start: usize,
    pub additions: usize,
    pub deletions: usize,
    pub level: ReviewLevel,
    pub verdict: HunkVerdict,
    pub area: String,
    pub reason: Option<String>,
    /// Set when the hunk is shown because of a rule AI is not allowed to collapse.
    pub rule: Option<String>,
    pub off_task: Option<String>,
    /// Unified diff for this hunk alone; empty when there is no text or it exceeded the payload budget.
    pub patch: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReviewStory {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub level: ReviewLevel,
    pub hunk_keys: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankingState {
    Ranked,
    Pending,
    Failed,
    #[default]
    RulesOnly,
    /// Nobody has asked for a guide to these exact changes.
    NotGenerated,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HunkReview {
    pub state: RankingState,
    pub error: Option<String>,
    pub guide_found: bool,
    pub guide_warnings: Vec<String>,
    pub hunks: Vec<ReviewHunk>,
    pub stories: Vec<ReviewStory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeGuideResponse {
    pub available: bool,
    pub error: Option<String>,
    pub source: String, // "deterministic" | "ai"
    pub scope: String,  // "branch" | "uncommitted"
    pub requested_scope: String, // "auto" | "branch" | "uncommitted"
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub diff_fingerprint: String,
    pub generated_at: String,
    pub title: String,
    pub summary: String,
    pub overall_risk: RiskLevel,
    pub overall_reversibility: ReversibilityLevel,
    pub stats: ChangeGuideStats,
    pub chapters: Vec<ChangeGuideChapter>,
    pub low_priority: ChangeGuideLowPriority,
    #[serde(default)]
    pub reviewed_files: Vec<String>,
    pub raw_diff: String,
    pub truncated: bool,
    /// The files in the diff, listed whether or not a guide has classified them.
    #[serde(default)]
    pub changed_files: Vec<GitDiffFile>,
    #[serde(default)]
    pub review: HunkReview,
}

// ============================================================================
// Markdown Files & Inline Document Comments
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileViewerContent {
    pub path: String,
    pub resolved_path: String,
    pub display_path: String,
    pub name: String,
    pub extension: Option<String>,
    pub mime: String,
    pub viewer_kind: String, // "markdown" | "code" | "text" | "json" | "csv" | "image" | "svg" | "html" | "pdf" | "video" | "audio" | "font" | "binary"
    pub content: Option<String>,
    pub raw_url: String,
    pub modified_at: Option<String>,
    pub byte_size: u64,
    pub line_count: usize,
    pub content_hash: Option<String>,
    pub is_markdown: bool,
    pub supports_comments: bool,
    pub truncated: bool,
    pub outside_workspace: bool,
}

// ============================================================================
// UI State & Command Bridge
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoSubmodule {
    pub id: String,
    pub label: String,
    pub path: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoAppNode {
    pub id: String,
    pub label: String,
    pub root_path: String,
    /// `"app" | "package_group" | "infra" | "tooling"`
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub runtime: Option<String>,
    pub file_count: usize,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoAppEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_edge_kind")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoDomainNode {
    pub id: String,
    pub label: String,
    /// Visual/architectural layer: `"ui" | "api" | "core" | "data" | "infra" | "docs" | "tools"`
    pub layer: String,
    pub summary: String,
    pub globs: Vec<String>,
    pub entry_points: Vec<String>,
    #[serde(default)]
    pub submodules: Vec<RepoSubmodule>,
    #[serde(default)]
    pub contracts: Vec<String>,
    pub file_count: usize,
    #[serde(default)]
    pub personal_commits_30d: u32,
    #[serde(default)]
    pub total_commits_30d: u32,
    #[serde(default)]
    pub last_touched_at: Option<String>,
    /// Optional owning app container ID when this repo is a monorepo.
    #[serde(default)]
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoDomainEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
    /// `"dependency" | "data_flow" | "config"`
    #[serde(default = "default_edge_kind")]
    pub kind: String,
}

pub fn default_edge_kind() -> String {
    "dependency".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRepoIndex {
    pub project_id: String,
    pub repo_name: String,
    pub repo_path: String,
    pub structural_hash: String,
    pub architecture_summary: String,
    pub domains: Vec<RepoDomainNode>,
    pub edges: Vec<RepoDomainEdge>,
    /// `"config"` when loaded from `.roger/domains.json`, `"ai_refined"` after AI refinement, otherwise `"inferred"`.
    pub source: String,
    pub total_files: usize,
    pub indexed_at: String,
    #[serde(default)]
    pub indexer_version: u32,
    #[serde(default)]
    pub is_monorepo: bool,
    #[serde(default)]
    pub apps: Vec<RepoAppNode>,
    #[serde(default)]
    pub app_edges: Vec<RepoAppEdge>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProviderLimitState {
    pub exhausted: bool,
    pub in_credit_usage: bool,
    pub reason: Option<String>,
    pub resets_at: Option<String>,
    pub detected_at: Option<String>,
}

impl ProviderLimitState {
    pub fn differs(&self, other: &Self) -> bool {
        self.exhausted != other.exhausted
            || self.in_credit_usage != other.in_credit_usage
            || self.reason != other.reason
            || self.resets_at != other.resets_at
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierChoices {
    pub dispatch: TierModelChoice,
    pub easy: TierModelChoice,
    pub medium: TierModelChoice,
    pub hard: TierModelChoice,
    pub hardest: TierModelChoice,
    #[serde(rename = "3d_build")]
    pub build_3d: TierModelChoice,
    #[serde(rename = "3d_design")]
    pub design_3d: TierModelChoice,
    #[serde(default)]
    pub chat: TierModelChoice,
    #[serde(default)]
    pub chat_fast: TierModelChoice,
    #[serde(default)]
    pub define: TierModelChoice,
}

impl TierChoices {
    pub fn get(&self, slot: RoutingSlot) -> &TierModelChoice {
        match slot {
            RoutingSlot::Dispatch => &self.dispatch,
            RoutingSlot::Easy => &self.easy,
            RoutingSlot::Medium => &self.medium,
            RoutingSlot::Hard => &self.hard,
            RoutingSlot::Hardest => &self.hardest,
            RoutingSlot::Build3d => &self.build_3d,
            RoutingSlot::Design3d => &self.design_3d,
            RoutingSlot::Chat => &self.chat,
            RoutingSlot::ChatFast => &self.chat_fast,
            RoutingSlot::Define => &self.define,
        }
    }

    pub fn set(&mut self, slot: RoutingSlot, choice: TierModelChoice) {
        match slot {
            RoutingSlot::Dispatch => self.dispatch = choice,
            RoutingSlot::Easy => self.easy = choice,
            RoutingSlot::Medium => self.medium = choice,
            RoutingSlot::Hard => self.hard = choice,
            RoutingSlot::Hardest => self.hardest = choice,
            RoutingSlot::Build3d => self.build_3d = choice,
            RoutingSlot::Design3d => self.design_3d = choice,
            RoutingSlot::Chat => self.chat = choice,
            RoutingSlot::ChatFast => self.chat_fast = choice,
            RoutingSlot::Define => self.define = choice,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileDefaults {
    pub claude_limit: Option<TierChoices>,
    pub antigravity_limit: Option<TierChoices>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderLimitsStatus {
    pub auto_switch: bool,
    pub claude: ProviderLimitState,
    pub antigravity: ProviderLimitState,
    pub active_profile: &'static str,
    pub all_exhausted: bool,
    pub effective: TierChoices,
    pub defaults: ProfileDefaults,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Channel,
    PrivateChannel,
    Dm,
    GroupDm,
    Unknown,
}

impl ConversationKind {
    pub fn is_direct(self) -> bool {
        matches!(self, Self::Dm | Self::GroupDm)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Channel => "channel",
            Self::PrivateChannel => "private_channel",
            Self::Dm => "dm",
            Self::GroupDm => "group_dm",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SlackThread {
    pub id: String,
    pub channel_id: String,
    pub channel_label: String,
    pub channel_kind: ConversationKind,
    pub thread_ts: String,
    pub task_id: Option<String>,
    pub work_key: Option<String>,
    pub subject: String,
    pub permalink: Option<String>,
    pub last_read_ts: Option<String>,
    pub last_added_ts: Option<String>,
    pub last_reply_at: Option<String>,
    pub unread_count: usize,
    pub created_at: String,
    pub updated_at: String,
}
