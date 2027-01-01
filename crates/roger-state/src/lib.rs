mod actions;
pub mod approvals;
mod bootstrap;
pub mod client;
pub mod clock;
mod decisions;
mod deck;
pub mod demo;
mod effect;
mod events;
pub mod features;
pub mod fields;
mod followups;
pub mod logic;
pub mod native;
mod permissions;
pub mod prefs;
mod replies;
mod requests;
mod responses;
pub mod side_chat;
pub mod stick_to_bottom;
mod threads;

pub use client::{default_runtime_manifest_path, discover_runtime_manifest, probe_hub};
pub use client::{
    ClientAccess,
    reconnect_backoff_ms, validate_hub_address, ApiError, BackendClient, HubProbeOutcome,
    LinkEvent, LinkHandle, WakeCallback, DEFAULT_BACKEND_URL, HUB_PROBE_TIMEOUT,
};
pub use decisions::PlanStage;
pub use deck::{DeckCard, DeckCardKind, OpenedCard, CHAT_CARD_ID};
pub use effect::{BackendEffect, HubEffect};
pub use features::chats::ThreadProposalEditDraft;
pub use features::settings::HubEvent;
pub use features::shell::{WorkerAlertSeverity, WorkerMismatchAlert};
pub use features::FeatureState;
pub use logic::threads::routing_feedback::WorkTypeRoutingPreview;
pub use native::{ChatNotification, NativeState, WebSurfaceState};
pub use requests::Requests;
pub use side_chat::{
    archived_standalone_chats, build_side_chat_model_options, format_model_label,
    infer_model_brand, next_standalone_chat_after_discard, open_standalone_chats,
    resolve_side_chat_model_display, ModelBrand, SideChatModelDisplay, SideChatModelGroup,
    SideChatModelOption,
};
pub use stick_to_bottom::{
    ProgrammaticScrollMode, SavedScrollPosition, StickToBottomState, DEFAULT_PILL_THRESHOLD,
    DEFAULT_PIN_THRESHOLD,
};

use parking_lot::RwLock;
use prefs::UiPrefs;
use roger_core::{
    AccentName, ArtifactViewMode, CanvasMode, CanvasStyle, DevBackendStatus, InspectorTab,
    PerfDisplayStyle, SettingsSection, SetupStep, TaskFilter, TextInputTarget, ThemeMode,
    ThreadsDockView, ToastVariant, UiAction, ViewMode, PLANET_NAMES,
};
use roger_protocol::{
    HubInfo,
    AgentStatusView, AppSettings, ApprovalRequestRecord, Chat, ComputeSnapshot, GitDiffResponse,
    LinearAssignedIssue, McpServerConfig, ModelChange, OrchArtifact, OrchDecision,
    OrchDecisionChatMessage,
    OrchStandaloneChat, OrchStandaloneChatStatus, OrchTask, OrchTaskMessage, OrchTaskStatus,
    OrchestratorSnapshot, PermissionRequestEvent, Project, ProjectOriginStatus, ProjectRepoIndex,
    ServerEvent, SlackThread, StateSnapshotBundle, WorkerNodeView, NO_REPO_PROJECT_ID,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct SharedAppState {
    inner: Arc<RwLock<AppState>>,
}

impl SharedAppState {
    pub fn new(state: AppState) -> Self {
        Self {
            inner: Arc::new(RwLock::new(state)),
        }
    }

    pub fn demo() -> Self {
        Self::new(AppState::demo())
    }

    pub fn snapshot(&self) -> AppState {
        self.inner.read().clone()
    }

    pub fn apply_action(&self, action: UiAction) -> Option<BackendEffect> {
        self.inner.write().apply_action(action)
    }

    pub fn apply_server_event(&self, event: ServerEvent) {
        self.inner.write().apply_server_event(event);
    }

    pub fn apply_snapshot(&self, snapshot: OrchestratorSnapshot) {
        self.inner.write().apply_snapshot(snapshot);
    }

    pub fn apply_bootstrap(&self, bundle: StateSnapshotBundle) {
        self.inner.write().apply_bootstrap(bundle);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ConnectionStatus {
    #[default]
    Demo,
    Snapshot(String),
    Connecting,
    Connected,
    Reconnecting {
        attempt: u32,
    },
    Offline(String),
}

impl ConnectionStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Demo => "Demo".to_string(),
            Self::Snapshot(_) => "Snapshot".to_string(),
            Self::Connecting => "Connecting".to_string(),
            Self::Connected => "Connected".to_string(),
            Self::Reconnecting { attempt } => format!("Reconnecting ({attempt})"),
            Self::Offline(_) => "Offline".to_string(),
        }
    }

    pub fn mode_badge(&self, read_only: bool) -> String {
        match self {
            Self::Demo => "DEMO".to_string(),
            Self::Snapshot(_) => "SNAPSHOT".to_string(),
            Self::Connecting => "CONNECTING".to_string(),
            Self::Connected => {
                if read_only {
                    "LIVE · RO".to_string()
                } else {
                    "LIVE".to_string()
                }
            }
            Self::Reconnecting { attempt } => format!("RECONNECT ({attempt})"),
            Self::Offline(_) => "OFFLINE".to_string(),
        }
    }

    pub fn is_demo(&self) -> bool {
        matches!(self, Self::Demo)
    }

    pub fn is_snapshot(&self) -> bool {
        matches!(self, Self::Snapshot(_))
    }

    pub fn is_live(&self) -> bool {
        !matches!(self, Self::Demo | Self::Snapshot(_))
    }

    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected)
    }
}

fn default_true() -> bool {
    true
}

fn default_perf_cpu_pct() -> u8 {
    19
}

fn default_perf_ram_pct() -> u8 {
    61
}

fn default_perf_slots_used() -> u8 {
    3
}

fn default_perf_slots_total() -> u8 {
    4
}

fn default_failed_count() -> usize {
    2
}

fn default_history_count() -> usize {
    3
}

fn default_model_preset() -> String {
    "Hybrid".to_string()
}

fn default_mcp_add_mode() -> String {
    "form".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppState {
    pub connection: ConnectionStatus,
    pub backend_url: String,
    pub theme: ThemeMode,
    pub accent: AccentName,
    pub view_mode: ViewMode,
    pub chat: Option<Chat>,
    pub tasks: Vec<OrchTask>,
    pub decisions: Vec<OrchDecision>,
    pub artifacts: Vec<OrchArtifact>,
    pub selected_task_id: Option<String>,
    pub selected_deck_index: usize,
    pub selected_options: HashMap<String, String>,
    pub sidebar_filter: TaskFilter,
    pub autonomous_mode: bool,
    #[serde(default)]
    pub turbo_mode: bool,
    pub composer_text: String,
    pub status_toast: Option<String>,
    #[serde(default)]
    pub status_toast_variant: ToastVariant,
    #[serde(default = "default_true")]
    pub status_toast_auto_fix: bool,
    #[serde(default)]
    pub dev_mode: bool,
    #[serde(default)]
    pub dev_backend_status: DevBackendStatus,
    pub live_activity: HashMap<String, String>,
    pub live_activity_at: HashMap<String, i64>,
    pub dispatched_messages: Vec<String>,
    #[serde(default)]
    pub plan_step: usize,
    #[serde(default)]
    pub plan_note: String,
    #[serde(default)]
    pub canvas_mode: CanvasMode,
    #[serde(default = "default_true")]
    pub threads_dock_expanded: bool,
    #[serde(default = "default_perf_cpu_pct")]
    pub perf_cpu_pct: u8,
    #[serde(default)]
    pub perf_gpu_pct: Option<u8>,
    #[serde(default = "default_perf_ram_pct")]
    pub perf_ram_pct: u8,
    #[serde(default = "default_perf_slots_used")]
    pub perf_slots_used: u8,
    #[serde(default = "default_perf_slots_total")]
    pub perf_slots_total: u8,
    #[serde(default = "default_failed_count")]
    pub failed_count: usize,
    #[serde(default = "default_history_count")]
    pub history_count: usize,
    #[serde(default)]
    pub settings_open: bool,
    #[serde(default)]
    pub settings_section: SettingsSection,
    #[serde(default)]
    pub settings_search: String,
    #[serde(default = "default_true")]
    pub auto_resume_threads: bool,
    #[serde(default = "default_true")]
    pub auto_plan_explainer: bool,
    #[serde(default)]
    pub send_with_cmd_enter: bool,
    #[serde(default = "default_true")]
    pub auto_switch_limit: bool,
    #[serde(default = "default_true")]
    pub compute_caps_enabled: bool,
    #[serde(default)]
    pub canvas_style: CanvasStyle,
    #[serde(default)]
    pub setup_open: bool,
    #[serde(default)]
    pub setup_step: SetupStep,
    #[serde(default = "default_model_preset")]
    pub model_preset: String,
    #[serde(default)]
    pub linear_pane_open: bool,
    #[serde(default)]
    pub slack_panel_open: bool,
    #[serde(default)]
    pub repo_popover_open: bool,
    #[serde(default)]
    pub action_in_repo_menu_open: bool,
    #[serde(default)]
    pub audit_target_repo_menu_open: bool,
    #[serde(default)]
    pub audit_target_project_override: Option<String>,
    #[serde(default)]
    pub selected_project: Option<String>,
    #[serde(default)]
    pub threads_dock_view: ThreadsDockView,
    #[serde(default)]
    pub inspector_task_id: Option<String>,
    #[serde(default)]
    pub inspector_tab: InspectorTab,
    #[serde(default)]
    pub decision_discuss_open: bool,
    #[serde(default)]
    pub discuss_messages: Vec<(String, String)>,
    #[serde(default)]
    pub perf_popover_open: bool,
    #[serde(default)]
    pub perf_display_style: PerfDisplayStyle,
    #[serde(default)]
    pub perf_pause_queue: bool,
    #[serde(default = "default_true")]
    pub perf_auto_pause: bool,
    #[serde(default)]
    pub perf_auto_pilot: bool,
    #[serde(default)]
    pub collapsed_thread_groups: Vec<String>,
    #[serde(default)]
    pub setup_other_tools_open: bool,
    #[serde(default)]
    pub inspector_switcher_open: bool,
    #[serde(default)]
    pub artifact_view_mode: ArtifactViewMode,
    #[serde(default)]
    pub selected_audit_suggestions: Vec<String>,
    #[serde(default)]
    pub blocked_card_task_id: Option<String>,
    #[serde(default)]
    pub thread_card_task_id: Option<String>,
    pub opened_card: Option<OpenedCard>,
    #[serde(skip)]
    pub paused_card_task_id: Option<String>,
    #[serde(default = "default_mcp_add_mode")]
    pub mcp_add_mode: String,
    #[serde(default)]
    pub orbit_focused_planet: Option<usize>,
    #[serde(default)]
    pub repos_popover_open: bool,
    #[serde(default)]
    pub active_input: TextInputTarget,
    #[serde(default)]
    pub card_note_text: String,
    #[serde(default)]
    pub discuss_input_text: String,
    #[serde(default)]
    pub inspector_input_text: String,
    #[serde(default)]
    pub settings_search_text: String,
    #[serde(default)]
    pub custom_decision_text: String,
    #[serde(default)]
    pub theme_system: bool,
    #[serde(skip)]
    pub theme_override: Option<ThemeMode>,
    #[serde(default = "default_true")]
    pub claude_agent_enabled: bool,
    #[serde(default)]
    pub reveal_linear_key: bool,
    #[serde(default)]
    pub reveal_slack_token: bool,
    #[serde(default)]
    pub collapsed_diff_files: Vec<String>,
    #[serde(default)]
    pub guide_unranked_open: bool,
    #[serde(default)]
    pub guide_skip_open: bool,
    #[serde(default)]
    pub card_autonomy_overrides: HashMap<String, bool>,
    #[serde(default = "default_true")]
    pub perf_show_cpu: bool,
    #[serde(default = "default_true")]
    pub perf_show_gpu: bool,
    #[serde(default = "default_true")]
    pub perf_show_ram: bool,
    #[serde(default)]
    pub provider_model_idx: HashMap<String, usize>,
    #[serde(default)]
    pub setup_effort_overrides: HashMap<String, String>,
    #[serde(default)]
    pub history_tasks: Vec<OrchTask>,
    #[serde(default)]
    pub failed_tasks: Vec<OrchTask>,
    #[serde(default)]
    pub dismissed_deck_keys: Vec<String>,
    #[serde(default)]
    pub task_notes: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub access: ClientAccess,
    #[serde(default)]
    pub state_rev: u64,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub project_origin_statuses: HashMap<String, ProjectOriginStatus>,
    #[serde(default)]
    pub repo_indexes: Vec<ProjectRepoIndex>,
    #[serde(default)]
    pub workers: Vec<WorkerNodeView>,
    #[serde(default)]
    pub this_machine: HubInfo,
    pub devices: Vec<roger_protocol::DeviceView>,
    #[serde(default)]
    pub agents: Vec<AgentStatusView>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub standalone_chats: Vec<OrchStandaloneChat>,
    #[serde(default)]
    pub active_standalone_chat_id: Option<String>,
    #[serde(default)]
    pub archived_chats_popover_open: bool,
    #[serde(default)]
    pub side_chat_model_picker_open: bool,
    #[serde(default)]
    pub chat_scroll: StickToBottomState,
    #[serde(default)]
    pub pending_permissions: Vec<PermissionRequestEvent>,
    #[serde(default)]
    pub pending_approvals: Vec<ApprovalRequestRecord>,
    #[serde(default)]
    pub settings: Option<AppSettings>,
    #[serde(default)]
    pub compute: Option<ComputeSnapshot>,
    #[serde(default)]
    pub linear_issues: Vec<LinearAssignedIssue>,
    #[serde(default)]
    pub slack_threads: Vec<SlackThread>,
    #[serde(default)]
    pub task_diffs: HashMap<String, GitDiffResponse>,
    #[serde(default)]
    pub task_messages: HashMap<String, Vec<OrchTaskMessage>>,
    #[serde(default)]
    pub model_changes: HashMap<String, Vec<ModelChange>>,
    #[serde(default)]
    pub decision_chats: HashMap<String, Vec<OrchDecisionChatMessage>>,
    #[serde(default)]
    pub native: NativeState,
    #[serde(default)]
    pub features: FeatureState,
    #[serde(default)]
    pub prefs: UiPrefs,
    /// why: off in demo, snapshot and read-only modes, which must not write preferences.
    #[serde(default)]
    pub prefs_writable: bool,
    #[serde(default)]
    pub requests: Requests,
    #[serde(skip)]
    #[doc(hidden)]
    pub pending_effects: Vec<BackendEffect>,
    #[serde(default)]
    pub now_ms: i64,
    #[serde(default)]
    pub utc_offset_minutes: i32,
    #[serde(default)]
    #[doc(hidden)]
    pub polled_at: HashMap<String, i64>,
    #[serde(default)]
    pub system_theme: ThemeMode,
    #[serde(default)]
    #[doc(hidden)]
    pub card_inputs_for: Option<(String, String)>,
    #[serde(default)]
    #[doc(hidden)]
    pub inspector_input_for: Option<String>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            connection: ConnectionStatus::Demo,
            backend_url: DEFAULT_BACKEND_URL.to_string(),
            theme: ThemeMode::Dark,
            accent: AccentName::Indigo,
            view_mode: ViewMode::Main,
            chat: None,
            tasks: Vec::new(),
            decisions: Vec::new(),
            artifacts: Vec::new(),
            selected_task_id: None,
            selected_deck_index: 0,
            selected_options: HashMap::new(),
            sidebar_filter: TaskFilter::All,
            autonomous_mode: false,
            turbo_mode: false,
            composer_text: String::new(),
            status_toast: None,
            status_toast_variant: ToastVariant::Info,
            status_toast_auto_fix: true,
            dev_mode: false,
            dev_backend_status: DevBackendStatus::default(),
            live_activity: HashMap::new(),
            live_activity_at: HashMap::new(),
            dispatched_messages: Vec::new(),
            plan_step: 0,
            plan_note: String::new(),
            canvas_mode: CanvasMode::Orbit25,
            threads_dock_expanded: true,
            perf_cpu_pct: default_perf_cpu_pct(),
            perf_gpu_pct: None,
            perf_ram_pct: default_perf_ram_pct(),
            perf_slots_used: default_perf_slots_used(),
            perf_slots_total: default_perf_slots_total(),
            failed_count: default_failed_count(),
            history_count: default_history_count(),
            settings_open: false,
            settings_section: SettingsSection::General,
            settings_search: String::new(),
            auto_resume_threads: true,
            auto_plan_explainer: true,
            send_with_cmd_enter: false,
            auto_switch_limit: true,
            compute_caps_enabled: true,
            canvas_style: CanvasStyle::Orbit25,
            setup_open: false,
            setup_step: SetupStep::Models,
            model_preset: default_model_preset(),
            linear_pane_open: false,
            slack_panel_open: false,
            repo_popover_open: false,
            action_in_repo_menu_open: false,
            audit_target_repo_menu_open: false,
            audit_target_project_override: None,
            selected_project: None,
            threads_dock_view: ThreadsDockView::Recent,
            inspector_task_id: None,
            inspector_tab: InspectorTab::Diff,
            decision_discuss_open: false,
            discuss_messages: Vec::new(),
            perf_popover_open: false,
            perf_display_style: PerfDisplayStyle::ThreeChip,
            perf_pause_queue: false,
            perf_auto_pause: true,
            perf_auto_pilot: false,
            collapsed_thread_groups: Vec::new(),
            setup_other_tools_open: false,
            inspector_switcher_open: false,
            artifact_view_mode: ArtifactViewMode::Read,
            selected_audit_suggestions: Vec::new(),
            blocked_card_task_id: None,
            thread_card_task_id: None,
            opened_card: None,
            paused_card_task_id: None,
            mcp_add_mode: default_mcp_add_mode(),
            orbit_focused_planet: None,
            repos_popover_open: false,
            active_input: TextInputTarget::Launcher,
            card_note_text: String::new(),
            discuss_input_text: String::new(),
            inspector_input_text: String::new(),
            settings_search_text: String::new(),
            custom_decision_text: String::new(),
            theme_system: false,
            theme_override: None,
            claude_agent_enabled: true,
            reveal_linear_key: false,
            reveal_slack_token: false,
            collapsed_diff_files: Vec::new(),
            guide_unranked_open: false,
            guide_skip_open: false,
            card_autonomy_overrides: HashMap::new(),
            perf_show_cpu: true,
            perf_show_gpu: true,
            perf_show_ram: true,
            provider_model_idx: HashMap::new(),
            setup_effort_overrides: HashMap::new(),
            history_tasks: Vec::new(),
            failed_tasks: Vec::new(),
            dismissed_deck_keys: Vec::new(),
            task_notes: HashMap::new(),
            read_only: false,
            access: ClientAccess::Full,
            state_rev: 1,
            projects: Vec::new(),
            project_origin_statuses: HashMap::new(),
            repo_indexes: Vec::new(),
            workers: Vec::new(),
            this_machine: HubInfo::default(),
            devices: Vec::new(),
            agents: Vec::new(),
            mcp_servers: Vec::new(),
            standalone_chats: Vec::new(),
            active_standalone_chat_id: None,
            archived_chats_popover_open: false,
            side_chat_model_picker_open: false,
            chat_scroll: StickToBottomState::default(),
            pending_permissions: Vec::new(),
            pending_approvals: Vec::new(),
            settings: None,
            compute: None,
            linear_issues: Vec::new(),
            slack_threads: Vec::new(),
            task_diffs: HashMap::new(),
            task_messages: HashMap::new(),
            model_changes: HashMap::new(),
            decision_chats: HashMap::new(),
            native: NativeState::default(),
            features: FeatureState::default(),
            prefs: UiPrefs::default(),
            prefs_writable: false,
            requests: Requests::default(),
            pending_effects: Vec::new(),
            now_ms: 0,
            utc_offset_minutes: 0,
            polled_at: HashMap::new(),
            system_theme: ThemeMode::Dark,
            card_inputs_for: None,
            inspector_input_for: None,
        }
    }
}

impl AppState {
    pub fn demo() -> Self {
        demo::build_demo_state()
    }

    /// Clean live-mode state with zeroed metrics and counts so demo values never bleed in.
    pub fn empty_live(backend_url: impl Into<String>, read_only: bool) -> Self {
        Self {
            connection: ConnectionStatus::Connecting,
            backend_url: backend_url.into(),
            read_only,
            perf_cpu_pct: 0,
            perf_gpu_pct: None,
            perf_ram_pct: 0,
            perf_slots_used: 0,
            perf_slots_total: 4,
            failed_count: 0,
            history_count: 0,
            ..Self::default()
        }
    }

    /// Hydrates an offline read-only state directly from an exported `StateSnapshotBundle`.
    pub fn from_snapshot_bundle(
        bundle: StateSnapshotBundle,
        source_label: impl Into<String>,
    ) -> Self {
        let url = bundle
            .source_url
            .clone()
            .unwrap_or_else(|| DEFAULT_BACKEND_URL.to_string());
        let mut state = Self::empty_live(url, true);
        state.connection = ConnectionStatus::Snapshot(source_label.into());
        state.apply_bootstrap(bundle);
        state
    }

    pub fn bump_rev(&mut self) {
        self.state_rev = self.state_rev.wrapping_add(1);
    }

    pub fn set_toast(&mut self, message: impl Into<String>, variant: ToastVariant, auto_fix: bool) {
        self.push_toast(message, variant, auto_fix, None);
    }

    pub fn clear_toast(&mut self) {
        self.features.shell.toasts.clear();
        self.show_newest_toast();
    }

    pub fn set_info_toast(&mut self, message: impl Into<String>) {
        self.set_toast(message, ToastVariant::Info, true);
    }

    pub fn set_success_toast(&mut self, message: impl Into<String>) {
        self.set_toast(message, ToastVariant::Success, false);
    }

    pub fn set_warning_toast(&mut self, message: impl Into<String>) {
        self.set_toast(message, ToastVariant::Warning, false);
    }

    pub fn set_error_toast(&mut self, message: impl Into<String>) {
        self.set_toast(message, ToastVariant::Error, true);
    }

    /// Surfaces an error toast without triggering automatic error-fix threads.
    /// Used for dev-mode backend rebuild failures compiling working-tree WIP edits.
    pub fn set_error_toast_no_autofix(&mut self, message: impl Into<String>) {
        self.set_toast(message, ToastVariant::Error, false);
    }

    /// Mirrors Roger's `if (variant === 'error' && !setupError && opts.autoFix !== false)`.
    pub fn should_auto_fix_toast(&self) -> bool {
        self.status_toast.is_some()
            && self.status_toast_variant == ToastVariant::Error
            && self.status_toast_auto_fix
    }

    pub fn set_dev_backend_status(&mut self, status: DevBackendStatus) {
        self.dev_backend_status = status;
    }

    /// Applies the result of a dev-mode backend rebuild/reload attempt.
    /// Mirrors `reloadDevBackend()` in Roger's `src/lib/stores/app.svelte.ts`.
    pub fn apply_dev_backend_reload_result(
        &mut self,
        ok: bool,
        error: Option<String>,
        resumed_threads: usize,
        status: Option<DevBackendStatus>,
    ) {
        if let Some(next_status) = status {
            self.dev_backend_status = next_status;
        }
        if ok {
            let detail = if resumed_threads > 0 {
                let noun = if resumed_threads == 1 {
                    "thread"
                } else {
                    "threads"
                };
                format!(" — continuing {resumed_threads} {noun}")
            } else {
                String::new()
            };
            self.set_success_toast(format!("Backend reloaded{detail}"));
        } else {
            // why: dev rebuilds compile working-tree WIP edits that an auto-fix worktree at HEAD cannot see.
            let msg = error
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Backend build failed".to_string());
            self.set_error_toast_no_autofix(msg);
        }
    }

    /// Compact clone for C-ABI hot-reload dylib rendering: keeps only the active task's diff/messages
    /// and active decision's chat so multi-MB background caches are not serialized every frame.
    pub fn hot_view_projection(&self) -> Self {
        let mut projected = self.clone();
        let active_task = self
            .inspector_task_id
            .as_deref()
            .or(self.selected_task_id.as_deref());
        projected
            .task_diffs
            .retain(|tid, _| active_task == Some(tid.as_str()));
        projected
            .task_messages
            .retain(|tid, _| active_task == Some(tid.as_str()));
        projected
            .model_changes
            .retain(|tid, _| active_task == Some(tid.as_str()));
        let active_decision = self.selected_deck_card().and_then(|c| c.decision_id);
        projected
            .decision_chats
            .retain(|did, _| active_decision.as_deref() == Some(did.as_str()));
        let active_task = active_task.map(str::to_string);
        projected.features.trim_for_view(active_task.as_deref());
        projected
    }

    pub fn is_dev_mode(&self) -> bool {
        self.dev_mode || self.dev_backend_status.enabled
    }

    pub fn is_dragging_canvas_or_terminal(&self) -> bool {
        self.features.canvas.orbit_drag.is_some() || self.features.terminal.pressed.is_some()
    }

    pub fn is_file_picker_open(&self) -> bool {
        self.features.composer.picking.is_some()
    }

    pub fn has_in_flight_mutation(&self) -> bool {
        let has_upload = self
            .features
            .composer
            .extras
            .values()
            .flat_map(|e| &e.attachments)
            .any(|a| a.state == features::composer::UploadState::Uploading);
        self.features.composer.sending.is_some()
            || has_upload
            || self.features.artifacts.documents.saving.is_some()
    }

    pub fn last_activity_ms(&self) -> i64 {
        self.features.cards.catch_up.last_activity_ms.unwrap_or(0)
    }

    pub fn project_name_for(&self, project_id: Option<&str>) -> Option<String> {
        let pid = project_id.map(str::trim).filter(|s| !s.is_empty())?;
        if pid == NO_REPO_PROJECT_ID {
            return Some("No repo".to_string());
        }
        self.projects
            .iter()
            .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
            .map(|proj| proj.name.clone())
    }

    /// Formats a compact source thread badge label matching Roger's `formatSourceThreadRef`.
    pub fn format_source_thread_ref(&self, source_task_id: &str) -> String {
        let Some(source) = self.task_by_id(source_task_id) else {
            return source_task_id.chars().take(8).collect();
        };
        if let Some(key) = source
            .work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return key.to_string();
        }
        if source.ticket_number > 0 {
            let prefix = source
                .project_id
                .as_deref()
                .and_then(|pid| {
                    self.projects
                        .iter()
                        .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
                })
                .map(|p| p.ticket_prefix.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("ROGER");
            return format!("{prefix}-{}", source.ticket_number);
        }
        let title = source.title.trim();
        if !title.is_empty() {
            return title.chars().take(24).collect();
        }
        source_task_id.chars().take(8).collect()
    }

    /// Projects available as cross-repo handoff targets: `(id, name, color_hex)`.
    pub fn available_target_projects(&self) -> Vec<(String, String, Option<String>)> {
        if !self.projects.is_empty() {
            return self
                .projects
                .iter()
                .map(|p| {
                    let color = Some(p.color.trim().to_string()).filter(|c| !c.is_empty());
                    (p.id.clone(), p.name.clone(), color)
                })
                .collect();
        }
        if self.connection.is_demo() {
            return vec![(
                "Pixel Fruit Shop".to_string(),
                "Pixel Fruit Shop".to_string(),
                Some("#e5484d".to_string()),
            )];
        }
        Vec::new()
    }

    /// Matches Roger's `canActionInRepo`: repo-less or research threads when repos exist.
    pub fn can_action_in_repo(&self, task: &OrchTask) -> bool {
        (task.is_repoless() || task.work_stage == "research")
            && !self.available_target_projects().is_empty()
    }

    pub fn preview_work_type_routing(&self, work_type: &str) -> WorkTypeRoutingPreview {
        crate::logic::threads::routing_feedback::preview_work_type_routing(
            work_type,
            self.settings.as_ref(),
            self.features.settings.models.as_ref(),
        )
    }

    pub fn available_work_types(&self) -> Vec<roger_protocol::WorkTypeEntry> {
        let default_overrides = roger_protocol::WorkTypeIndexOverrides::default();
        let overrides = self
            .settings
            .as_ref()
            .map_or(&default_overrides, |s| &s.work_type_index_overrides);
        roger_protocol::merged_work_type_index(overrides)
    }

    /// Matches Roger's `withTargetProject` prompt prefix for launcher submissions.
    pub fn with_target_project_prompt(&self, content: &str) -> String {
        match self.selected_project.as_deref() {
            Some(NO_REPO_PROJECT_ID) => {
                let trimmed = content.trim();
                if trimmed.is_empty() {
                    content.to_string()
                } else {
                    format!("[Repo-less research: omit project_id]\n{trimmed}")
                }
            }
            Some(pid) => {
                let name = self
                    .projects
                    .iter()
                    .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
                    .map(|p| p.name.as_str())
                    .unwrap_or(pid);
                let resolved_id = self
                    .projects
                    .iter()
                    .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
                    .map(|p| p.id.as_str())
                    .unwrap_or(pid);
                let line = format!("[Target project: {name} (project_id: {resolved_id})]");
                if content.is_empty() {
                    line
                } else {
                    format!("{line}\n\n{content}")
                }
            }
            None => content.to_string(),
        }
    }

    pub(crate) fn resolve_target_project_label(&self, project_id: &str) -> String {
        self.projects
            .iter()
            .find(|p| p.id == project_id || p.name.eq_ignore_ascii_case(project_id))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| project_id.to_string())
    }

    /// why: `writable` says whether later changes may be saved.
    pub fn load_prefs(&mut self, prefs: UiPrefs, writable: bool) {
        self.prefs = prefs;
        self.prefs_writable = writable;
        self.dev_backend_status.auto_sync_enabled = self.prefs.dev_auto_sync_enabled();
        self.restore_canvas();
        self.restore_reply_cards();
        self.restore_hub_from_prefs();
        if self.composer_text.is_empty() {
            self.composer_text.clone_from(&self.prefs.new_thread_draft);
        }
        self.bump_rev();
    }

    /// why: another window's changes must not change the view this one shows.
    pub fn share_prefs(&mut self, prefs: UiPrefs) {
        self.prefs = prefs;
        self.bump_rev();
    }

    pub(crate) fn edit_prefs(&mut self, edit: impl FnOnce(&mut UiPrefs)) {
        edit(&mut self.prefs);
        if self.prefs_writable && !self.pending_effects.contains(&BackendEffect::SavePrefs) {
            self.pending_effects.push(BackendEffect::SavePrefs);
        }
    }

    pub(crate) fn now_iso(&self) -> String {
        clock::iso(self.now_ms)
    }

    pub fn planet_names(&self) -> Vec<String> {
        if !self.projects.is_empty() {
            let mut projects: Vec<_> = self.projects.iter().collect();
            projects.sort_by(|a, b| a.created_at.cmp(&b.created_at));
            return projects.into_iter().map(|p| p.name.clone()).collect();
        }
        if self.connection.is_demo() {
            return PLANET_NAMES.iter().map(|s| (*s).to_string()).collect();
        }
        Vec::new()
    }

    pub fn project_index_for_task(&self, task: &OrchTask) -> usize {
        if !self.projects.is_empty() {
            let max_planets = self.projects.len().min(5);
            if let Some(pid) = task.project_id.as_deref() {
                if let Some(idx) = self
                    .projects
                    .iter()
                    .take(max_planets)
                    .position(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
                {
                    return idx;
                }
            }
            return (task.ticket_number.unsigned_abs() as usize) % max_planets.max(1);
        }
        match task.id.as_str() {
            "otask_fruit_4" | "otask_pfs_5" => 0,
            "otask_pfs_9" | "otask_fruit_3" | "otask_fruit_1" => 1,
            "otask_pfs_8" => 2,
            "otask_fruit_2" | "otask_pfs_10" => 3,
            "otask_fruit_5" => 4,
            _ => (task.ticket_number.unsigned_abs() as usize) % 5,
        }
    }

    pub fn repo_index_for_project(&self, project_id: Option<&str>) -> Option<&ProjectRepoIndex> {
        let pid = project_id?;
        self.repo_indexes
            .iter()
            .find(|idx| idx.project_id == pid || idx.repo_name.eq_ignore_ascii_case(pid))
    }

    pub fn filtered_tasks(&self) -> Vec<&OrchTask> {
        self.tasks
            .iter()
            .filter(|task| match self.sidebar_filter {
                TaskFilter::All => true,
                TaskFilter::Active => task.status.is_active(),
                TaskFilter::NeedsAction => task.status.needs_attention(),
                TaskFilter::Completed => matches!(
                    task.status,
                    OrchTaskStatus::Completed | OrchTaskStatus::Cancelled
                ),
            })
            .collect()
    }

    pub fn task_by_id(&self, task_id: &str) -> Option<&OrchTask> {
        self.tasks
            .iter()
            .chain(self.history_tasks.iter())
            .chain(self.failed_tasks.iter())
            .find(|t| t.id == task_id)
    }

    pub fn in_review_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| {
                t.status == OrchTaskStatus::ReadyToShip
                    || (t.status == OrchTaskStatus::Completed
                        && t.merged_at.is_none()
                        && t.changed_code)
            })
            .count()
    }

    pub fn open_standalone_chats(&self) -> Vec<&OrchStandaloneChat> {
        open_standalone_chats(&self.standalone_chats)
    }

    pub fn archived_standalone_chats(&self) -> Vec<&OrchStandaloneChat> {
        archived_standalone_chats(&self.standalone_chats)
    }

    pub fn active_standalone_chat(&self) -> Option<&OrchStandaloneChat> {
        let open = self.open_standalone_chats();
        if open.is_empty() {
            return None;
        }
        if let Some(ref active_id) = self.active_standalone_chat_id {
            if let Some(found) = open.iter().copied().find(|c| c.id == *active_id) {
                return Some(found);
            }
        }
        open.last().copied()
    }

    pub fn upsert_standalone_chat(&mut self, chat: OrchStandaloneChat) {
        let chat_id = chat.id.clone();
        let next_status = chat.status;
        let was_open = self
            .standalone_chats
            .iter()
            .any(|chat| chat.id == chat_id && chat.status == OrchStandaloneChatStatus::Open);
        if next_status == OrchStandaloneChatStatus::Discarded {
            let next_after = if self.active_standalone_chat_id.as_deref() == Some(chat_id.as_str())
            {
                next_standalone_chat_after_discard(&self.standalone_chats, &chat_id)
            } else {
                self.active_standalone_chat_id.clone()
            };
            self.standalone_chats.retain(|c| c.id != chat_id);
            self.active_standalone_chat_id = next_after;
            if was_open {
                self.close_chat_card_if_empty();
            }
            return;
        }

        let next_after = if next_status != OrchStandaloneChatStatus::Open
            && self.active_standalone_chat_id.as_deref() == Some(chat_id.as_str())
        {
            next_standalone_chat_after_discard(&self.standalone_chats, &chat_id)
        } else {
            self.active_standalone_chat_id.clone()
        };

        if let Some(existing) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
            *existing = chat;
        } else {
            self.standalone_chats.push(chat);
        }

        if next_status != OrchStandaloneChatStatus::Open {
            self.active_standalone_chat_id = next_after;
            if was_open {
                self.close_chat_card_if_empty();
            }
        }
    }

    pub fn decision_by_id(&self, decision_id: &str) -> Option<&OrchDecision> {
        self.decisions.iter().find(|d| d.id == decision_id)
    }

    pub fn artifacts_for_task(&self, task_id: &str) -> Vec<&OrchArtifact> {
        self.artifacts
            .iter()
            .filter(|a| a.task_id == task_id)
            .collect()
    }

    pub fn artifacts_for_decision(&self, decision_id: &str) -> Vec<&OrchArtifact> {
        self.artifacts
            .iter()
            .filter(|a| a.decision_id.as_deref() == Some(decision_id))
            .collect()
    }

    pub fn selected_option_for(&self, decision_id: &str) -> Option<&str> {
        self.selected_options.get(decision_id).map(String::as_str)
    }

    pub fn active_worker_count(&self) -> u32 {
        self.tasks
            .iter()
            .filter(|t| t.status.is_active())
            .map(|t| t.unfinished_subthreads.max(1) as u32)
            .sum()
    }

    pub fn running_orbit_count(&self) -> usize {
        self.tasks.iter().filter(|t| t.status.is_live()).count()
    }
}

#[cfg(test)]
mod regressions;
