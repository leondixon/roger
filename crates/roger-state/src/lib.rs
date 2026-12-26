pub mod client;
pub mod demo;
pub mod native;
pub mod side_chat;
pub mod stick_to_bottom;

pub use client::{
    default_runtime_manifest_path, discover_runtime_manifest, reconnect_backoff_ms, BackendClient,
    WakeCallback, DEFAULT_BACKEND_URL,
};
pub use native::{ChatNotification, NativeState, WebSurfaceState};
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
use roger_core::{
    AccentName, ArtifactViewMode, CanvasMode, CanvasStyle, DevBackendState, DevBackendStatus,
    DevBuildTarget,
    InspectorTab, NativeAction, PerfDisplayStyle, SettingsSection, SetupStep, TaskFilter,
    TextInputTarget, ThemeMode, ThreadsDockView, ToastVariant, UiAction, ViewMode, PLANET_NAMES,
};
use roger_protocol::{
    AgentStatusView, AppSettings, ApprovalDecisionReq, ApprovalRequestRecord, AutonomyMode, Chat,
    ComputeSnapshot, GitDiffResponse, LinearAssignedIssue, McpServerConfig, OrchArtifact,
    OrchDecision, OrchDecisionChatMessage, OrchDecisionOption, OrchEvent, OrchStandaloneChat,
    OrchStandaloneChatStatus, OrchTask, OrchTaskMessage, OrchTaskStatus, OrchestratorSnapshot,
    PatchStandaloneChatBody, PermissionDecisionReq, PermissionRequestEvent, Project,
    ProjectRepoIndex, ResolveDecisionBody, ServerEvent, SlackThread, SpawnFollowupTaskBody,
    StateSnapshotBundle, TaskDetailResponse, WorkerNodeView, NO_REPO_PROJECT_ID,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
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

    pub fn read_with<R>(&self, f: impl FnOnce(&AppState) -> R) -> R {
        f(&self.inner.read())
    }

    pub fn write_with<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        f(&mut self.inner.write())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeckCardKind {
    Plan,
    Decision,
    Permission,
    Review,
    Audit,
    Blocked,
}

impl DeckCardKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Plan => "Plan",
            Self::Decision => "Decision",
            Self::Permission => "Permission",
            Self::Review => "Review",
            Self::Audit => "Audit",
            Self::Blocked => "Blocked",
        }
    }

    fn sort_rank(self) -> u8 {
        match self {
            Self::Decision => 0,
            Self::Plan => 1,
            Self::Permission => 2,
            Self::Review => 3,
            Self::Audit => 4,
            Self::Blocked => 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckCard {
    pub id: String,
    pub kind: DeckCardKind,
    pub task_id: String,
    pub ticket_number: i64,
    pub decision_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BackendEffect {
    /// Describe these files and answer with [`NativeEvent::FilesPicked`](roger_core::NativeEvent).
    AttachFiles(Vec<String>),
    ResolveDecision {
        decision_id: String,
        body: ResolveDecisionBody,
    },
    SendLauncherMessage {
        chat_id: Option<String>,
        content: String,
    },
    MergeTask {
        task_id: String,
    },
    AcceptTask {
        task_id: String,
    },
    CancelTask {
        task_id: String,
    },
    StopTask {
        task_id: String,
    },
    UnblockTask {
        task_id: String,
    },
    SendTaskMessage {
        task_id: String,
        content: String,
    },
    SetTaskAutonomy {
        task_id: String,
        autonomy_mode: AutonomyMode,
    },
    RespondPermission {
        permission_id: String,
        body: PermissionDecisionReq,
    },
    RespondApproval {
        approval_id: String,
        body: ApprovalDecisionReq,
    },
    SendDecisionChat {
        decision_id: String,
        content: String,
    },
    PatchSettings {
        patch: Value,
    },
    PatchStandaloneChat {
        chat_id: String,
        body: PatchStandaloneChatBody,
    },
    DiscardStandaloneChat {
        chat_id: String,
    },
    SpawnFollowupTasks {
        source_task_id: String,
        bodies: Vec<SpawnFollowupTaskBody>,
    },
    FetchTaskDetail {
        task_id: String,
    },
    FetchTaskDiff {
        task_id: String,
    },
    FetchDecisionChat {
        decision_id: String,
    },
    RefreshBootstrap,
    RefreshLinearIssues,
    RefreshSlackThreads,
    ReloadTokens,
    ReloadViews,
    ReloadDevBackend,
    ToggleQuickEntry,
    Native(NativeAction),
}

impl BackendEffect {
    pub fn is_mutating(&self) -> bool {
        !matches!(
            self,
            Self::FetchTaskDetail { .. }
                | Self::FetchTaskDiff { .. }
                | Self::FetchDecisionChat { .. }
                | Self::RefreshBootstrap
                | Self::RefreshLinearIssues
                | Self::RefreshSlackThreads
                | Self::ReloadTokens
                | Self::ReloadViews
                | Self::ReloadDevBackend
                | Self::ToggleQuickEntry
                | Self::Native(_)
        )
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

fn default_linear_summary() -> String {
    "2 in review · 3 Linear".to_string()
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

fn default_linear_assignee_filter() -> String {
    "assigned".to_string()
}

fn default_mcp_add_mode() -> String {
    "form".to_string()
}

fn default_impact_zoom_pct() -> u16 {
    105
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
    pub composer_text: String,
    pub status_toast: Option<String>,
    #[serde(default)]
    pub status_toast_variant: ToastVariant,
    #[serde(default = "default_true")]
    pub status_toast_auto_fix: bool,
    #[serde(default)]
    pub dev_backend_status: DevBackendStatus,
    pub live_activity: HashMap<String, String>,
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
    #[serde(default = "default_linear_summary")]
    pub linear_summary: String,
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
    pub linear_ready_only: bool,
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
    pub inspector_dialogue_expanded: bool,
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
    pub linear_filter_menu_open: bool,
    #[serde(default = "default_linear_assignee_filter")]
    pub linear_assignee_filter: String,
    #[serde(default)]
    pub inspector_switcher_open: bool,
    #[serde(default)]
    pub artifact_view_mode: ArtifactViewMode,
    #[serde(default)]
    pub selected_audit_suggestions: Vec<String>,
    #[serde(default)]
    pub blocked_card_task_id: Option<String>,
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
    #[serde(default = "default_true")]
    pub claude_agent_enabled: bool,
    #[serde(default)]
    pub reveal_linear_key: bool,
    #[serde(default)]
    pub reveal_slack_token: bool,
    #[serde(default)]
    pub linear_initiative_filter: Option<String>,
    #[serde(default)]
    pub linear_project_filter: Option<String>,
    #[serde(default)]
    pub collapsed_diff_files: Vec<String>,
    #[serde(default)]
    pub guide_unranked_open: bool,
    #[serde(default)]
    pub guide_skip_open: bool,
    #[serde(default = "default_impact_zoom_pct")]
    pub impact_zoom_pct: u16,
    #[serde(default)]
    pub card_autonomy_overrides: HashMap<String, bool>,
    #[serde(default = "default_true")]
    pub perf_show_cpu: bool,
    #[serde(default = "default_true")]
    pub perf_show_gpu: bool,
    #[serde(default = "default_true")]
    pub perf_show_ram: bool,
    #[serde(default)]
    pub revoked_approvals: Vec<String>,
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
    pub state_rev: u64,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub repo_indexes: Vec<ProjectRepoIndex>,
    #[serde(default)]
    pub workers: Vec<WorkerNodeView>,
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
    pub decision_chats: HashMap<String, Vec<OrchDecisionChatMessage>>,
    #[serde(default)]
    pub native: NativeState,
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
            composer_text: String::new(),
            status_toast: None,
            status_toast_variant: ToastVariant::Info,
            status_toast_auto_fix: true,
            dev_backend_status: DevBackendStatus::default(),
            live_activity: HashMap::new(),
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
            linear_summary: default_linear_summary(),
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
            linear_ready_only: false,
            slack_panel_open: false,
            repo_popover_open: false,
            action_in_repo_menu_open: false,
            audit_target_repo_menu_open: false,
            audit_target_project_override: None,
            selected_project: None,
            threads_dock_view: ThreadsDockView::Recent,
            inspector_task_id: None,
            inspector_tab: InspectorTab::Activity,
            inspector_dialogue_expanded: false,
            decision_discuss_open: false,
            discuss_messages: Vec::new(),
            perf_popover_open: false,
            perf_display_style: PerfDisplayStyle::ThreeChip,
            perf_pause_queue: false,
            perf_auto_pause: true,
            perf_auto_pilot: false,
            collapsed_thread_groups: Vec::new(),
            setup_other_tools_open: false,
            linear_filter_menu_open: false,
            linear_assignee_filter: default_linear_assignee_filter(),
            inspector_switcher_open: false,
            artifact_view_mode: ArtifactViewMode::Read,
            selected_audit_suggestions: Vec::new(),
            blocked_card_task_id: None,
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
            claude_agent_enabled: true,
            reveal_linear_key: false,
            reveal_slack_token: false,
            linear_initiative_filter: None,
            linear_project_filter: None,
            collapsed_diff_files: Vec::new(),
            guide_unranked_open: false,
            guide_skip_open: false,
            impact_zoom_pct: default_impact_zoom_pct(),
            card_autonomy_overrides: HashMap::new(),
            perf_show_cpu: true,
            perf_show_gpu: true,
            perf_show_ram: true,
            revoked_approvals: Vec::new(),
            provider_model_idx: HashMap::new(),
            setup_effort_overrides: HashMap::new(),
            history_tasks: Vec::new(),
            failed_tasks: Vec::new(),
            dismissed_deck_keys: Vec::new(),
            task_notes: HashMap::new(),
            read_only: false,
            state_rev: 1,
            projects: Vec::new(),
            repo_indexes: Vec::new(),
            workers: Vec::new(),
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
            decision_chats: HashMap::new(),
            native: NativeState::default(),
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
            linear_summary: "0 in review".to_string(),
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
        self.status_toast = Some(message.into());
        self.status_toast_variant = variant;
        self.status_toast_auto_fix = auto_fix;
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

    pub fn clear_toast(&mut self) {
        self.status_toast = None;
        self.status_toast_variant = ToastVariant::Info;
        self.status_toast_auto_fix = true;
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
        let active_decision = self
            .selected_deck_card()
            .and_then(|c| c.decision_id);
        projected
            .decision_chats
            .retain(|did, _| active_decision.as_deref() == Some(did.as_str()));
        projected
    }

    pub fn project_name_for(&self, project_id: Option<&str>) -> Option<String> {
        let pid = project_id.map(str::trim).filter(|s| !s.is_empty())?;
        if pid == NO_REPO_PROJECT_ID {
            return Some("No repo".to_string());
        }
        if let Some(proj) = self
            .projects
            .iter()
            .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
        {
            return Some(proj.name.clone());
        }
        Some(pid.to_string())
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

    /// Effective selected target project for the read-only/audit card override row.
    /// Returns `None` for repo-less, or `Some(project_id)` for a repository.
    pub fn effective_audit_target_project_id(
        &self,
        source_task: &OrchTask,
        selected_actions: &[&roger_protocol::OrchSuggestedAction],
    ) -> Option<String> {
        if let Some(ov) = self.audit_target_project_override.as_deref() {
            return if ov.is_empty() || ov == NO_REPO_PROJECT_ID {
                None
            } else {
                Some(ov.to_string())
            };
        }
        if selected_actions.len() == 1 {
            if let Some(pid) = selected_actions[0]
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(pid.to_string());
            }
        }
        source_task
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn resolve_target_project_label(&self, project_id: &str) -> String {
        self.projects
            .iter()
            .find(|p| p.id == project_id || p.name.eq_ignore_ascii_case(project_id))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| project_id.to_string())
    }

    pub fn planet_names(&self) -> Vec<String> {
        if !self.projects.is_empty() {
            return self
                .projects
                .iter()
                .take(5)
                .map(|p| p.name.clone())
                .collect();
        }
        if self.connection.is_demo() {
            return PLANET_NAMES.iter().map(|s| (*s).to_string()).collect();
        }
        vec!["Workspace".to_string()]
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

    pub fn permission_for_task(&self, task_id: &str) -> Option<&PermissionRequestEvent> {
        self.pending_permissions.iter().find(|p| {
            p.chat_id == task_id
                || p.chat_id.contains(task_id)
                || self
                    .task_by_id(task_id)
                    .is_some_and(|t| !t.title.is_empty() && p.title == t.title)
        })
    }

    fn block_if_read_only(&mut self, action_label: &str) -> bool {
        if !self.connection.is_demo() && self.read_only {
            self.status_toast = Some(format!(
                "Read-only mode blocked {action_label} — launch with --writable to mutate live state"
            ));
            self.bump_rev();
            return true;
        }
        false
    }

    pub fn deck_cards(&self) -> Vec<DeckCard> {
        let task_map: HashMap<&str, &OrchTask> =
            self.tasks.iter().map(|t| (t.id.as_str(), t)).collect();
        let mut entries: Vec<(u8, i64, String, String, DeckCard)> = Vec::new();

        for decision in &self.decisions {
            if decision.status != "pending" {
                continue;
            }
            let kind = match decision.kind.as_str() {
                "plan" => DeckCardKind::Plan,
                "decision" => DeckCardKind::Decision,
                _ => continue,
            };
            let task = task_map.get(decision.task_id.as_str()).copied();
            // why: stale pending plan/decision cards must not pull live or blocked threads into the deck.
            if let Some(t) = task {
                if t.is_blocked() || t.status.is_live() {
                    continue;
                }
            }
            let ticket_number = task.map_or(0, |t| t.ticket_number);
            let title = if !decision.title.is_empty() {
                decision.title.clone()
            } else {
                task.map(|t| t.title.clone()).unwrap_or_default()
            };
            let subtitle = if !decision.question.is_empty() {
                decision.question.clone()
            } else {
                task.map(|t| t.title.clone()).unwrap_or_default()
            };
            let summary = if !decision.summary.is_empty() {
                decision.summary.clone()
            } else {
                task.map(|t| t.latest_summary.clone()).unwrap_or_default()
            };

            let card = DeckCard {
                id: decision.id.clone(),
                kind,
                task_id: decision.task_id.clone(),
                ticket_number,
                decision_id: Some(decision.id.clone()),
                title,
                subtitle,
                summary,
            };
            entries.push((
                kind.sort_rank(),
                ticket_number,
                decision.created_at.clone(),
                decision.id.clone(),
                card,
            ));
        }

        for task in &self.tasks {
            if task.acknowledged_at.is_some() {
                continue;
            }
            if task.status == OrchTaskStatus::NeedsApproval {
                let card_id = format!("permission:{}", task.id);
                let card = DeckCard {
                    id: card_id.clone(),
                    kind: DeckCardKind::Permission,
                    task_id: task.id.clone(),
                    ticket_number: task.ticket_number,
                    decision_id: None,
                    title: task.title.clone(),
                    subtitle: task
                        .current_activity
                        .clone()
                        .unwrap_or_else(|| "Permission request".to_string()),
                    summary: task.latest_summary.clone(),
                };
                entries.push((
                    DeckCardKind::Permission.sort_rank(),
                    task.ticket_number,
                    task.created_at.clone(),
                    card_id,
                    card,
                ));
                continue;
            }
            let is_audit_candidate = task.status == OrchTaskStatus::Completed
                && task.merged_at.is_none()
                && !task.changed_code;
            if is_audit_candidate {
                let card_id = format!("audit:{}", task.id);
                let card = DeckCard {
                    id: card_id.clone(),
                    kind: DeckCardKind::Audit,
                    task_id: task.id.clone(),
                    ticket_number: task.ticket_number,
                    decision_id: None,
                    title: task.title.clone(),
                    subtitle: "Read-only".to_string(),
                    summary: task.latest_summary.clone(),
                };
                entries.push((
                    DeckCardKind::Audit.sort_rank(),
                    task.ticket_number,
                    task.created_at.clone(),
                    card_id,
                    card,
                ));
                continue;
            }
            let is_review_candidate = task.status == OrchTaskStatus::ReadyToShip
                || (task.status == OrchTaskStatus::Completed && task.merged_at.is_none());
            if !is_review_candidate {
                continue;
            }
            let card_id = format!("review:{}", task.id);
            let card = DeckCard {
                id: card_id.clone(),
                kind: DeckCardKind::Review,
                task_id: task.id.clone(),
                ticket_number: task.ticket_number,
                decision_id: None,
                title: task.title.clone(),
                subtitle: task.branch.clone().unwrap_or_else(|| match task.status {
                    OrchTaskStatus::Completed => "Completed".to_string(),
                    _ => "Ready to ship".to_string(),
                }),
                summary: task.latest_summary.clone(),
            };
            entries.push((
                DeckCardKind::Review.sort_rank(),
                task.ticket_number,
                task.created_at.clone(),
                card_id,
                card,
            ));
        }

        if let Some(blocked_id) = &self.blocked_card_task_id {
            if let Some(task) = task_map.get(blocked_id.as_str()).copied() {
                let card_id = format!("blocked:{}", task.id);
                let card = DeckCard {
                    id: card_id.clone(),
                    kind: DeckCardKind::Blocked,
                    task_id: task.id.clone(),
                    ticket_number: task.ticket_number,
                    decision_id: None,
                    title: task.title.clone(),
                    subtitle: task
                        .block_note
                        .clone()
                        .unwrap_or_else(|| "Waiting for blocker".to_string()),
                    summary: task.goal.clone(),
                };
                entries.push((
                    DeckCardKind::Blocked.sort_rank(),
                    task.ticket_number,
                    task.created_at.clone(),
                    card_id,
                    card,
                ));
            }
        }

        entries.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        });

        entries.into_iter().map(|(_, _, _, _, card)| card).collect()
    }

    pub fn selected_deck_card(&self) -> Option<DeckCard> {
        let cards = self.deck_cards();
        if cards.is_empty() {
            return None;
        }
        let idx = self.selected_deck_index.min(cards.len() - 1);
        cards.into_iter().nth(idx)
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

    pub fn selected_task(&self) -> Option<&OrchTask> {
        let id = self.selected_task_id.as_deref()?;
        self.task_by_id(id)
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

    fn refresh_linear_summary(&mut self) {
        let in_review = self.in_review_count();
        if self.connection.is_demo() {
            self.linear_summary = format!("{in_review} in review · 3 Linear");
        } else if !self.linear_issues.is_empty() {
            self.linear_summary = format!(
                "{in_review} in review · {} Linear",
                self.linear_issues.len()
            );
        } else {
            self.linear_summary = format!("{in_review} in review");
        }
    }

    fn restore_dismissed_task(&mut self, task_id: &str) {
        if let Some(pos) = self.dismissed_deck_keys.iter().position(|k| k == task_id) {
            self.dismissed_deck_keys.remove(pos);
            for decision in &mut self.decisions {
                if decision.task_id == task_id && decision.status == "dismissed" {
                    decision.status = "pending".to_string();
                }
            }
            if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                if task.acknowledged_at.as_deref() == Some("dismissed") {
                    task.acknowledged_at = None;
                }
            }
        }
    }

    fn demo_project_prefix(&self) -> &'static str {
        let proj = self
            .selected_project
            .as_deref()
            .or_else(|| self.chat.as_ref().and_then(|c| c.project_id.as_deref()));
        match proj {
            Some(NO_REPO_PROJECT_ID) => "RES",
            Some("Checkout API") => "API",
            Some("Delivery Map") => "MAP",
            Some("Stock Counter") => "STK",
            Some("Brand Kit") => "KIT",
            _ => "PFS",
        }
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
        if next_status == OrchStandaloneChatStatus::Discarded {
            let next_after = if self.active_standalone_chat_id.as_deref() == Some(chat_id.as_str())
            {
                next_standalone_chat_after_discard(&self.standalone_chats, &chat_id)
            } else {
                self.active_standalone_chat_id.clone()
            };
            self.standalone_chats.retain(|c| c.id != chat_id);
            self.active_standalone_chat_id = next_after;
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
        }
    }

    /// Resolves any pending decisions/plans for a task when a new follow-up turn starts,
    /// matching Roger's `resolvePendingDecisionsForNewTurn`. Plan/results cards receive
    /// `outcome = "revise"` so an unapproved plan is never promoted to building.
    pub fn resolve_pending_decisions_for_new_turn(
        &mut self,
        task_id: &str,
        answer: Option<&str>,
    ) -> bool {
        let mut changed = false;
        for decision in &mut self.decisions {
            if decision.task_id == task_id && decision.status == "pending" {
                changed = true;
                decision.status = "resolved".to_string();
                if decision.kind == "plan" || decision.kind == "results" {
                    decision.outcome = Some("revise".to_string());
                }
                if let Some(ans) = answer {
                    let trimmed = ans.trim();
                    if !trimmed.is_empty() {
                        decision.answer = Some(trimmed.to_string());
                    }
                }
                if decision.resolved_at.is_none() {
                    decision.resolved_at = Some("just now".to_string());
                }
            }
        }
        if changed {
            self.clamp_deck_selection();
        }
        changed
    }

    /// Returns IDs of tasks that need user attention, excluding live tasks with stale
    /// pending plan/decision cards.
    pub fn needs_attention_task_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        let mut push_unique = |tid: String| {
            if !ids.contains(&tid) {
                ids.push(tid);
            }
        };
        for task in &self.tasks {
            if task.is_blocked() {
                continue;
            }
            if matches!(
                task.status,
                OrchTaskStatus::NeedsDecision
                    | OrchTaskStatus::NeedsApproval
                    | OrchTaskStatus::ReadyToShip
            ) || (task.status == OrchTaskStatus::Completed
                && task.merged_at.is_none()
                && task.acknowledged_at.is_none())
            {
                push_unique(task.id.clone());
            }
        }
        for decision in &self.decisions {
            if decision.status != "pending" {
                continue;
            }
            let task = self.task_by_id(&decision.task_id);
            if task.is_some_and(|t| t.is_blocked() || t.status.is_live()) {
                continue;
            }
            push_unique(decision.task_id.clone());
        }
        ids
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

    pub fn clamp_deck_selection(&mut self) {
        let cards = self.deck_cards();
        if cards.is_empty() {
            self.selected_deck_index = 0;
        } else if self.selected_deck_index >= cards.len() {
            self.selected_deck_index = cards.len() - 1;
        }
    }

    fn sync_task_to_selected_deck(&mut self) {
        let cards = self.deck_cards();
        if cards.is_empty() {
            self.selected_deck_index = 0;
            return;
        }
        let idx = self.selected_deck_index.min(cards.len() - 1);
        self.selected_deck_index = idx;
        self.selected_task_id = Some(cards[idx].task_id.clone());
    }

    fn decision_options(decision: &OrchDecision) -> Vec<&OrchDecisionOption> {
        if !decision.options.is_empty() {
            decision.options.iter().collect()
        } else {
            decision
                .questions
                .iter()
                .flat_map(|q| q.options.iter())
                .collect()
        }
    }

    fn ensure_default_option(&mut self, decision: &OrchDecision) {
        if decision.status != "pending" || self.selected_options.contains_key(&decision.id) {
            return;
        }
        let options = Self::decision_options(decision);
        if let Some(opt) = options
            .iter()
            .find(|o| o.recommended)
            .or_else(|| options.first())
        {
            self.selected_options
                .insert(decision.id.clone(), opt.id.clone());
        }
    }

    pub fn apply_action(&mut self, action: UiAction) -> Option<BackendEffect> {
        let effect = self.apply_action_inner(action);
        self.bump_rev();
        effect
    }

    fn apply_action_inner(&mut self, action: UiAction) -> Option<BackendEffect> {
        match action {
            UiAction::NoOp => None,
            UiAction::FocusComposer => {
                self.active_input = TextInputTarget::Launcher;
                None
            }
            UiAction::FocusInput(target) => {
                self.active_input = target;
                None
            }
            UiAction::TypeText(text) => {
                match self.active_input {
                    TextInputTarget::Launcher => self.composer_text.push_str(&text),
                    TextInputTarget::CardNote => {
                        self.card_note_text.push_str(&text);
                        self.plan_note.push_str(&text);
                    }
                    TextInputTarget::Discuss => self.discuss_input_text.push_str(&text),
                    TextInputTarget::Inspector => self.inspector_input_text.push_str(&text),
                    TextInputTarget::SettingsSearch => {
                        self.settings_search_text.push_str(&text);
                        self.settings_search.push_str(&text);
                    }
                    TextInputTarget::CustomDecision => self.custom_decision_text.push_str(&text),
                }
                None
            }
            UiAction::InputChanged { id, text } => {
                if id == "launcher-input" {
                    self.composer_text = text;
                }
                None
            }
            UiAction::Ui(_)
            | UiAction::Drag(_)
            | UiAction::Drop { .. } => None,
            UiAction::DropFiles { paths, .. } => Some(BackendEffect::AttachFiles(paths)),
            UiAction::BackspaceInput => {
                match self.active_input {
                    TextInputTarget::Launcher => {
                        self.composer_text.pop();
                    }
                    TextInputTarget::CardNote => {
                        self.card_note_text.pop();
                        self.plan_note.pop();
                    }
                    TextInputTarget::Discuss => {
                        self.discuss_input_text.pop();
                    }
                    TextInputTarget::Inspector => {
                        self.inspector_input_text.pop();
                    }
                    TextInputTarget::SettingsSearch => {
                        self.settings_search_text.pop();
                        self.settings_search.pop();
                    }
                    TextInputTarget::CustomDecision => {
                        self.custom_decision_text.pop();
                    }
                }
                None
            }
            UiAction::SubmitActiveInput => match self.active_input {
                TextInputTarget::Launcher => self.apply_action(UiAction::SubmitComposer),
                TextInputTarget::CardNote => {
                    let note = if !self.card_note_text.trim().is_empty() {
                        self.card_note_text.trim().to_string()
                    } else {
                        self.plan_note.trim().to_string()
                    };
                    if !note.is_empty() {
                        if self.block_if_read_only("sending thread note") {
                            return None;
                        }
                        let tid = self
                            .selected_deck_card()
                            .map(|c| c.task_id)
                            .or_else(|| self.selected_task_id.clone());
                        let mut live_effect = None;
                        if let Some(task_id) = tid {
                            self.task_notes
                                .entry(task_id.clone())
                                .or_default()
                                .push(note.clone());
                            let act = format!("Note: {note}");
                            self.live_activity.insert(task_id.clone(), act.clone());
                            if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                                task.current_activity = Some(act);
                            }
                            if self.connection.is_live() {
                                live_effect = Some(BackendEffect::SendTaskMessage {
                                    task_id,
                                    content: note.clone(),
                                });
                            }
                        }
                        self.card_note_text.clear();
                        self.plan_note.clear();
                        self.status_toast = Some("Note sent to thread".to_string());
                        return live_effect;
                    }
                    None
                }
                TextInputTarget::Discuss => {
                    let prompt = self.discuss_input_text.trim().to_string();
                    self.discuss_input_text.clear();
                    if !prompt.is_empty() {
                        return self.apply_action_inner(UiAction::AskDiscussPrompt(prompt));
                    }
                    None
                }
                TextInputTarget::Inspector => {
                    let text = self.inspector_input_text.trim().to_string();
                    self.inspector_input_text.clear();
                    if !text.is_empty() {
                        if self.block_if_read_only("sending follow-up") {
                            return None;
                        }
                        let tid = self
                            .inspector_task_id
                            .clone()
                            .or_else(|| self.selected_task_id.clone());
                        let mut live_effect = None;
                        if let Some(task_id) = tid {
                            self.task_notes
                                .entry(task_id.clone())
                                .or_default()
                                .push(text.clone());
                            let act = format!("Follow-up: {text}");
                            self.live_activity.insert(task_id.clone(), act.clone());
                            if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                                task.current_activity = Some(act);
                            }
                            if self.connection.is_live() {
                                live_effect = Some(BackendEffect::SendTaskMessage {
                                    task_id,
                                    content: text.clone(),
                                });
                            }
                        }
                        self.status_toast = Some("Follow-up sent".to_string());
                        return live_effect;
                    }
                    None
                }
                TextInputTarget::CustomDecision => {
                    if !self.custom_decision_text.trim().is_empty() {
                        self.status_toast = Some("Custom instruction saved".to_string());
                    }
                    None
                }
                TextInputTarget::SettingsSearch => None,
            },
            UiAction::SelectTask(task_id) => {
                self.restore_dismissed_task(&task_id);
                self.selected_task_id = Some(task_id.clone());
                let cards = self.deck_cards();
                if let Some(idx) = cards.iter().position(|c| c.task_id == task_id) {
                    if self.selected_deck_index != idx {
                        self.plan_step = 0;
                    }
                    self.selected_deck_index = idx;
                }
                None
            }
            UiAction::SelectDeckIndex(index) => {
                self.plan_step = 0;
                self.decision_discuss_open = false;
                self.action_in_repo_menu_open = false;
                self.audit_target_repo_menu_open = false;
                self.audit_target_project_override = None;
                let cards = self.deck_cards();
                if cards.is_empty() {
                    self.selected_deck_index = 0;
                } else {
                    self.selected_deck_index = index.min(cards.len() - 1);
                    self.selected_task_id = Some(cards[self.selected_deck_index].task_id.clone());
                }
                None
            }
            UiAction::PrevDeckCard => {
                self.plan_step = 0;
                self.decision_discuss_open = false;
                self.action_in_repo_menu_open = false;
                self.audit_target_repo_menu_open = false;
                self.audit_target_project_override = None;
                let cards = self.deck_cards();
                if !cards.is_empty() {
                    self.selected_deck_index = self.selected_deck_index.saturating_sub(1);
                    self.selected_task_id = Some(cards[self.selected_deck_index].task_id.clone());
                } else {
                    self.selected_deck_index = 0;
                }
                None
            }
            UiAction::NextDeckCard => {
                self.plan_step = 0;
                self.decision_discuss_open = false;
                self.action_in_repo_menu_open = false;
                self.audit_target_repo_menu_open = false;
                self.audit_target_project_override = None;
                let cards = self.deck_cards();
                if !cards.is_empty() {
                    self.selected_deck_index = (self.selected_deck_index + 1).min(cards.len() - 1);
                    self.selected_task_id = Some(cards[self.selected_deck_index].task_id.clone());
                } else {
                    self.selected_deck_index = 0;
                }
                None
            }
            UiAction::DismissDeckCard(card_id) => {
                let mut dismissed = false;
                let mut dismissed_task_id: Option<String> = None;
                if let Some(decision) = self.decisions.iter_mut().find(|d| d.id == card_id) {
                    decision.status = "dismissed".to_string();
                    dismissed_task_id = Some(decision.task_id.clone());
                    dismissed = true;
                } else if let Some(blocked_id) = card_id.strip_prefix("blocked:") {
                    if self.blocked_card_task_id.as_deref() == Some(blocked_id) {
                        self.blocked_card_task_id = None;
                        dismissed = true;
                    }
                } else {
                    let target_task_id = card_id
                        .strip_prefix("review:")
                        .or_else(|| card_id.strip_prefix("permission:"))
                        .or_else(|| card_id.strip_prefix("audit:"))
                        .unwrap_or(&card_id);
                    if let Some(task) = self.tasks.iter_mut().find(|t| t.id == target_task_id) {
                        task.acknowledged_at = Some("dismissed".to_string());
                        dismissed_task_id = Some(task.id.clone());
                        dismissed = true;
                    }
                }
                if let Some(tid) = dismissed_task_id {
                    if !self.dismissed_deck_keys.contains(&tid) {
                        self.dismissed_deck_keys.push(tid);
                    }
                }
                if dismissed {
                    self.plan_step = 0;
                    self.action_in_repo_menu_open = false;
                    self.audit_target_repo_menu_open = false;
                    self.audit_target_project_override = None;
                    self.status_toast = Some("Card dismissed".to_string());
                    self.sync_task_to_selected_deck();
                }
                None
            }
            UiAction::SelectDecisionOption {
                decision_id,
                option_id,
            } => {
                self.selected_options.insert(decision_id, option_id);
                None
            }
            UiAction::ApproveDecision { decision_id } => {
                if self.block_if_read_only("approving decision") {
                    return None;
                }
                let chosen_option_id = self.selected_options.get(&decision_id).cloned().or_else(
                    || {
                        self.decision_by_id(&decision_id).and_then(|d| {
                            let opts = Self::decision_options(d);
                            opts.iter()
                                .find(|o| o.recommended)
                                .or_else(|| opts.first())
                                .map(|o| o.id.clone())
                        })
                    },
                );

                let mut resolved_answer = "Approved".to_string();
                let mut toast_title = decision_id.clone();
                let mut target_task_id: Option<String> = None;

                if let Some(decision) = self.decisions.iter_mut().find(|d| d.id == decision_id) {
                    if let Some(ref opt_id) = chosen_option_id {
                        let opts = Self::decision_options(decision);
                        if let Some(opt) = opts.into_iter().find(|o| o.id == *opt_id) {
                            resolved_answer = opt.label.clone();
                        }
                    }
                    if !decision.title.is_empty() {
                        toast_title = decision.title.clone();
                    }
                    decision.status = "resolved".to_string();
                    decision.answer = Some(resolved_answer.clone());
                    decision.outcome = Some("approved".to_string());
                    decision.resolved_at = Some("just now".to_string());
                    target_task_id = Some(decision.task_id.clone());
                }

                if let Some(task_id) = target_task_id {
                    if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                        if matches!(
                            task.status,
                            OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
                        ) || task.work_stage == "plan"
                        {
                            let activity = format!("Resuming with: {resolved_answer}");
                            task.status = OrchTaskStatus::Running;
                            task.work_stage = "implement".to_string();
                            task.current_activity = Some(activity.clone());
                            self.live_activity.insert(task.id.clone(), activity);
                        }
                    }
                }

                self.status_toast = Some(format!("Approved: {toast_title}"));
                self.sync_task_to_selected_deck();

                Some(BackendEffect::ResolveDecision {
                    decision_id,
                    body: ResolveDecisionBody {
                        answer: Some(resolved_answer),
                        option_id: chosen_option_id,
                        action: Some("approve".to_string()),
                        resume: Some(true),
                    },
                })
            }
            UiAction::ReviseDecision { decision_id } => {
                if self.block_if_read_only("revising decision") {
                    return None;
                }
                let note = {
                    let card_trimmed = self.card_note_text.trim();
                    let plan_trimmed = self.plan_note.trim();
                    if !card_trimmed.is_empty() {
                        let text = card_trimmed.to_string();
                        self.card_note_text.clear();
                        self.plan_note.clear();
                        text
                    } else if !plan_trimmed.is_empty() {
                        let text = plan_trimmed.to_string();
                        self.card_note_text.clear();
                        self.plan_note.clear();
                        text
                    } else {
                        let trimmed = self.composer_text.trim();
                        if trimmed.is_empty() {
                            "Request revisions".to_string()
                        } else {
                            let text = trimmed.to_string();
                            self.composer_text.clear();
                            text
                        }
                    }
                };
                let chosen_option_id = self.selected_options.get(&decision_id).cloned();
                let mut toast_title = decision_id.clone();
                let mut target_task_id: Option<String> = None;

                if let Some(decision) = self.decisions.iter_mut().find(|d| d.id == decision_id) {
                    if !decision.title.is_empty() {
                        toast_title = decision.title.clone();
                    }
                    decision.status = "resolved".to_string();
                    decision.answer = Some(note.clone());
                    decision.outcome = Some("revise".to_string());
                    decision.resolved_at = Some("just now".to_string());
                    target_task_id = Some(decision.task_id.clone());
                }

                if let Some(task_id) = target_task_id {
                    if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                        if matches!(
                            task.status,
                            OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
                        ) || task.work_stage == "plan"
                        {
                            let activity = "Revising plan from feedback".to_string();
                            task.status = OrchTaskStatus::Running;
                            task.work_stage = "implement".to_string();
                            task.current_activity = Some(activity.clone());
                            self.live_activity.insert(task.id.clone(), activity);
                        }
                    }
                }

                self.status_toast = Some(format!("Requested revision: {toast_title}"));
                self.sync_task_to_selected_deck();

                Some(BackendEffect::ResolveDecision {
                    decision_id,
                    body: ResolveDecisionBody {
                        answer: Some(note),
                        option_id: chosen_option_id,
                        action: Some("revise".to_string()),
                        resume: Some(true),
                    },
                })
            }
            UiAction::ToggleAutonomous => {
                self.autonomous_mode = !self.autonomous_mode;
                self.status_toast = Some(if self.autonomous_mode {
                    "Autonomous mode enabled".to_string()
                } else {
                    "Autonomous mode disabled".to_string()
                });
                None
            }
            UiAction::SetTheme(mode) => {
                self.theme = mode;
                self.theme_system = false;
                if mode == ThemeMode::Light && self.canvas_style == CanvasStyle::Orbit25 {
                    self.canvas_style = CanvasStyle::Orbit25Light;
                } else if mode == ThemeMode::Dark && self.canvas_style == CanvasStyle::Orbit25Light {
                    self.canvas_style = CanvasStyle::Orbit25;
                }
                None
            }
            UiAction::SetThemeSystem => {
                self.theme_system = true;
                self.theme = ThemeMode::Dark;
                if self.canvas_style == CanvasStyle::Orbit25Light {
                    self.canvas_style = CanvasStyle::Orbit25;
                }
                None
            }
            UiAction::SetAccent(accent) => {
                self.accent = accent;
                None
            }
            UiAction::CycleTheme => {
                self.theme = self.theme.toggle();
                self.theme_system = false;
                if self.theme == ThemeMode::Light && self.canvas_style == CanvasStyle::Orbit25 {
                    self.canvas_style = CanvasStyle::Orbit25Light;
                } else if self.theme == ThemeMode::Dark
                    && self.canvas_style == CanvasStyle::Orbit25Light
                {
                    self.canvas_style = CanvasStyle::Orbit25;
                }
                None
            }
            UiAction::CycleAccent => {
                self.accent = self.accent.cycle();
                None
            }
            UiAction::ReloadTokens => {
                self.set_info_toast("Reloading design tokens");
                Some(BackendEffect::ReloadTokens)
            }
            UiAction::ReloadViews => {
                self.set_info_toast("Reloading views");
                Some(BackendEffect::ReloadViews)
            }
            UiAction::ReloadDevBackend => {
                if matches!(
                    self.dev_backend_status.state,
                    DevBackendState::Building | DevBackendState::Reloading
                ) {
                    return None;
                }
                self.dev_backend_status.state = match self.dev_backend_status {
                    DevBackendStatus {
                        target: DevBuildTarget::App,
                        state: DevBackendState::Stale,
                        ..
                    } => DevBackendState::Reloading,
                    _ => DevBackendState::Building,
                };
                self.dev_backend_status.error = None;
                Some(BackendEffect::ReloadDevBackend)
            }
            UiAction::ComposerInput(text) => {
                self.composer_text = text;
                None
            }
            UiAction::SubmitComposer => {
                let content = self.composer_text.trim().to_string();
                self.composer_text.clear();
                if content.is_empty() {
                    return None;
                }
                if self.block_if_read_only("dispatching message") {
                    self.composer_text = content;
                    return None;
                }
                self.dispatched_messages.push(content.clone());

                if self.connection.is_demo() {
                    let is_no_repo = self.selected_project.as_deref() == Some(NO_REPO_PROJECT_ID);
                    let next_ticket = self
                        .tasks
                        .iter()
                        .map(|t| t.ticket_number)
                        .max()
                        .unwrap_or(200)
                        + 1;
                    let prefix = self.demo_project_prefix();
                    let work_key = format!("{prefix}-{next_ticket}");
                    let task_id = format!("otask_demo_{next_ticket}");
                    let activity = if is_no_repo {
                        "Researching (no repo) · Claude Haiku 5.5 (Medium)".to_string()
                    } else {
                        "Building · Claude Haiku 5.5 (Medium)".to_string()
                    };
                    let project_id = if is_no_repo {
                        None
                    } else {
                        self.selected_project
                            .clone()
                            .or_else(|| self.chat.as_ref().and_then(|c| c.project_id.clone()))
                    };
                    let task = OrchTask {
                        id: task_id.clone(),
                        ticket_number: next_ticket,
                        title: content.clone(),
                        goal: content,
                        status: OrchTaskStatus::Running,
                        project_id,
                        branch: if is_no_repo {
                            None
                        } else {
                            Some(format!("roger/{}-{next_ticket}", prefix.to_ascii_lowercase()))
                        },
                        base_branch: if is_no_repo {
                            None
                        } else {
                            Some("main".to_string())
                        },
                        worktree_path: None,
                        agent_id: "claude".to_string(),
                        model: "Claude Haiku 5.5 (Medium)".to_string(),
                        work_key: Some(work_key.clone()),
                        latest_summary: if is_no_repo {
                            "Dispatched repo-less research thread from demo composer.".to_string()
                        } else {
                            "Dispatched from local demo composer.".to_string()
                        },
                        current_activity: Some(activity.clone()),
                        error: None,
                        suggested_actions: Vec::new(),
                        merge_queued: false,
                        merge_in_progress: false,
                        merged_at: None,
                        acknowledged_at: None,
                        work_stage: if is_no_repo {
                            "research".to_string()
                        } else {
                            "implement".to_string()
                        },
                        blocked_by: Vec::new(),
                        block_note: None,
                        changed_code: false,
                        parent_task_id: None,
                        source_task_ids: Vec::new(),
                        unfinished_subthreads: if is_no_repo { 0 } else { 1 },
                        autonomy_mode: if self.autonomous_mode {
                            AutonomyMode::Full
                        } else {
                            AutonomyMode::Off
                        },
                        node_id: None,
                        node_name: None,
                        created_at: "just now".to_string(),
                        updated_at: "just now".to_string(),
                    };
                    self.live_activity.insert(task_id.clone(), activity);
                    self.tasks.push(task);
                    self.selected_task_id = Some(task_id);
                    self.status_toast = Some(if is_no_repo {
                        format!("Dispatched repo-less research [{work_key}]")
                    } else {
                        format!("Dispatched [{work_key}]")
                    });
                    None
                } else {
                    let wire_content = self.with_target_project_prompt(&content);
                    self.status_toast = Some("Sent to Roger orchestrator".to_string());
                    Some(BackendEffect::SendLauncherMessage {
                        chat_id: self.chat.as_ref().map(|c| c.id.clone()),
                        content: wire_content,
                    })
                }
            }
            UiAction::SelectSidebarFilter(filter) => {
                self.sidebar_filter = filter;
                None
            }
            UiAction::ToggleQuickEntry => {
                self.view_mode = match self.view_mode {
                    ViewMode::Main => ViewMode::QuickEntry,
                    ViewMode::QuickEntry => ViewMode::Main,
                };
                Some(BackendEffect::ToggleQuickEntry)
            }
            UiAction::SetPlanStep(step) => {
                self.plan_step = step;
                None
            }
            UiAction::ToggleThreadsDock => {
                self.threads_dock_expanded = !self.threads_dock_expanded;
                if !self.threads_dock_expanded {
                    self.perf_popover_open = false;
                    self.slack_panel_open = false;
                }
                None
            }
            UiAction::SetCanvasMode(mode) => {
                self.canvas_mode = mode;
                if mode == CanvasMode::Cards {
                    self.sync_task_to_selected_deck();
                } else if mode == CanvasMode::Orbit25
                    && !matches!(
                        self.canvas_style,
                        CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
                    )
                {
                    self.canvas_style = if self.theme == ThemeMode::Light {
                        CanvasStyle::Orbit25Light
                    } else {
                        CanvasStyle::Orbit25
                    };
                }
                None
            }
            UiAction::SetCanvasStyle(style) => {
                self.canvas_style = style;
                match style {
                    CanvasStyle::Orbit25Light => {
                        self.canvas_mode = CanvasMode::Orbit25;
                        self.theme = ThemeMode::Light;
                        self.theme_system = false;
                    }
                    CanvasStyle::Orbit25 => {
                        self.canvas_mode = CanvasMode::Orbit25;
                        self.theme = ThemeMode::Dark;
                        self.theme_system = false;
                    }
                    CanvasStyle::Network | CanvasStyle::Classic => {
                        self.canvas_mode = CanvasMode::Cards;
                        self.sync_task_to_selected_deck();
                    }
                }
                None
            }
            UiAction::PlanNoteInput(txt) => {
                self.card_note_text = txt.clone();
                self.plan_note = txt;
                None
            }
            UiAction::OpenSettings(section) => {
                self.setup_open = false;
                self.perf_popover_open = false;
                self.repos_popover_open = false;
                self.repo_popover_open = false;
                self.slack_panel_open = false;
                self.linear_pane_open = false;
                self.linear_filter_menu_open = false;
                self.inspector_switcher_open = false;
                self.active_input = TextInputTarget::Launcher;
                self.settings_open = true;
                self.settings_section = section;
                None
            }
            UiAction::CloseSettings => {
                self.settings_open = false;
                self.active_input = TextInputTarget::Launcher;
                None
            }
            UiAction::SelectSettingsSection(section) => {
                self.settings_section = section;
                None
            }
            UiAction::ToggleSettingBool(key) => {
                if self.block_if_read_only("updating settings") {
                    return None;
                }
                let patch = match key.as_str() {
                    "auto_resume_threads" => {
                        self.auto_resume_threads = !self.auto_resume_threads;
                        Some(json!({ "auto_resume_threads": self.auto_resume_threads }))
                    }
                    "auto_plan_explainer" => {
                        self.auto_plan_explainer = !self.auto_plan_explainer;
                        Some(json!({ "auto_generate_plan_explainer_video": self.auto_plan_explainer }))
                    }
                    "send_with_cmd_enter" => {
                        self.send_with_cmd_enter = !self.send_with_cmd_enter;
                        Some(json!({ "send_with_cmd_enter": self.send_with_cmd_enter }))
                    }
                    "auto_switch_limit" => {
                        self.auto_switch_limit = !self.auto_switch_limit;
                        Some(json!({ "auto_switch_on_provider_limit": self.auto_switch_limit }))
                    }
                    "compute_caps_enabled" => {
                        self.compute_caps_enabled = !self.compute_caps_enabled;
                        Some(json!({ "compute_caps_enabled": self.compute_caps_enabled }))
                    }
                    "perf_pause_queue" => {
                        self.perf_pause_queue = !self.perf_pause_queue;
                        Some(json!({ "compute_queue_paused": self.perf_pause_queue }))
                    }
                    "perf_auto_pause" => {
                        self.perf_auto_pause = !self.perf_auto_pause;
                        Some(json!({ "compute_auto_pause_enabled": self.perf_auto_pause }))
                    }
                    "perf_auto_pilot" => {
                        self.perf_auto_pilot = !self.perf_auto_pilot;
                        Some(json!({ "ticket_manager_autopilot": self.perf_auto_pilot }))
                    }
                    _ => None,
                };
                if self.connection.is_live() {
                    return patch.map(|p| BackendEffect::PatchSettings { patch: p });
                }
                None
            }
            UiAction::ToggleClaudeAgent => {
                self.claude_agent_enabled = !self.claude_agent_enabled;
                self.status_toast = Some(if self.claude_agent_enabled {
                    "Claude Code enabled".to_string()
                } else {
                    "Claude Code disabled".to_string()
                });
                None
            }
            UiAction::ToggleLinearKeyReveal => {
                self.reveal_linear_key = !self.reveal_linear_key;
                None
            }
            UiAction::ToggleSlackTokenReveal => {
                self.reveal_slack_token = !self.reveal_slack_token;
                None
            }
            UiAction::ToggleLinearInitiative(val) => {
                if self.linear_initiative_filter.as_deref() == Some(val.as_str()) {
                    self.linear_initiative_filter = None;
                } else {
                    self.linear_initiative_filter = Some(val);
                }
                None
            }
            UiAction::ToggleLinearProject(val) => {
                if self.linear_project_filter.as_deref() == Some(val.as_str()) {
                    self.linear_project_filter = None;
                } else {
                    self.linear_project_filter = Some(val);
                }
                None
            }
            UiAction::ToggleDiffFile(path) => {
                if let Some(pos) = self.collapsed_diff_files.iter().position(|p| p == &path) {
                    self.collapsed_diff_files.remove(pos);
                } else {
                    self.collapsed_diff_files.push(path);
                }
                None
            }
            UiAction::ToggleGuideUnranked => {
                self.guide_unranked_open = !self.guide_unranked_open;
                None
            }
            UiAction::ToggleGuideSkip => {
                self.guide_skip_open = !self.guide_skip_open;
                None
            }
            UiAction::SetImpactZoom(delta) => {
                if delta == 0 {
                    self.impact_zoom_pct = default_impact_zoom_pct();
                } else if delta.abs() <= 40 {
                    let next = (i32::from(self.impact_zoom_pct) + delta).clamp(50, 200);
                    self.impact_zoom_pct = next as u16;
                } else {
                    self.impact_zoom_pct = delta.clamp(50, 200) as u16;
                }
                None
            }
            UiAction::ToggleCardAutonomy(task_id) => {
                if self.block_if_read_only("changing thread autonomy") {
                    return None;
                }
                let current = self
                    .card_autonomy_overrides
                    .get(&task_id)
                    .copied()
                    .unwrap_or_else(|| {
                        self.tasks
                            .iter()
                            .find(|t| t.id == task_id)
                            .is_some_and(|t| t.autonomy_mode == AutonomyMode::Full)
                    });
                let next = !current;
                let mode = if next {
                    AutonomyMode::Full
                } else {
                    AutonomyMode::Off
                };
                self.card_autonomy_overrides.insert(task_id.clone(), next);
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.autonomy_mode = mode;
                }
                if self.connection.is_live() {
                    return Some(BackendEffect::SetTaskAutonomy {
                        task_id,
                        autonomy_mode: mode,
                    });
                }
                None
            }
            UiAction::DenyPermission {
                task_id,
                decision_id,
            } => {
                if self.block_if_read_only("denying permission") {
                    return None;
                }
                let matching_perm_id = self
                    .permission_for_task(&task_id)
                    .map(|p| p.id.clone());
                if !decision_id.is_empty() {
                    if let Some(dec) = self.decisions.iter_mut().find(|d| d.id == decision_id) {
                        dec.status = "resolved".to_string();
                        dec.outcome = Some("denied".to_string());
                        dec.answer = Some("Denied".to_string());
                        dec.resolved_at = Some("just now".to_string());
                    }
                }
                if let Some(ref pid) = matching_perm_id {
                    self.pending_permissions.retain(|p| p.id != *pid);
                }
                if let Some(pos) = self.tasks.iter().position(|t| t.id == task_id) {
                    let mut task = self.tasks.remove(pos);
                    task.status = OrchTaskStatus::Cancelled;
                    task.acknowledged_at = Some("denied".to_string());
                    task.work_stage = "cancelled".to_string();
                    task.current_activity = None;
                    task.error = Some("Permission denied by user".to_string());
                    self.live_activity.remove(&task_id);
                    self.failed_tasks.insert(0, task);
                    self.failed_count = self.failed_tasks.len();
                }
                self.sync_task_to_selected_deck();
                self.status_toast = Some("Permission denied · thread cancelled".to_string());
                if self.connection.is_live() {
                    if let Some(permission_id) = matching_perm_id {
                        return Some(BackendEffect::RespondPermission {
                            permission_id,
                            body: PermissionDecisionReq {
                                outcome: "cancelled".to_string(),
                                option_id: None,
                            },
                        });
                    }
                    return Some(BackendEffect::CancelTask { task_id });
                }
                None
            }
            UiAction::RevokeApproval(rule_id) => {
                if !self.revoked_approvals.contains(&rule_id) {
                    self.revoked_approvals.push(rule_id);
                }
                self.status_toast = Some("Approval rule revoked".to_string());
                None
            }
            UiAction::CycleProviderModel(provider_id) => {
                let entry = self.provider_model_idx.entry(provider_id).or_insert(0);
                *entry = (*entry + 1) % 3;
                None
            }
            UiAction::CycleSetupEffort(role_id) => {
                let next = match self
                    .setup_effort_overrides
                    .get(&role_id)
                    .map(String::as_str)
                {
                    Some("Low") => "Medium",
                    Some("Medium") | None => "High",
                    _ => "Low",
                };
                self.setup_effort_overrides
                    .insert(role_id, next.to_string());
                None
            }
            UiAction::TogglePerfMetric(metric) => {
                match metric.to_ascii_lowercase().as_str() {
                    "cpu" => self.perf_show_cpu = !self.perf_show_cpu,
                    "gpu" => self.perf_show_gpu = !self.perf_show_gpu,
                    "ram" => self.perf_show_ram = !self.perf_show_ram,
                    _ => {}
                }
                None
            }
            UiAction::StopActiveThread(task_id) => {
                if self.block_if_read_only("stopping thread") {
                    return None;
                }
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    let title = task.title.clone();
                    task.status = OrchTaskStatus::Paused;
                    task.current_activity = None;
                    task.work_stage = "paused".to_string();
                    task.block_note = Some("Stopped by user.".to_string());
                    self.live_activity.remove(&task_id);
                    self.status_toast = Some(format!("Stopped turn: {title}"));
                }
                if self.connection.is_live() {
                    return Some(BackendEffect::StopTask { task_id });
                }
                None
            }
            UiAction::OpenSetup(step) => {
                self.settings_open = false;
                self.perf_popover_open = false;
                self.repos_popover_open = false;
                self.repo_popover_open = false;
                self.slack_panel_open = false;
                self.linear_pane_open = false;
                self.linear_filter_menu_open = false;
                self.inspector_switcher_open = false;
                self.setup_open = true;
                self.setup_step = step;
                None
            }
            UiAction::CloseSetup => {
                self.setup_open = false;
                self.active_input = TextInputTarget::Launcher;
                None
            }
            UiAction::SelectModelPreset(preset) => {
                self.model_preset = preset;
                None
            }
            UiAction::ToggleLinearPane => {
                self.linear_pane_open = !self.linear_pane_open;
                self.repo_popover_open = false;
                if !self.linear_pane_open {
                    self.linear_filter_menu_open = false;
                } else if self.connection.is_live() && self.linear_issues.is_empty() {
                    return Some(BackendEffect::RefreshLinearIssues);
                }
                None
            }
            UiAction::ToggleLinearReadyFilter => {
                self.linear_ready_only = !self.linear_ready_only;
                None
            }
            UiAction::ToggleSlackPanel => {
                self.slack_panel_open = !self.slack_panel_open;
                if self.slack_panel_open {
                    self.perf_popover_open = false;
                    self.repos_popover_open = false;
                    self.repo_popover_open = false;
                    if self.connection.is_live() {
                        return Some(BackendEffect::RefreshSlackThreads);
                    }
                } else {
                    self.repo_popover_open = false;
                }
                None
            }
            UiAction::ToggleRepoPopover => {
                self.repo_popover_open = !self.repo_popover_open;
                if self.repo_popover_open {
                    self.linear_pane_open = false;
                    self.linear_filter_menu_open = false;
                    self.repos_popover_open = false;
                }
                None
            }
            UiAction::SelectProject(project) => {
                self.selected_project = project;
                self.repo_popover_open = false;
                None
            }
            UiAction::SetThreadsDockView(view) => {
                self.threads_dock_view = view;
                None
            }
            UiAction::OpenInspector { task_id, tab } => {
                self.inspector_switcher_open = false;
                self.slack_panel_open = false;
                self.linear_pane_open = false;
                self.linear_filter_menu_open = false;
                self.perf_popover_open = false;
                self.repos_popover_open = false;
                self.repo_popover_open = false;
                self.action_in_repo_menu_open = false;
                self.audit_target_repo_menu_open = false;
                let effective_tab = if self
                    .task_by_id(&task_id)
                    .is_some_and(OrchTask::is_repoless)
                    && matches!(
                        tab,
                        InspectorTab::Diff | InspectorTab::Impact | InspectorTab::ReviewGuide
                    )
                {
                    InspectorTab::Activity
                } else {
                    tab
                };
                self.selected_task_id = Some(task_id.clone());
                self.inspector_task_id = Some(task_id.clone());
                self.inspector_tab = effective_tab;
                self.inspector_dialogue_expanded = false;
                if self.connection.is_live() {
                    let is_repoless = self
                        .task_by_id(&task_id)
                        .is_some_and(OrchTask::is_repoless);
                    if effective_tab == InspectorTab::Diff
                        && !is_repoless
                        && !self.task_diffs.contains_key(&task_id)
                    {
                        return Some(BackendEffect::FetchTaskDiff { task_id });
                    }
                    if !self.task_messages.contains_key(&task_id) {
                        return Some(BackendEffect::FetchTaskDetail { task_id });
                    }
                }
                None
            }
            UiAction::CloseInspector => {
                self.inspector_task_id = None;
                self.inspector_switcher_open = false;
                self.action_in_repo_menu_open = false;
                self.active_input = TextInputTarget::Launcher;
                None
            }
            UiAction::SelectInspectorTab(tab) => {
                let is_repoless = self
                    .inspector_task_id
                    .as_deref()
                    .and_then(|id| self.task_by_id(id))
                    .is_some_and(OrchTask::is_repoless);
                let effective_tab = if is_repoless
                    && matches!(
                        tab,
                        InspectorTab::Diff | InspectorTab::Impact | InspectorTab::ReviewGuide
                    )
                {
                    InspectorTab::Activity
                } else {
                    tab
                };
                self.inspector_tab = effective_tab;
                self.inspector_switcher_open = false;
                self.action_in_repo_menu_open = false;
                self.active_input = TextInputTarget::Launcher;
                if self.connection.is_live() && effective_tab == InspectorTab::Diff && !is_repoless
                {
                    if let Some(tid) = self.inspector_task_id.clone() {
                        if !self.task_diffs.contains_key(&tid) {
                            return Some(BackendEffect::FetchTaskDiff { task_id: tid });
                        }
                    }
                }
                None
            }
            UiAction::ToggleInspectorDialogue => {
                self.inspector_dialogue_expanded = !self.inspector_dialogue_expanded;
                None
            }
            UiAction::ToggleDecisionDiscuss => {
                self.decision_discuss_open = !self.decision_discuss_open;
                self.archived_chats_popover_open = false;
                self.side_chat_model_picker_open = false;
                if !self.decision_discuss_open && self.active_input == TextInputTarget::Discuss {
                    self.active_input = TextInputTarget::Launcher;
                } else if self.decision_discuss_open {
                    let scope = self
                        .active_standalone_chat()
                        .map(|c| format!("sc:{}", c.id))
                        .or_else(|| {
                            self.selected_deck_card()
                                .and_then(|c| c.decision_id.map(|d| format!("dchat:{d}")))
                        })
                        .unwrap_or_else(|| "discuss:default".to_string());
                    self.chat_scroll.restore_or_pin(
                        &scope,
                        self.chat_scroll.scroll_height.max(600.0),
                        self.chat_scroll.client_height.max(360.0),
                    );
                    if self.connection.is_live() {
                        if let Some(did) = self.selected_deck_card().and_then(|c| c.decision_id) {
                            return Some(BackendEffect::FetchDecisionChat { decision_id: did });
                        }
                    }
                }
                None
            }
            UiAction::AskDiscussPrompt(prompt) => {
                let user_msg_id = format!("u_{}", self.state_rev);
                let scope = self
                    .active_standalone_chat()
                    .map(|c| format!("sc:{}", c.id))
                    .or_else(|| {
                        self.selected_deck_card()
                            .and_then(|c| c.decision_id.map(|d| format!("dchat:{d}")))
                    })
                    .unwrap_or_else(|| "discuss:default".to_string());
                if self.connection.is_live() {
                    if self.block_if_read_only("sending decision discuss message") {
                        return None;
                    }
                    if let Some(did) = self.selected_deck_card().and_then(|c| c.decision_id) {
                        self.discuss_messages.push(("user".to_string(), prompt.clone()));
                        self.decision_chats.entry(did.clone()).or_default().push(
                            OrchDecisionChatMessage {
                                id: user_msg_id.clone(),
                                decision_id: did.clone(),
                                question_id: String::new(),
                                role: "user".to_string(),
                                content: prompt.clone(),
                                created_at: "just now".to_string(),
                            },
                        );
                        let next_h = (self.discuss_messages.len() as f32 * 84.0).max(360.0);
                        self.chat_scroll.on_transcript_updated(
                            &scope,
                            Some(&user_msg_id),
                            next_h,
                            self.chat_scroll.client_height.max(320.0),
                        );
                        return Some(BackendEffect::SendDecisionChat {
                            decision_id: did,
                            content: prompt,
                        });
                    }
                }
                let answer = if prompt.to_ascii_lowercase().contains("trade-off") {
                    "localStorage persists across browser restarts with zero server cost; sessionStorage clears automatically when the tab closes."
                } else if prompt.to_ascii_lowercase().contains("edge") {
                    "Watch out for private browsing quota errors and JSON parse failures on older basket payloads—wrap reads in try/catch."
                } else {
                    "Checked src/cart.js read-only: basket state is already JSON-serializable with no server dependency."
                };
                self.discuss_messages.push(("user".to_string(), prompt));
                self.discuss_messages
                    .push(("assistant".to_string(), answer.to_string()));
                let next_h = (self.discuss_messages.len() as f32 * 84.0).max(360.0);
                self.chat_scroll.on_transcript_updated(
                    &scope,
                    Some(&user_msg_id),
                    next_h,
                    self.chat_scroll.client_height.max(320.0),
                );
                None
            }
            UiAction::TogglePerfPopover => {
                self.perf_popover_open = !self.perf_popover_open;
                if self.perf_popover_open {
                    self.slack_panel_open = false;
                    self.repos_popover_open = false;
                }
                self.repo_popover_open = false;
                None
            }
            UiAction::SetPerfDisplayStyle(style) => {
                self.perf_display_style = style;
                None
            }
            UiAction::ToggleThreadGroup(group) => {
                if let Some(pos) = self
                    .collapsed_thread_groups
                    .iter()
                    .position(|g| g == &group)
                {
                    self.collapsed_thread_groups.remove(pos);
                } else {
                    self.collapsed_thread_groups.push(group);
                }
                None
            }
            UiAction::ToggleSetupOtherTools => {
                self.setup_other_tools_open = !self.setup_other_tools_open;
                None
            }
            UiAction::ToggleLinearFilterMenu => {
                self.linear_filter_menu_open = !self.linear_filter_menu_open;
                None
            }
            UiAction::SetLinearAssigneeFilter(val) => {
                self.linear_assignee_filter = val;
                self.linear_filter_menu_open = false;
                None
            }
            UiAction::ToggleInspectorSwitcher => {
                self.inspector_switcher_open = !self.inspector_switcher_open;
                None
            }
            UiAction::SetArtifactViewMode(mode) => {
                self.artifact_view_mode = mode;
                None
            }
            UiAction::ToggleAuditSuggestion(id) => {
                if let Some(pos) = self
                    .selected_audit_suggestions
                    .iter()
                    .position(|s| s == &id)
                {
                    self.selected_audit_suggestions.remove(pos);
                } else {
                    self.selected_audit_suggestions.push(id);
                }
                None
            }
            UiAction::SelectAllAuditSuggestions => {
                let ids: Vec<String> = self
                    .tasks
                    .iter()
                    .flat_map(|t| t.suggested_actions.iter().map(|a| a.id.clone()))
                    .collect();
                if self.selected_audit_suggestions.len() == ids.len() && !ids.is_empty() {
                    self.selected_audit_suggestions.clear();
                } else {
                    self.selected_audit_suggestions = ids;
                }
                None
            }
            UiAction::ToggleActionInRepoMenu => {
                self.action_in_repo_menu_open = !self.action_in_repo_menu_open;
                if self.action_in_repo_menu_open {
                    self.audit_target_repo_menu_open = false;
                    self.inspector_switcher_open = false;
                    self.repo_popover_open = false;
                }
                None
            }
            UiAction::ToggleAuditTargetRepoMenu => {
                self.audit_target_repo_menu_open = !self.audit_target_repo_menu_open;
                if self.audit_target_repo_menu_open {
                    self.action_in_repo_menu_open = false;
                    self.repo_popover_open = false;
                }
                None
            }
            UiAction::SelectAuditTargetProject(project_id) => {
                self.audit_target_project_override = Some(
                    project_id
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| NO_REPO_PROJECT_ID.to_string()),
                );
                self.audit_target_repo_menu_open = false;
                None
            }
            UiAction::ActionTaskInRepo {
                source_task_id,
                project_id,
            } => {
                self.action_in_repo_menu_open = false;
                self.audit_target_repo_menu_open = false;
                if self.block_if_read_only("starting plan thread in repository") {
                    return None;
                }
                let source = self.task_by_id(&source_task_id).cloned()?;
                let target_name = self.resolve_target_project_label(&project_id);
                let extra_note = self.card_note_text.trim().to_string();
                let base_prompt = format!(
                    "Create a Stage-1 Plan in {target_name} acting on the findings from \"{}\".",
                    source.title
                );
                let prompt = if extra_note.is_empty() {
                    base_prompt
                } else {
                    format!("{base_prompt}\n\nAdditional direction:\n{extra_note}")
                };
                let title = format!("Plan: {}", source.title);

                if self.connection.is_live() {
                    let body = SpawnFollowupTaskBody {
                        title: Some(title),
                        prompt,
                        action_id: None,
                        project_id: Some(Some(project_id)),
                        source_task_ids: vec![source.id.clone()],
                        sibling_titles: Vec::new(),
                        start_in_plan_mode: true,
                    };
                    self.card_note_text.clear();
                    self.status_toast =
                        Some(format!("Starting Plan thread in {target_name}…"));
                    return Some(BackendEffect::SpawnFollowupTasks {
                        source_task_id: source.id,
                        bodies: vec![body],
                    });
                }

                let next_ticket = self
                    .tasks
                    .iter()
                    .map(|t| t.ticket_number)
                    .max()
                    .unwrap_or(10)
                    + 1;
                let task_id = format!("otask_handoff_{next_ticket}");
                let activity = format!("Planning in {target_name} · Claude Haiku 5.5 (Medium)");
                let new_task = OrchTask {
                    id: task_id.clone(),
                    ticket_number: next_ticket,
                    title: title.clone(),
                    goal: prompt,
                    status: OrchTaskStatus::Running,
                    project_id: Some(project_id),
                    branch: None,
                    base_branch: None,
                    worktree_path: None,
                    agent_id: "claude".to_string(),
                    model: "Claude Haiku 5.5 (Medium)".to_string(),
                    work_key: Some(format!("PLAN-{next_ticket}")),
                    latest_summary: format!(
                        "Linked Plan thread created from \"{}\".",
                        source.title
                    ),
                    current_activity: Some(activity.clone()),
                    error: None,
                    suggested_actions: Vec::new(),
                    merge_queued: false,
                    merge_in_progress: false,
                    merged_at: None,
                    acknowledged_at: None,
                    work_stage: "plan".to_string(),
                    blocked_by: Vec::new(),
                    block_note: None,
                    changed_code: false,
                    parent_task_id: None,
                    source_task_ids: vec![source.id],
                    unfinished_subthreads: 0,
                    autonomy_mode: AutonomyMode::Off,
                    node_id: None,
                    node_name: None,
                    created_at: "just now".to_string(),
                    updated_at: "just now".to_string(),
                };
                self.live_activity.insert(task_id, activity);
                self.tasks.push(new_task);
                self.card_note_text.clear();
                self.status_toast =
                    Some(format!("Started Plan thread in {target_name}: “{title}”"));
                None
            }
            UiAction::StartAuditThreads => {
                if self.selected_audit_suggestions.is_empty() {
                    return None;
                }
                if self.block_if_read_only("starting follow-up threads") {
                    return None;
                }
                let selected_ids = self.selected_audit_suggestions.clone();
                let mut actions_to_start: Vec<(OrchTask, roger_protocol::OrchSuggestedAction)> =
                    Vec::new();
                for task in &self.tasks {
                    for act in &task.suggested_actions {
                        if selected_ids.contains(&act.id) {
                            actions_to_start.push((task.clone(), act.clone()));
                        }
                    }
                }
                if actions_to_start.is_empty() {
                    return None;
                }
                let extra_note = self.card_note_text.trim().to_string();
                let override_opt = self.audit_target_project_override.clone();

                if self.connection.is_live() {
                    let source_task_id = actions_to_start[0].0.id.clone();
                    let all_labels: Vec<String> =
                        actions_to_start.iter().map(|(_, a)| a.label.clone()).collect();
                    let bodies: Vec<SpawnFollowupTaskBody> = actions_to_start
                        .into_iter()
                        .map(|(source, act)| {
                            let resolved_project: Option<Option<String>> =
                                if let Some(ref ov) = override_opt {
                                    if ov.is_empty() || ov == NO_REPO_PROJECT_ID {
                                        Some(None)
                                    } else {
                                        Some(Some(ov.clone()))
                                    }
                                } else {
                                    act.project_id
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(|pid| Some(pid.to_string()))
                                };
                            let siblings: Vec<String> = all_labels
                                .iter()
                                .filter(|l| l.as_str() != act.label.as_str())
                                .cloned()
                                .collect();
                            let base_prompt = act.prompt.trim();
                            let prompt = if extra_note.is_empty() {
                                base_prompt.to_string()
                            } else {
                                format!("{base_prompt}\n\nAdditional direction:\n{extra_note}")
                            };
                            let start_in_plan_mode =
                                act.kind.is_empty() || act.kind.eq_ignore_ascii_case("plan");
                            SpawnFollowupTaskBody {
                                title: Some(act.label),
                                prompt,
                                action_id: Some(act.id),
                                project_id: resolved_project,
                                source_task_ids: vec![source.id],
                                sibling_titles: siblings,
                                start_in_plan_mode,
                            }
                        })
                        .collect();
                    let count = bodies.len();
                    self.selected_audit_suggestions.clear();
                    self.audit_target_project_override = None;
                    self.audit_target_repo_menu_open = false;
                    self.card_note_text.clear();
                    self.status_toast = Some(format!(
                        "Starting {count} follow-up thread{}…",
                        if count == 1 { "" } else { "s" }
                    ));
                    return Some(BackendEffect::SpawnFollowupTasks {
                        source_task_id,
                        bodies,
                    });
                }

                let base_ticket = self
                    .tasks
                    .iter()
                    .map(|t| t.ticket_number)
                    .max()
                    .unwrap_or(10)
                    + 1;
                let mut started = 0usize;
                for (offset, (source, act)) in actions_to_start.into_iter().enumerate() {
                    let next_ticket = base_ticket + offset as i64;
                    let target_project_id: Option<String> = if let Some(ref ov) = override_opt {
                        if ov.is_empty() || ov == NO_REPO_PROJECT_ID {
                            None
                        } else {
                            Some(ov.clone())
                        }
                    } else if let Some(pid) = act
                        .project_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(pid.to_string())
                    } else {
                        source.project_id.clone()
                    };
                    let same_repo = target_project_id == source.project_id;
                    let is_repoless = target_project_id.is_none();
                    let work_key = if is_repoless {
                        format!("RES-{next_ticket}")
                    } else {
                        format!("PFS-{next_ticket}")
                    };
                    let task_id = format!("otask_pfs_{next_ticket}");
                    let activity = if is_repoless {
                        "Researching (no repo) · Claude Haiku 5.5 (Medium)".to_string()
                    } else {
                        "Building · Claude Haiku 5.5 (Medium)".to_string()
                    };
                    let base_prompt = act.prompt.trim();
                    let goal = if extra_note.is_empty() {
                        base_prompt.to_string()
                    } else {
                        format!("{base_prompt}\n\nAdditional direction:\n{extra_note}")
                    };
                    let new_task = OrchTask {
                        id: task_id.clone(),
                        ticket_number: next_ticket,
                        title: act.label.clone(),
                        goal,
                        status: OrchTaskStatus::Running,
                        project_id: target_project_id,
                        branch: if same_repo && !is_repoless {
                            Some(format!("roger/pfs-{next_ticket}"))
                        } else {
                            None
                        },
                        base_branch: if same_repo && !is_repoless {
                            Some("main".to_string())
                        } else {
                            None
                        },
                        worktree_path: None,
                        agent_id: "claude".to_string(),
                        model: "Claude Haiku 5.5 (Medium)".to_string(),
                        work_key: Some(work_key),
                        latest_summary: act
                            .description
                            .clone()
                            .unwrap_or_else(|| act.prompt.clone()),
                        current_activity: Some(activity.clone()),
                        error: None,
                        suggested_actions: Vec::new(),
                        merge_queued: false,
                        merge_in_progress: false,
                        merged_at: None,
                        acknowledged_at: None,
                        work_stage: if is_repoless {
                            "research".to_string()
                        } else {
                            "implement".to_string()
                        },
                        blocked_by: Vec::new(),
                        block_note: None,
                        changed_code: false,
                        parent_task_id: None,
                        source_task_ids: vec![source.id],
                        unfinished_subthreads: if is_repoless { 0 } else { 1 },
                        autonomy_mode: AutonomyMode::Off,
                        node_id: None,
                        node_name: None,
                        created_at: "just now".to_string(),
                        updated_at: "just now".to_string(),
                    };
                    self.live_activity.insert(task_id, activity);
                    self.tasks.push(new_task);
                    started += 1;
                }
                self.selected_audit_suggestions.clear();
                self.audit_target_project_override = None;
                self.audit_target_repo_menu_open = false;
                self.card_note_text.clear();
                if started > 0 {
                    self.status_toast = Some(format!(
                        "Started {started} follow-up thread{}",
                        if started == 1 { "" } else { "s" }
                    ));
                }
                None
            }
            UiAction::OpenBlockedCard(task_id) => {
                self.blocked_card_task_id = Some(task_id.clone());
                let cards = self.deck_cards();
                if let Some(idx) = cards.iter().position(|c| c.task_id == task_id) {
                    self.selected_deck_index = idx;
                    self.selected_task_id = Some(task_id);
                }
                None
            }
            UiAction::StartBlockedThread(task_id) => {
                if self.block_if_read_only("unblocking thread") {
                    return None;
                }
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    let activity = "Building · Claude Haiku 5.5 (Medium)".to_string();
                    task.status = OrchTaskStatus::Running;
                    task.blocked_by.clear();
                    task.block_note = None;
                    task.work_stage = "implement".to_string();
                    task.current_activity = Some(activity.clone());
                    self.live_activity.insert(task.id.clone(), activity);
                    self.status_toast = Some(format!("Started {}", task.title));
                }
                if self.blocked_card_task_id.as_deref() == Some(task_id.as_str()) {
                    self.blocked_card_task_id = None;
                }
                if self.deck_cards().is_empty() {
                    self.selected_deck_index = 0;
                    self.selected_task_id = Some(task_id.clone());
                } else {
                    self.sync_task_to_selected_deck();
                }
                if self.connection.is_live() {
                    return Some(BackendEffect::UnblockTask { task_id });
                }
                None
            }
            UiAction::RunToTest(task_id) => {
                let title = self
                    .task_by_id(&task_id)
                    .map(|t| t.title.clone())
                    .unwrap_or(task_id);
                self.status_toast = Some(format!("Launching preview for {title}…"));
                None
            }
            UiAction::ToggleMcpAddTab(mode) => {
                self.mcp_add_mode = mode;
                None
            }
            UiAction::FocusOrbitPlanet(idx) => {
                self.repos_popover_open = false;
                if self.orbit_focused_planet == idx {
                    self.orbit_focused_planet = None;
                } else {
                    self.orbit_focused_planet = idx;
                }
                None
            }
            UiAction::ToggleReposPopover => {
                self.repos_popover_open = !self.repos_popover_open;
                if self.repos_popover_open {
                    self.perf_popover_open = false;
                    self.slack_panel_open = false;
                    self.repo_popover_open = false;
                }
                None
            }
            UiAction::ShowToast(msg) => {
                let is_refresh = msg.to_ascii_lowercase().contains("refresh");
                self.set_info_toast(msg);
                if is_refresh && self.connection.is_live() {
                    return Some(BackendEffect::RefreshBootstrap);
                }
                None
            }
            UiAction::OpenOrbitBot(task_id) => {
                self.restore_dismissed_task(&task_id);
                self.selected_task_id = Some(task_id.clone());
                let cards = self.deck_cards();
                if let Some(idx) = cards.iter().position(|c| c.task_id == task_id) {
                    self.canvas_mode = CanvasMode::Cards;
                    self.orbit_focused_planet = None;
                    self.selected_deck_index = idx;
                    self.plan_step = 0;
                    self.decision_discuss_open = false;
                } else {
                    self.inspector_switcher_open = false;
                    self.slack_panel_open = false;
                    self.linear_pane_open = false;
                    self.linear_filter_menu_open = false;
                    self.perf_popover_open = false;
                    self.repos_popover_open = false;
                    self.repo_popover_open = false;
                    self.inspector_task_id = Some(task_id);
                    self.inspector_tab = InspectorTab::Activity;
                    self.inspector_dialogue_expanded = false;
                }
                None
            }
            UiAction::CloseOverlay => {
                if self.inspector_switcher_open {
                    self.inspector_switcher_open = false;
                } else if self.settings_open {
                    self.settings_open = false;
                    self.active_input = TextInputTarget::Launcher;
                } else if self.setup_open {
                    self.setup_open = false;
                    self.active_input = TextInputTarget::Launcher;
                } else if self.inspector_task_id.is_some() {
                    self.inspector_task_id = None;
                    self.active_input = TextInputTarget::Launcher;
                } else if self.linear_filter_menu_open {
                    self.linear_filter_menu_open = false;
                } else if self.linear_pane_open {
                    self.linear_pane_open = false;
                } else if self.slack_panel_open {
                    self.slack_panel_open = false;
                } else if self.perf_popover_open {
                    self.perf_popover_open = false;
                } else if self.repos_popover_open {
                    self.repos_popover_open = false;
                } else if self.repo_popover_open {
                    self.repo_popover_open = false;
                } else if self.action_in_repo_menu_open {
                    self.action_in_repo_menu_open = false;
                } else if self.audit_target_repo_menu_open {
                    self.audit_target_repo_menu_open = false;
                } else if self.side_chat_model_picker_open {
                    self.side_chat_model_picker_open = false;
                } else if self.archived_chats_popover_open {
                    self.archived_chats_popover_open = false;
                } else if self.decision_discuss_open {
                    self.decision_discuss_open = false;
                    self.active_input = TextInputTarget::Launcher;
                } else if self.threads_dock_view != ThreadsDockView::Recent {
                    self.threads_dock_view = ThreadsDockView::Recent;
                } else if self.orbit_focused_planet.is_some() {
                    self.orbit_focused_planet = None;
                }
                None
            }
            UiAction::MergeTask(task_id) => {
                if self.block_if_read_only("merging thread") {
                    return None;
                }
                let is_demo = self.connection.is_demo();
                let mut toast_title = task_id.clone();
                if is_demo {
                    if let Some(pos) = self.tasks.iter().position(|t| t.id == task_id) {
                        let mut task = self.tasks.remove(pos);
                        toast_title = task.title.clone();
                        task.status = OrchTaskStatus::Completed;
                        task.merge_in_progress = false;
                        task.merged_at = Some("just now".to_string());
                        task.acknowledged_at = Some("just now".to_string());
                        task.work_stage = "merged".to_string();
                        task.current_activity = Some("Merged to main".to_string());
                        self.live_activity.remove(&task_id);
                        self.history_tasks.insert(0, task);
                        self.history_count = self.history_tasks.len();
                    }
                    for other in &mut self.tasks {
                        let before = other.blocked_by.len();
                        other.blocked_by.retain(|b| b.task_id != task_id);
                        if before > 0
                            && other.blocked_by.is_empty()
                            && other.status == OrchTaskStatus::Paused
                        {
                            let act = format!("Building · {}", other.model);
                            other.status = OrchTaskStatus::Running;
                            other.work_stage = "implement".to_string();
                            other.block_note = None;
                            other.current_activity = Some(act.clone());
                            self.live_activity.insert(other.id.clone(), act);
                            if self.blocked_card_task_id.as_deref() == Some(other.id.as_str()) {
                                self.blocked_card_task_id = None;
                            }
                        }
                    }
                    self.refresh_linear_summary();
                } else if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    toast_title = task.title.clone();
                    task.status = OrchTaskStatus::Shipping;
                    task.merge_in_progress = true;
                }
                self.status_toast = Some(if is_demo {
                    format!("Merged: {toast_title}")
                } else {
                    format!("Merging: {toast_title}")
                });
                self.sync_task_to_selected_deck();
                Some(BackendEffect::MergeTask { task_id })
            }
            UiAction::AcceptTask(task_id) => {
                if self.block_if_read_only("accepting thread") {
                    return None;
                }
                let matching_perm = self.permission_for_task(&task_id).cloned();
                let mut toast_title = task_id.clone();
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    toast_title = task.title.clone();
                    if task.status == OrchTaskStatus::NeedsApproval {
                        let activity = "Permission granted · running command".to_string();
                        task.status = OrchTaskStatus::Running;
                        task.work_stage = "implement".to_string();
                        task.current_activity = Some(activity.clone());
                        self.live_activity.insert(task.id.clone(), activity);
                    } else {
                        task.status = OrchTaskStatus::Completed;
                        task.acknowledged_at = Some("just now".to_string());
                    }
                }
                if let Some(ref perm) = matching_perm {
                    self.pending_permissions.retain(|p| p.id != perm.id);
                }
                self.refresh_linear_summary();
                self.status_toast = Some(format!("Accepted: {toast_title}"));
                self.sync_task_to_selected_deck();
                if self.connection.is_live() {
                    if let Some(perm) = matching_perm {
                        let allow_opt = perm
                            .options
                            .iter()
                            .find(|o| o.kind == "allow_once")
                            .or_else(|| perm.options.first())
                            .map(|o| o.option_id.clone());
                        return Some(BackendEffect::RespondPermission {
                            permission_id: perm.id,
                            body: PermissionDecisionReq {
                                outcome: "selected".to_string(),
                                option_id: allow_opt,
                            },
                        });
                    }
                }
                Some(BackendEffect::AcceptTask { task_id })
            }
            UiAction::ArchiveStandaloneChat(chat_id) => {
                if self.block_if_read_only("archiving chat") {
                    return None;
                }
                self.side_chat_model_picker_open = false;
                let next_after =
                    if self.active_standalone_chat_id.as_deref() == Some(chat_id.as_str()) {
                        next_standalone_chat_after_discard(&self.standalone_chats, &chat_id)
                    } else {
                        self.active_standalone_chat_id.clone()
                    };
                if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.status = OrchStandaloneChatStatus::Archived;
                    chat.updated_at = "just now".to_string();
                }
                self.active_standalone_chat_id = next_after;
                self.status_toast = Some("Chat archived".to_string());
                if self.connection.is_live() {
                    return Some(BackendEffect::PatchStandaloneChat {
                        chat_id,
                        body: PatchStandaloneChatBody {
                            status: Some(OrchStandaloneChatStatus::Archived),
                            ..PatchStandaloneChatBody::default()
                        },
                    });
                }
                None
            }
            UiAction::RestoreStandaloneChat(chat_id) => {
                if self.block_if_read_only("restoring chat") {
                    return None;
                }
                if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.status = OrchStandaloneChatStatus::Open;
                    chat.updated_at = "just now".to_string();
                }
                self.active_standalone_chat_id = Some(chat_id.clone());
                self.archived_chats_popover_open = false;
                self.status_toast = Some("Chat restored".to_string());
                if self.connection.is_live() {
                    return Some(BackendEffect::PatchStandaloneChat {
                        chat_id,
                        body: PatchStandaloneChatBody {
                            status: Some(OrchStandaloneChatStatus::Open),
                            ..PatchStandaloneChatBody::default()
                        },
                    });
                }
                None
            }
            UiAction::DiscardStandaloneChat(chat_id) => {
                if self.block_if_read_only("discarding chat") {
                    return None;
                }
                self.side_chat_model_picker_open = false;
                let next_after =
                    if self.active_standalone_chat_id.as_deref() == Some(chat_id.as_str()) {
                        next_standalone_chat_after_discard(&self.standalone_chats, &chat_id)
                    } else {
                        self.active_standalone_chat_id.clone()
                    };
                self.standalone_chats.retain(|c| c.id != chat_id);
                self.active_standalone_chat_id = next_after;
                if self.archived_standalone_chats().is_empty() {
                    self.archived_chats_popover_open = false;
                }
                self.status_toast = Some("Chat closed".to_string());
                if self.connection.is_live() {
                    return Some(BackendEffect::DiscardStandaloneChat { chat_id });
                }
                None
            }
            UiAction::SelectStandaloneChat(chat_id) => {
                if self
                    .standalone_chats
                    .iter()
                    .any(|c| c.id == chat_id && c.status == OrchStandaloneChatStatus::Open)
                {
                    self.active_standalone_chat_id = Some(chat_id.clone());
                    self.side_chat_model_picker_open = false;
                    self.archived_chats_popover_open = false;
                    self.chat_scroll.restore_or_pin(
                        &format!("sc:{chat_id}"),
                        self.chat_scroll.scroll_height.max(600.0),
                        self.chat_scroll.client_height.max(360.0),
                    );
                }
                None
            }
            UiAction::ToggleArchivedChatsPopover => {
                self.archived_chats_popover_open = !self.archived_chats_popover_open;
                if self.archived_chats_popover_open {
                    self.side_chat_model_picker_open = false;
                }
                None
            }
            UiAction::ToggleSideChatModelPicker => {
                self.side_chat_model_picker_open = !self.side_chat_model_picker_open;
                if self.side_chat_model_picker_open {
                    self.archived_chats_popover_open = false;
                }
                None
            }
            UiAction::SetStandaloneChatModel {
                chat_id,
                model_override,
            } => {
                if self.block_if_read_only("changing chat model") {
                    return None;
                }
                let normalized = model_override
                    .map(|m| m.trim().to_string())
                    .filter(|m| !m.is_empty());
                if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.model_override = normalized.clone();
                }
                self.side_chat_model_picker_open = false;
                if self.connection.is_live() {
                    return Some(BackendEffect::PatchStandaloneChat {
                        chat_id,
                        body: PatchStandaloneChatBody {
                            model_override: Some(normalized),
                            ..PatchStandaloneChatBody::default()
                        },
                    });
                }
                None
            }
            UiAction::ScrollChat { delta_y } => {
                self.chat_scroll.on_wheel(delta_y as f32);
                None
            }
            UiAction::JumpChatToBottom => {
                self.chat_scroll.pin(true);
                None
            }
            UiAction::Native(action) => Some(BackendEffect::Native(action)),
            UiAction::Custom(message) => {
                self.set_info_toast(message);
                None
            }
        }
    }

    pub fn apply_bootstrap(&mut self, bundle: StateSnapshotBundle) {
        self.projects = bundle.projects;
        self.repo_indexes = bundle.repo_indexes;
        self.workers = bundle.workers;
        self.agents = bundle.agents;
        self.mcp_servers = bundle.mcp_servers;
        if !bundle.linear_issues.is_empty() {
            self.linear_issues = bundle.linear_issues;
        }
        if !bundle.slack_threads.is_empty() {
            self.slack_threads = bundle.slack_threads;
        }
        for (tid, diff) in bundle.task_diffs {
            self.task_diffs.insert(tid, diff);
        }
        for (tid, msgs) in bundle.task_messages {
            self.task_messages.insert(tid, msgs);
        }
        if let Some(settings) = bundle.settings {
            self.apply_app_settings(settings);
        }
        if let Some(compute) = bundle.compute {
            self.apply_compute_snapshot(compute);
        }
        self.apply_snapshot(bundle.orchestrator);
    }

    pub fn apply_compute_snapshot(&mut self, snap: ComputeSnapshot) {
        self.perf_cpu_pct = snap.cpu_pct.round().clamp(0.0, 100.0) as u8;
        self.perf_gpu_pct = snap.gpu_pct.map(|g| g.round().clamp(0.0, 100.0) as u8);
        self.perf_ram_pct = snap.ram_pct.round().clamp(0.0, 100.0) as u8;
        self.perf_slots_used = snap.active_tasks.min(u8::MAX as usize) as u8;
        self.perf_slots_total = snap.max_concurrent_tasks.clamp(1, u8::MAX as u32) as u8;
        self.compute_caps_enabled = snap.caps_enabled;
        self.perf_pause_queue = snap.queue_paused;
        self.compute = Some(snap);
        self.bump_rev();
    }

    pub fn apply_app_settings(&mut self, settings: AppSettings) {
        match settings.theme.to_ascii_lowercase().as_str() {
            "light" => {
                self.theme = ThemeMode::Light;
                self.theme_system = false;
            }
            "dark" => {
                self.theme = ThemeMode::Dark;
                self.theme_system = false;
            }
            "system" => {
                self.theme_system = true;
            }
            _ => {}
        }
        if let Some(accent) = AccentName::parse(&settings.accent) {
            self.accent = accent;
        }
        self.auto_resume_threads = settings.auto_resume_threads;
        self.auto_plan_explainer = settings.auto_generate_plan_explainer_video;
        self.send_with_cmd_enter = settings.send_with_cmd_enter;
        self.auto_switch_limit = settings.auto_switch_on_provider_limit;
        self.compute_caps_enabled = settings.compute_caps_enabled;
        self.perf_auto_pause = settings.compute_auto_pause_enabled;
        self.perf_pause_queue = settings.compute_queue_paused;
        self.perf_auto_pilot = settings.ticket_manager_autopilot;
        if settings.performance_strip_style.eq_ignore_ascii_case("compact") {
            self.perf_display_style = PerfDisplayStyle::Compact;
        } else if settings.performance_strip_style.eq_ignore_ascii_case("chips") {
            self.perf_display_style = PerfDisplayStyle::ThreeChip;
        }
        self.settings = Some(settings);
        self.bump_rev();
    }

    pub fn apply_task_diff(&mut self, task_id: String, diff: GitDiffResponse) {
        self.task_diffs.insert(task_id, diff);
        self.bump_rev();
    }

    pub fn apply_task_detail(&mut self, detail: TaskDetailResponse) {
        let tid = detail.task.id.clone();
        upsert_task(&mut self.tasks, detail.task);
        for d in detail.decisions {
            self.ensure_default_option(&d);
            upsert_decision(&mut self.decisions, d);
        }
        for a in detail.artifacts {
            upsert_artifact(&mut self.artifacts, a);
        }
        self.task_messages.insert(tid, detail.messages);
        self.bump_rev();
    }

    pub fn apply_decision_chat(
        &mut self,
        decision_id: String,
        messages: Vec<OrchDecisionChatMessage>,
    ) {
        self.discuss_messages = messages
            .iter()
            .map(|m| (m.role.clone(), m.content.clone()))
            .collect();
        self.decision_chats.insert(decision_id, messages);
        self.bump_rev();
    }

    pub fn apply_linear_issues(&mut self, issues: Vec<LinearAssignedIssue>) {
        self.linear_issues = issues;
        self.refresh_linear_summary();
        self.bump_rev();
    }

    pub fn apply_slack_threads(&mut self, threads: Vec<SlackThread>) {
        self.slack_threads = threads;
        self.bump_rev();
    }

    fn partition_live_tasks(&mut self, all_tasks: Vec<OrchTask>) {
        if self.connection.is_demo() {
            self.tasks = all_tasks;
            return;
        }
        let mut active = Vec::new();
        let mut history = Vec::new();
        let mut failed = Vec::new();
        for task in all_tasks {
            match task.status {
                OrchTaskStatus::Failed | OrchTaskStatus::Cancelled => failed.push(task),
                OrchTaskStatus::Completed
                    if task.merged_at.is_some() || task.acknowledged_at.is_some() =>
                {
                    history.push(task);
                }
                _ => active.push(task),
            }
        }
        self.tasks = active;
        self.history_tasks = history;
        self.failed_tasks = failed;
        self.history_count = self.history_tasks.len();
        self.failed_count = self.failed_tasks.len();
    }

    pub fn apply_snapshot(&mut self, snapshot: OrchestratorSnapshot) {
        self.chat = snapshot.chat;
        self.partition_live_tasks(snapshot.tasks);
        self.decisions = snapshot.decisions;
        self.artifacts = snapshot.artifacts;
        self.pending_permissions = snapshot.pending_permissions;
        self.pending_approvals = snapshot.pending_approvals;
        let mut merged_chats = Vec::new();
        for chat in snapshot.standalone_chats {
            if chat.status != OrchStandaloneChatStatus::Discarded {
                if let Some(existing) = merged_chats.iter_mut().find(|c: &&mut OrchStandaloneChat| c.id == chat.id) {
                    *existing = chat;
                } else {
                    merged_chats.push(chat);
                }
            }
        }
        self.standalone_chats = merged_chats;
        let open_ids: Vec<String> = self
            .open_standalone_chats()
            .into_iter()
            .map(|c| c.id.clone())
            .collect();
        if let Some(ref active_id) = self.active_standalone_chat_id {
            if !open_ids.contains(active_id) {
                self.active_standalone_chat_id = open_ids.last().cloned();
            }
        } else {
            self.active_standalone_chat_id = open_ids.last().cloned();
        }

        self.live_activity.clear();
        if let Value::Object(map) = snapshot.live_task_activity {
            for (task_id, val) in map {
                if let Some(text) = extract_activity_text(&val) {
                    self.live_activity.insert(task_id, text);
                }
            }
        }
        for task in &self.tasks {
            if let Some(ref act) = task.current_activity {
                if !act.is_empty() {
                    self.live_activity
                        .entry(task.id.clone())
                        .or_insert_with(|| act.clone());
                }
            }
        }

        let decisions_clone = self.decisions.clone();
        for decision in &decisions_clone {
            self.ensure_default_option(decision);
        }

        self.refresh_linear_summary();
        self.clamp_deck_selection();
        let selected_valid = self
            .selected_task_id
            .as_deref()
            .is_some_and(|id| self.task_by_id(id).is_some());
        if !selected_valid {
            self.selected_task_id = self
                .selected_deck_card()
                .map(|c| c.task_id)
                .or_else(|| self.tasks.first().map(|t| t.id.clone()));
        }
        self.bump_rev();
    }

    pub fn apply_server_event(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::OrchestratorEvent(orch_event) => self.apply_orch_event(orch_event),
            ServerEvent::ChatUpdated(chat) => {
                self.chat = Some(chat);
                self.bump_rev();
            }
            ServerEvent::ChatUserMessage(message) => {
                if !message.content.is_empty() {
                    self.dispatched_messages.push(message.content);
                }
                self.bump_rev();
            }
            ServerEvent::ChatError { error, .. } => {
                if !error.is_empty() {
                    self.status_toast = Some(error);
                }
                self.bump_rev();
            }
            ServerEvent::PermissionRequested(req) => {
                upsert_permission(&mut self.pending_permissions, req);
                self.bump_rev();
            }
            ServerEvent::PermissionResolved { id } => {
                self.pending_permissions.retain(|p| p.id != id);
                self.bump_rev();
            }
            ServerEvent::ApprovalRequested(rec) => {
                upsert_approval(&mut self.pending_approvals, rec);
                self.bump_rev();
            }
            ServerEvent::ApprovalResolved { id } => {
                self.pending_approvals.retain(|a| a.id != id);
                self.bump_rev();
            }
            ServerEvent::SettingsUpdated(settings) => {
                self.apply_app_settings(settings);
            }
            ServerEvent::SystemComputeUpdated(compute) => {
                self.apply_compute_snapshot(compute);
            }
            ServerEvent::WorkersUpdated(workers) => {
                self.workers = workers;
                self.bump_rev();
            }
            ServerEvent::RepoIndexUpdated(idx) => {
                if let Some(existing) = self
                    .repo_indexes
                    .iter_mut()
                    .find(|i| i.project_id == idx.project_id)
                {
                    *existing = idx;
                } else {
                    self.repo_indexes.push(idx);
                }
                self.bump_rev();
            }
            ServerEvent::SlackThreadUpdated(thread) => {
                if let Some(existing) = self.slack_threads.iter_mut().find(|t| t.id == thread.id) {
                    *existing = thread;
                } else {
                    self.slack_threads.insert(0, thread);
                }
                self.bump_rev();
            }
            ServerEvent::ChatDelta { .. }
            | ServerEvent::ChatDone { .. }
            | ServerEvent::Unknown { .. } => {}
        }
    }

    pub fn apply_orch_event(&mut self, event: OrchEvent) {
        match event {
            OrchEvent::TaskCreated { task } => {
                if let Some(ref act) = task.current_activity {
                    if !act.is_empty() {
                        self.live_activity.insert(task.id.clone(), act.clone());
                    }
                }
                let created_id = task.id.clone();
                upsert_task(&mut self.tasks, task);
                if self.selected_task_id.is_none() {
                    self.selected_task_id = Some(created_id);
                }
                self.clamp_deck_selection();
            }
            OrchEvent::TaskUpdated { task } => {
                if let Some(ref act) = task.current_activity {
                    if !act.is_empty() {
                        self.live_activity.insert(task.id.clone(), act.clone());
                    } else {
                        self.live_activity.remove(&task.id);
                    }
                } else if !task.status.is_active() {
                    self.live_activity.remove(&task.id);
                }
                upsert_task(&mut self.tasks, task);
                self.clamp_deck_selection();
            }
            OrchEvent::TaskProgress {
                task_id,
                activity,
                delta_preview,
                ..
            } => {
                let text = if !activity.is_empty() {
                    activity
                } else {
                    delta_preview.unwrap_or_default()
                };
                if !text.is_empty() {
                    self.live_activity.insert(task_id.clone(), text.clone());
                    if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                        task.current_activity = Some(text);
                    }
                }
            }
            OrchEvent::TaskTurnFinished {
                task_id,
                title,
                summary,
                ..
            } => {
                self.live_activity.remove(&task_id);
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    if !title.is_empty() {
                        task.title = title;
                    }
                    if !summary.is_empty() {
                        task.latest_summary = summary;
                    }
                    task.current_activity = None;
                }
            }
            OrchEvent::TaskCompleted {
                task_id,
                title,
                summary,
                artifacts,
            } => {
                self.live_activity.remove(&task_id);
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = OrchTaskStatus::Completed;
                    task.current_activity = None;
                    if !title.is_empty() {
                        task.title = title;
                    }
                    if !summary.is_empty() {
                        task.latest_summary = summary;
                    }
                }
                for artifact in artifacts {
                    upsert_artifact(&mut self.artifacts, artifact);
                }
                self.clamp_deck_selection();
            }
            OrchEvent::TaskFailed {
                task_id,
                title,
                error,
            } => {
                self.live_activity.remove(&task_id);
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = OrchTaskStatus::Failed;
                    task.current_activity = None;
                    if !title.is_empty() {
                        task.title = title;
                    }
                    if !error.is_empty() {
                        task.error = Some(error.clone());
                    }
                }
                if !error.is_empty() {
                    self.set_error_toast(format!("Task failed: {error}"));
                }
                self.clamp_deck_selection();
            }
            OrchEvent::TaskCancelled { task_id, title } => {
                self.live_activity.remove(&task_id);
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = OrchTaskStatus::Cancelled;
                    task.current_activity = None;
                    if !title.is_empty() {
                        task.title = title;
                    }
                }
                self.clamp_deck_selection();
            }
            OrchEvent::TaskDeleted { task_id, .. } => {
                self.tasks.retain(|t| t.id != task_id);
                self.decisions.retain(|d| d.task_id != task_id);
                self.artifacts.retain(|a| a.task_id != task_id);
                self.live_activity.remove(&task_id);
                if self.selected_task_id.as_deref() == Some(task_id.as_str()) {
                    self.selected_task_id = self
                        .selected_deck_card()
                        .map(|c| c.task_id)
                        .or_else(|| self.tasks.first().map(|t| t.id.clone()));
                }
                self.clamp_deck_selection();
            }
            OrchEvent::DecisionRequested {
                decision,
                artifacts,
                ..
            } => {
                let task_id = decision.task_id.clone();
                self.ensure_default_option(&decision);
                upsert_decision(&mut self.decisions, decision);
                for artifact in artifacts {
                    upsert_artifact(&mut self.artifacts, artifact);
                }
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = OrchTaskStatus::NeedsDecision;
                }
                self.clamp_deck_selection();
            }
            OrchEvent::DecisionUpdated { decision, .. } => {
                self.ensure_default_option(&decision);
                upsert_decision(&mut self.decisions, decision);
                self.clamp_deck_selection();
            }
            OrchEvent::DecisionResolved { decision, .. } => {
                upsert_decision(&mut self.decisions, decision);
                self.clamp_deck_selection();
            }
            OrchEvent::ArtifactPublished { artifact, .. }
            | OrchEvent::ArtifactUpdated { artifact, .. } => {
                upsert_artifact(&mut self.artifacts, artifact);
            }
            OrchEvent::PermissionRequested { permission, .. } => {
                if let Some(req) = permission {
                    upsert_permission(&mut self.pending_permissions, req);
                }
            }
            OrchEvent::PermissionResolved { permission_id, .. } => {
                if !permission_id.is_empty() {
                    self.pending_permissions.retain(|p| p.id != permission_id);
                }
            }
            OrchEvent::ApprovalRequested { approval, .. } => {
                if let Some(rec) = approval {
                    upsert_approval(&mut self.pending_approvals, rec);
                }
            }
            OrchEvent::ApprovalResolved { approval, id, .. } => {
                let resolved_id = approval
                    .as_ref()
                    .map(|a| a.id.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id.as_str());
                if !resolved_id.is_empty() {
                    self.pending_approvals.retain(|a| a.id != resolved_id);
                }
            }
            OrchEvent::TaskMergeCompleted { task_id, title, .. } => {
                self.live_activity.remove(&task_id);
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = OrchTaskStatus::Completed;
                    task.merge_in_progress = false;
                    task.merged_at = Some("just now".to_string());
                }
                if !title.is_empty() {
                    self.set_success_toast(format!("Merged: {title}"));
                }
                self.clamp_deck_selection();
            }
            OrchEvent::TaskMergeBlocked {
                task_id,
                title,
                error,
                blocker,
            } => {
                if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    task.merge_in_progress = false;
                }
                let label = if !title.is_empty() { title } else { task_id };
                let detail = if !error.trim().is_empty() {
                    error
                } else {
                    blocker
                        .as_ref()
                        .and_then(|b| b.get("summary"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                if detail.is_empty() {
                    self.set_warning_toast(format!("Merge blocked ({label})"));
                } else {
                    self.set_warning_toast(format!("Merge blocked ({label}): {detail}"));
                }
            }
            OrchEvent::TaskActivitySummaryUpdated { summary } => {
                let text = summary
                    .current_focus
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| summary.headline.trim())
                    .to_string();
                if !text.is_empty() {
                    self.live_activity
                        .insert(summary.task_id.clone(), text.clone());
                    if let Some(task) = self.tasks.iter_mut().find(|t| t.id == summary.task_id) {
                        task.current_activity = Some(text);
                    }
                }
            }
            OrchEvent::StandaloneChatUpdated { side_chat } => {
                self.upsert_standalone_chat(*side_chat);
            }
            OrchEvent::WakeupStatus { text } => {
                if !text.is_empty() {
                    self.set_info_toast(text);
                }
            }
            OrchEvent::PlanReplyUpdated { .. }
            | OrchEvent::PlanReplyProgress { .. }
            | OrchEvent::PlanSideChatUpdated { .. }
            | OrchEvent::ArtifactSideChatUpdated { .. }
            | OrchEvent::PlanExplainerStatus { .. }
            | OrchEvent::McpSetupUpdated { .. }
            | OrchEvent::TaskTestRunUpdated { .. }
            | OrchEvent::Unknown => {}
        }
        self.refresh_linear_summary();
        self.bump_rev();
    }
}

fn upsert_permission(list: &mut Vec<PermissionRequestEvent>, item: PermissionRequestEvent) {
    if let Some(existing) = list.iter_mut().find(|p| p.id == item.id) {
        *existing = item;
    } else {
        list.push(item);
    }
}

fn upsert_approval(list: &mut Vec<ApprovalRequestRecord>, item: ApprovalRequestRecord) {
    if let Some(existing) = list.iter_mut().find(|a| a.id == item.id) {
        *existing = item;
    } else {
        list.push(item);
    }
}

fn upsert_task(tasks: &mut Vec<OrchTask>, task: OrchTask) {
    if let Some(existing) = tasks.iter_mut().find(|t| t.id == task.id) {
        *existing = task;
    } else {
        tasks.push(task);
    }
}

fn upsert_decision(decisions: &mut Vec<OrchDecision>, decision: OrchDecision) {
    if let Some(existing) = decisions.iter_mut().find(|d| d.id == decision.id) {
        *existing = decision;
    } else {
        decisions.push(decision);
    }
}

fn upsert_artifact(artifacts: &mut Vec<OrchArtifact>, artifact: OrchArtifact) {
    if let Some(existing) = artifacts.iter_mut().find(|a| a.id == artifact.id) {
        *existing = artifact;
    } else {
        artifacts.push(artifact);
    }
}

fn extract_activity_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Object(map) => ["activity", "text", "label", "summary"]
            .iter()
            .find_map(|key| map.get(*key).and_then(Value::as_str))
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn demo_state_matches_pixel_fruit_shop_dataset_and_six_deck_cards() {
        let state = AppState::demo();
        assert_eq!(state.connection, ConnectionStatus::Demo);
        assert_eq!(state.tasks.len(), 9);
        assert_eq!(state.decisions.len(), 2);
        assert_eq!(state.artifacts.len(), 3);
        assert_eq!(state.selected_deck_index, 1);
        assert_eq!(state.selected_task_id.as_deref(), Some("otask_fruit_5"));
        assert_eq!(state.plan_step, 0);
        assert!(state.plan_note.is_empty());
        assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
        assert!(state.threads_dock_expanded);
        assert_eq!(state.perf_cpu_pct, 19);
        assert_eq!(state.perf_gpu_pct, None);
        assert_eq!(state.perf_ram_pct, 61);
        assert_eq!(state.perf_slots_used, 3);
        assert_eq!(state.perf_slots_total, 4);
        assert_eq!(state.linear_summary, "2 in review · 3 Linear");
        assert_eq!(state.failed_count, 2);
        assert_eq!(state.history_count, 3);

        let cards = state.deck_cards();
        assert_eq!(cards.len(), 6);

        assert_eq!(cards[0].kind, DeckCardKind::Decision);
        assert_eq!(cards[0].task_id, "otask_fruit_4");
        assert_eq!(cards[0].decision_id.as_deref(), Some("odec_fruit_4"));

        assert_eq!(cards[1].kind, DeckCardKind::Plan);
        assert_eq!(cards[1].task_id, "otask_fruit_5");
        assert_eq!(cards[1].decision_id.as_deref(), Some("odec_plan_fruit_5"));
        assert_eq!(cards[1].title, "Plan: gift wrapping");

        assert_eq!(cards[2].kind, DeckCardKind::Permission);
        assert_eq!(cards[2].task_id, "otask_pfs_9");
        assert_eq!(cards[2].decision_id, None);
        assert_eq!(cards[2].title, "Check the basket tests still pass");

        assert_eq!(cards[3].kind, DeckCardKind::Review);
        assert_eq!(cards[3].task_id, "otask_fruit_1");
        assert_eq!(cards[3].subtitle, "roger/discount-codes-126e37");

        assert_eq!(cards[4].kind, DeckCardKind::Review);
        assert_eq!(cards[4].task_id, "otask_fruit_2");
        assert_eq!(cards[4].subtitle, "roger/winter-harvest-banner");

        assert_eq!(cards[5].kind, DeckCardKind::Audit);
        assert_eq!(cards[5].task_id, "otask_pfs_10");
        assert_eq!(cards[5].title, "Find out which fruit sells out first");

        let spec = state.artifacts_for_decision("odec_plan_fruit_5");
        assert_eq!(spec.len(), 1);
        assert_eq!(spec[0].kind, "spec");
        let spec_body = spec[0].content.as_deref().unwrap();
        assert!(spec_body.contains("## Basket"));
        assert!(spec_body.contains("## Price"));
        assert!(spec_body.contains("## Checks"));

        let diff = state.artifacts_for_task("otask_fruit_1");
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].kind, "diff");

        let running_pfs5 = state.task_by_id("otask_pfs_5").unwrap();
        assert_eq!(running_pfs5.status, OrchTaskStatus::Running);
        assert_eq!(
            state.live_activity.get("otask_pfs_5").map(String::as_str),
            Some("Building · Claude Haiku 5.5 (Medium)")
        );

        let running_fruit3 = state.task_by_id("otask_fruit_3").unwrap();
        assert_eq!(running_fruit3.status, OrchTaskStatus::Running);
        assert_eq!(
            state.live_activity.get("otask_fruit_3").map(String::as_str),
            Some("Building · Claude Haiku 5.5 (Medium)")
        );

        let blocked = state.task_by_id("otask_pfs_8").unwrap();
        assert_eq!(blocked.status, OrchTaskStatus::Paused);
        assert_eq!(
            blocked.block_note.as_deref(),
            Some("The box depends on how gift wrapping is planned.")
        );
    }

    #[test]
    fn filtered_tasks_respects_sidebar_filter() {
        let mut state = AppState::demo();
        assert_eq!(state.filtered_tasks().len(), 9);

        state.apply_action(UiAction::SelectSidebarFilter(TaskFilter::Active));
        assert_eq!(state.filtered_tasks().len(), 2);

        state.apply_action(UiAction::SelectSidebarFilter(TaskFilter::NeedsAction));
        assert_eq!(state.filtered_tasks().len(), 5);

        state.apply_action(UiAction::SelectSidebarFilter(TaskFilter::Completed));
        assert_eq!(state.filtered_tasks().len(), 1);
        assert_eq!(state.filtered_tasks()[0].id, "otask_pfs_10");
    }

    #[test]
    fn apply_action_handles_navigation_plan_stepper_dock_canvas_approval_and_theme() {
        let mut state = AppState::demo();
        assert_eq!(state.selected_deck_index, 1);

        state.apply_action(UiAction::SetPlanStep(2));
        assert_eq!(state.plan_step, 2);

        state.apply_action(UiAction::PlanNoteInput("Include ribbon colour".to_string()));
        assert_eq!(state.plan_note, "Include ribbon colour");

        state.apply_action(UiAction::ToggleThreadsDock);
        assert!(!state.threads_dock_expanded);
        state.apply_action(UiAction::ToggleThreadsDock);
        assert!(state.threads_dock_expanded);

        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
        assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        assert_eq!(state.canvas_mode, CanvasMode::Cards);

        state.apply_action(UiAction::PrevDeckCard);
        assert_eq!(state.selected_deck_index, 0);
        assert_eq!(state.plan_step, 0);
        assert_eq!(state.selected_task_id.as_deref(), Some("otask_fruit_4"));

        state.apply_action(UiAction::SetPlanStep(1));
        state.apply_action(UiAction::NextDeckCard);
        assert_eq!(state.selected_deck_index, 1);
        assert_eq!(state.plan_step, 0);
        assert_eq!(state.selected_task_id.as_deref(), Some("otask_fruit_5"));

        state.apply_action(UiAction::SetPlanStep(2));
        state.apply_action(UiAction::SelectDeckIndex(2));
        assert_eq!(state.selected_deck_index, 2);
        assert_eq!(state.plan_step, 0);
        assert_eq!(state.selected_task_id.as_deref(), Some("otask_pfs_9"));

        state.apply_action(UiAction::SelectDecisionOption {
            decision_id: "odec_fruit_4".to_string(),
            option_id: "opt_session_storage".to_string(),
        });
        assert_eq!(
            state.selected_option_for("odec_fruit_4"),
            Some("opt_session_storage")
        );

        let effect = state.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_fruit_4".to_string(),
        });
        match effect {
            Some(BackendEffect::ResolveDecision { decision_id, body }) => {
                assert_eq!(decision_id, "odec_fruit_4");
                assert_eq!(body.option_id.as_deref(), Some("opt_session_storage"));
                assert_eq!(body.answer.as_deref(), Some("Until the tab closes"));
                assert_eq!(body.action.as_deref(), Some("approve"));
                assert_eq!(body.resume, Some(true));
            }
            other => panic!("unexpected effect: {:?}", other),
        }

        assert_eq!(
            state.decision_by_id("odec_fruit_4").unwrap().status,
            "resolved"
        );
        assert_eq!(
            state.task_by_id("otask_fruit_4").unwrap().status,
            OrchTaskStatus::Running
        );
        assert_eq!(state.deck_cards().len(), 5);

        state.apply_action(UiAction::CycleTheme);
        assert_eq!(state.theme, ThemeMode::Light);
        state.apply_action(UiAction::SetTheme(ThemeMode::Dark));
        assert_eq!(state.theme, ThemeMode::Dark);

        state.apply_action(UiAction::CycleAccent);
        assert_eq!(state.accent, AccentName::Blue);
        state.apply_action(UiAction::SetAccent(AccentName::Amber));
        assert_eq!(state.accent, AccentName::Amber);

        state.apply_action(UiAction::ToggleAutonomous);
        assert!(state.autonomous_mode);
    }

    #[test]
    fn composer_submit_creates_demo_task_in_demo_mode_and_emits_effect_in_live_mode() {
        let mut state = AppState::demo();
        state.apply_action(UiAction::ComposerInput(
            "Add keyboard shortcut hints".to_string(),
        ));
        let demo_effect = state.apply_action(UiAction::SubmitComposer);
        assert!(demo_effect.is_none());
        assert!(state.composer_text.is_empty());
        assert_eq!(state.dispatched_messages, vec!["Add keyboard shortcut hints"]);
        assert_eq!(state.tasks.len(), 10);
        assert_eq!(state.tasks.last().unwrap().ticket_number, 11);

        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::ComposerInput("Ship release notes".to_string()));
        let live_effect = state.apply_action(UiAction::SubmitComposer);
        assert!(state.composer_text.is_empty());
        match live_effect {
            Some(BackendEffect::SendLauncherMessage { chat_id, content }) => {
                assert_eq!(chat_id.as_deref(), Some("chat_pixel_fruit_shop"));
                assert_eq!(content, "Ship release notes");
            }
            other => panic!("unexpected effect: {:?}", other),
        }
    }

    #[test]
    fn apply_server_event_mutates_tasks_decisions_artifacts_and_activity() {
        let mut state = AppState::demo();

        let new_task = OrchTask {
            id: "otask_300".to_string(),
            ticket_number: 300,
            title: "Live WebSocket Task".to_string(),
            status: OrchTaskStatus::Running,
            ..OrchTask::default()
        };
        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated {
            task: new_task,
        }));
        assert!(state.task_by_id("otask_300").is_some());

        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskProgress {
            task_id: "otask_300".to_string(),
            activity: "Compiling shaders".to_string(),
            tool_call: None,
            delta_preview: None,
        }));
        assert_eq!(
            state.live_activity.get("otask_300").map(String::as_str),
            Some("Compiling shaders")
        );

        let art = OrchArtifact {
            id: "oart_300".to_string(),
            task_id: "otask_300".to_string(),
            kind: "report".to_string(),
            title: "Build report".to_string(),
            content: Some("All green".to_string()),
            metadata: json!({}),
            ..OrchArtifact::default()
        };
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::ArtifactPublished {
                artifact: art,
                task_title: "Live WebSocket Task".to_string(),
                by_roger: true,
            },
        ));
        assert_eq!(state.artifacts_for_task("otask_300").len(), 1);

        let dec = OrchDecision {
            id: "odec_300".to_string(),
            task_id: "otask_300".to_string(),
            kind: "decision".to_string(),
            title: "Shader precision".to_string(),
            status: "pending".to_string(),
            options: vec![OrchDecisionOption {
                id: "f32".to_string(),
                label: "Full f32".to_string(),
                description: None,
                recommended: true,
            }],
            ..OrchDecision::default()
        };
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::DecisionRequested {
                decision: dec.clone(),
                task_title: "Live WebSocket Task".to_string(),
                artifacts: Vec::new(),
            },
        ));
        assert_eq!(state.selected_option_for("odec_300"), Some("f32"));
        assert_eq!(
            state.task_by_id("otask_300").unwrap().status,
            OrchTaskStatus::NeedsDecision
        );

        let mut resolved_dec = dec;
        resolved_dec.status = "resolved".to_string();
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::DecisionResolved {
                decision: resolved_dec,
                task_title: "Live WebSocket Task".to_string(),
            },
        ));
        assert_eq!(state.decision_by_id("odec_300").unwrap().status, "resolved");

        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCompleted {
            task_id: "otask_300".to_string(),
            title: "Live WebSocket Task".to_string(),
            summary: "Done".to_string(),
            artifacts: Vec::new(),
        }));
        assert_eq!(
            state.task_by_id("otask_300").unwrap().status,
            OrchTaskStatus::Completed
        );
        assert!(!state.live_activity.contains_key("otask_300"));

        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::WakeupStatus {
            text: "Orchestrator idle".to_string(),
        }));
        assert_eq!(state.status_toast.as_deref(), Some("Orchestrator idle"));

        state.apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskDeleted {
            task_id: "otask_300".to_string(),
            title: "Live WebSocket Task".to_string(),
            merged: false,
        }));
        assert!(state.task_by_id("otask_300").is_none());
        assert!(state.artifacts_for_task("otask_300").is_empty());
    }

    #[test]
    fn backend_client_ws_url_and_backoff_work() {
        let client_default = BackendClient::new("", None);
        assert_eq!(client_default.base_url(), DEFAULT_BACKEND_URL);
        assert_eq!(client_default.ws_url(), "ws://127.0.0.1:47821/api/ws");

        let client_http_token =
            BackendClient::new("http://127.0.0.1:47821/", Some("tok_123".to_string()));
        assert_eq!(
            client_http_token.ws_url(),
            "ws://127.0.0.1:47821/api/ws?token=tok_123"
        );

        let client_https =
            BackendClient::new("https://roger.local:8443", Some("a+b".to_string()));
        assert_eq!(
            client_https.ws_url(),
            "wss://roger.local:8443/api/ws?token=a%2Bb"
        );

        let client_empty_token =
            BackendClient::new("http://127.0.0.1:47821", Some("   ".to_string()));
        assert_eq!(client_empty_token.ws_url(), "ws://127.0.0.1:47821/api/ws");

        assert_eq!(reconnect_backoff_ms(0), 1000);
        assert_eq!(reconnect_backoff_ms(1), 1600);
        assert_eq!(reconnect_backoff_ms(2), 2560);
        assert_eq!(reconnect_backoff_ms(10), 10_000);
    }

    #[test]
    fn apply_snapshot_and_remaining_actions_behave_cleanly() {
        let mut state = AppState::default();
        let demo = AppState::demo();
        state.apply_snapshot(OrchestratorSnapshot {
            chat: demo.chat.clone(),
            tasks: demo.tasks.clone(),
            decisions: demo.decisions.clone(),
            artifacts: demo.artifacts.clone(),
            live_task_activity: json!({
                "otask_fruit_3": { "activity": "Drawing the watermelon sprite" }
            }),
            ..OrchestratorSnapshot::default()
        });
        assert_eq!(state.tasks.len(), 9);
        assert_eq!(
            state.live_activity.get("otask_fruit_3").map(String::as_str),
            Some("Drawing the watermelon sprite")
        );
        assert_eq!(
            state.selected_option_for("odec_plan_fruit_5"),
            Some("opt_per_basket")
        );

        state.apply_action(UiAction::PlanNoteInput("Use flat basket fee".to_string()));
        let revise = state.apply_action(UiAction::ReviseDecision {
            decision_id: "odec_plan_fruit_5".to_string(),
        });
        assert!(matches!(
            revise,
            Some(BackendEffect::ResolveDecision { ref decision_id, ref body })
                if decision_id == "odec_plan_fruit_5"
                    && body.action.as_deref() == Some("revise")
                    && body.answer.as_deref() == Some("Use flat basket fee")
        ));
        assert!(state.plan_note.is_empty());

        state.apply_action(UiAction::DismissDeckCard("odec_fruit_4".to_string()));
        state.apply_action(UiAction::DismissDeckCard("permission:otask_pfs_9".to_string()));
        assert_eq!(state.deck_cards().len(), 3);
        assert_eq!(state.deck_cards()[0].kind, DeckCardKind::Review);

        let merge_eff = state.apply_action(UiAction::MergeTask("otask_fruit_1".to_string()));
        assert!(matches!(
            merge_eff,
            Some(BackendEffect::MergeTask { ref task_id }) if task_id == "otask_fruit_1"
        ));
        assert_eq!(
            state.task_by_id("otask_fruit_1").unwrap().status,
            OrchTaskStatus::Completed
        );
        assert_eq!(state.deck_cards().len(), 2);

        state.apply_action(UiAction::AcceptTask("otask_fruit_2".to_string()));
        state.apply_action(UiAction::AcceptTask("otask_pfs_10".to_string()));
        assert!(state.deck_cards().is_empty());

        assert!(matches!(
            state.apply_action(UiAction::ToggleQuickEntry),
            Some(BackendEffect::ToggleQuickEntry)
        ));
        assert_eq!(state.view_mode, ViewMode::QuickEntry);

        assert!(matches!(
            state.apply_action(UiAction::ReloadTokens),
            Some(BackendEffect::ReloadTokens)
        ));
        assert!(matches!(
            state.apply_action(UiAction::ReloadViews),
            Some(BackendEffect::ReloadViews)
        ));

        let shared = SharedAppState::demo();
        shared.apply_action(UiAction::CycleTheme);
        assert_eq!(shared.snapshot().theme, ThemeMode::Light);

        let serialized = serde_json::to_string(&shared.snapshot()).unwrap();
        let roundtrip: AppState = serde_json::from_str(&serialized).unwrap();
        assert_eq!(roundtrip.tasks.len(), 9);
        assert_eq!(roundtrip.theme, ThemeMode::Light);
        assert_eq!(roundtrip.perf_cpu_pct, 19);
        assert_eq!(roundtrip.linear_summary, "2 in review · 3 Linear");

        let legacy_json = r#"{
            "connection": "Demo",
            "backend_url": "http://127.0.0.1:47821",
            "theme": "Dark",
            "accent": "Indigo",
            "view_mode": "Main",
            "chat": null,
            "tasks": [],
            "decisions": [],
            "artifacts": [],
            "selected_task_id": null,
            "selected_deck_index": 0,
            "selected_options": {},
            "sidebar_filter": "All",
            "autonomous_mode": false,
            "composer_text": "",
            "status_toast": null,
            "live_activity": {},
            "dispatched_messages": []
        }"#;
        let legacy: AppState = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.plan_step, 0);
        assert_eq!(legacy.canvas_mode, CanvasMode::Orbit25);
        assert!(legacy.threads_dock_expanded);
        assert_eq!(legacy.perf_cpu_pct, 19);
        assert_eq!(legacy.perf_gpu_pct, None);
        assert_eq!(legacy.perf_ram_pct, 61);
        assert_eq!(legacy.perf_slots_used, 3);
        assert_eq!(legacy.perf_slots_total, 4);
        assert_eq!(legacy.linear_summary, "2 in review · 3 Linear");
        assert_eq!(legacy.failed_count, 2);
        assert_eq!(legacy.history_count, 3);
    }

    #[test]
    fn multi_input_routing_and_lifecycle_and_overlay_exclusion_work() {
        let mut state = AppState::demo();
        assert_eq!(state.history_tasks.len(), 3);
        assert_eq!(state.failed_tasks.len(), 2);
        assert_eq!(state.in_review_count(), 2);

        state.apply_action(UiAction::FocusInput(TextInputTarget::CardNote));
        state.apply_action(UiAction::TypeText("Keep ribbon blue!".to_string()));
        state.apply_action(UiAction::BackspaceInput);
        assert_eq!(state.card_note_text, "Keep ribbon blue");
        assert_eq!(state.plan_note, "Keep ribbon blue");
        state.apply_action(UiAction::SubmitActiveInput);
        assert!(state.card_note_text.is_empty());
        assert_eq!(state.status_toast.as_deref(), Some("Note sent to thread"));

        state.apply_action(UiAction::FocusInput(TextInputTarget::Discuss));
        state.apply_action(UiAction::TypeText("What about edge cases?".to_string()));
        state.apply_action(UiAction::SubmitActiveInput);
        assert!(state.discuss_input_text.is_empty());
        assert_eq!(state.discuss_messages.len(), 2);

        state.apply_action(UiAction::FocusInput(TextInputTarget::Inspector));
        state.apply_action(UiAction::TypeText("Add unit test".to_string()));
        state.apply_action(UiAction::SubmitActiveInput);
        assert!(state.inspector_input_text.is_empty());
        assert_eq!(state.status_toast.as_deref(), Some("Follow-up sent"));

        state.apply_action(UiAction::FocusInput(TextInputTarget::SettingsSearch));
        state.apply_action(UiAction::TypeText("theme".to_string()));
        assert_eq!(state.settings_search_text, "theme");
        assert_eq!(state.settings_search, "theme");

        state.apply_action(UiAction::FocusInput(TextInputTarget::CustomDecision));
        state.apply_action(UiAction::TypeText("Use IndexedDB".to_string()));
        state.apply_action(UiAction::SubmitActiveInput);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Custom instruction saved")
        );

        state.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_plan_fruit_5".to_string(),
        });
        let fruit_5 = state.task_by_id("otask_fruit_5").unwrap();
        assert_eq!(fruit_5.status, OrchTaskStatus::Running);
        assert_eq!(fruit_5.work_stage, "implement");

        state.apply_action(UiAction::MergeTask("otask_fruit_1".to_string()));
        assert!(!state.tasks.iter().any(|t| t.id == "otask_fruit_1"));
        assert_eq!(state.history_tasks.len(), 4);
        assert_eq!(state.history_count, 4);
        assert_eq!(state.in_review_count(), 1);
        assert_eq!(state.linear_summary, "1 in review · 3 Linear");

        state.apply_action(UiAction::DenyPermission {
            task_id: "otask_pfs_9".to_string(),
            decision_id: String::new(),
        });
        assert!(!state.tasks.iter().any(|t| t.id == "otask_pfs_9"));
        assert_eq!(
            state.task_by_id("otask_pfs_9").unwrap().status,
            OrchTaskStatus::Cancelled
        );
        assert_eq!(state.failed_count, 3);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Permission denied · thread cancelled")
        );

        state.status_toast = None;
        state.apply_action(UiAction::StartAuditThreads);
        assert!(state.status_toast.is_none());
        let tasks_before = state.tasks.len();
        state.apply_action(UiAction::ToggleAuditSuggestion("sact_low_stock".to_string()));
        state.apply_action(UiAction::StartAuditThreads);
        assert_eq!(state.tasks.len(), tasks_before + 1);
        assert_eq!(state.tasks.last().unwrap().model, "Claude Haiku 5.5 (Medium)");
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Started 1 follow-up thread")
        );

        state.apply_action(UiAction::DismissDeckCard("odec_fruit_4".to_string()));
        assert!(!state.deck_cards().iter().any(|c| c.task_id == "otask_fruit_4"));
        state.apply_action(UiAction::SelectTask("otask_fruit_4".to_string()));
        assert!(state.deck_cards().iter().any(|c| c.task_id == "otask_fruit_4"));

        state.apply_action(UiAction::SetCanvasStyle(CanvasStyle::Orbit25Light));
        assert_eq!(state.theme, ThemeMode::Light);
        assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
        state.apply_action(UiAction::SetTheme(ThemeMode::Dark));
        assert_eq!(state.canvas_style, CanvasStyle::Orbit25);

        state.apply_action(UiAction::ToggleSlackPanel);
        assert!(state.slack_panel_open);
        state.apply_action(UiAction::OpenSettings(SettingsSection::General));
        assert!(state.settings_open);
        assert!(!state.slack_panel_open);
        assert_eq!(state.active_input, TextInputTarget::Launcher);
        state.apply_action(UiAction::CloseOverlay);
        assert!(!state.settings_open);

        state.apply_action(UiAction::ToggleClaudeAgent);
        assert!(!state.claude_agent_enabled);
        state.apply_action(UiAction::SetImpactZoom(15));
        assert_eq!(state.impact_zoom_pct, 120);
        state.apply_action(UiAction::TogglePerfMetric("gpu".to_string()));
        assert!(!state.perf_show_gpu);
        state.apply_action(UiAction::RevokeApproval("rule_npm_test".to_string()));
        assert_eq!(state.revoked_approvals, vec!["rule_npm_test"]);
        state.apply_action(UiAction::CycleProviderModel("claude".to_string()));
        assert_eq!(state.provider_model_idx.get("claude"), Some(&1));
        state.apply_action(UiAction::CycleSetupEffort("coding".to_string()));
        assert_eq!(
            state.setup_effort_overrides.get("coding").map(String::as_str),
            Some("High")
        );
    }

    #[test]
    fn empty_live_and_bootstrap_hydrate_cleanly_without_demo_bleed() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", true);
        assert_eq!(state.connection, ConnectionStatus::Connecting);
        assert!(state.read_only);
        assert_eq!(state.perf_cpu_pct, 0);
        assert_eq!(state.perf_ram_pct, 0);
        assert_eq!(state.history_count, 0);
        assert_eq!(state.failed_count, 0);
        assert_eq!(state.linear_summary, "0 in review");

        let bundle = StateSnapshotBundle {
            captured_at: "unix:1700000000".to_string(),
            source_url: Some("http://127.0.0.1:47821".to_string()),
            orchestrator: OrchestratorSnapshot {
                chat: Some(Chat {
                    id: "chat_live".to_string(),
                    title: "Orchestrator".to_string(),
                    ..Chat::default()
                }),
                tasks: vec![
                    OrchTask {
                        id: "t_run".to_string(),
                        ticket_number: 1,
                        title: "Running work".to_string(),
                        status: OrchTaskStatus::Running,
                        project_id: Some("proj_1".to_string()),
                        ..OrchTask::default()
                    },
                    OrchTask {
                        id: "t_merged".to_string(),
                        ticket_number: 2,
                        title: "Shipped PR".to_string(),
                        status: OrchTaskStatus::Completed,
                        merged_at: Some("2026-12-26T09:00:00Z".to_string()),
                        ..OrchTask::default()
                    },
                    OrchTask {
                        id: "t_failed".to_string(),
                        ticket_number: 3,
                        title: "Broken build".to_string(),
                        status: OrchTaskStatus::Failed,
                        ..OrchTask::default()
                    },
                ],
                ..OrchestratorSnapshot::default()
            },
            projects: vec![Project {
                id: "proj_1".to_string(),
                name: "roger-rust".to_string(),
                path: "/tmp/roger-rust".to_string(),
                color: "#6366f1".to_string(),
                ..Project::default()
            }],
            compute: Some(ComputeSnapshot {
                cpu_pct: 42.4,
                gpu_pct: Some(15.2),
                ram_pct: 64.9,
                ram_used_gb: 31.1,
                ram_total_gb: 48.0,
                active_tasks: 1,
                max_concurrent_tasks: 6,
                caps_enabled: true,
                ..ComputeSnapshot::default()
            }),
            ..StateSnapshotBundle::default()
        };

        state.apply_bootstrap(bundle);
        assert_eq!(state.tasks.len(), 1);
        assert_eq!(state.history_tasks.len(), 1);
        assert_eq!(state.failed_tasks.len(), 1);
        assert_eq!(state.history_count, 1);
        assert_eq!(state.failed_count, 1);
        assert_eq!(state.perf_cpu_pct, 42);
        assert_eq!(state.perf_gpu_pct, Some(15));
        assert_eq!(state.perf_ram_pct, 65);
        assert_eq!(state.perf_slots_used, 1);
        assert_eq!(state.perf_slots_total, 6);
        assert_eq!(state.planet_names(), vec!["roger-rust"]);
        assert_eq!(
            state.project_name_for(Some("proj_1")).as_deref(),
            Some("roger-rust")
        );

        // Read-only guard blocks mutating actions in live mode without altering task list
        let eff = state.apply_action(UiAction::MergeTask("t_run".to_string()));
        assert!(eff.is_none());
        assert!(state
            .status_toast
            .as_deref()
            .unwrap_or_default()
            .contains("Read-only mode"));

        // Non-mutating lazy Inspector fetch is still allowed in read-only mode
        let fetch_eff = state.apply_action(UiAction::OpenInspector {
            task_id: "t_run".to_string(),
            tab: InspectorTab::Diff,
        });
        assert!(matches!(
            fetch_eff,
            Some(BackendEffect::FetchTaskDiff { ref task_id }) if task_id == "t_run"
        ));
    }

    #[test]
    fn snapshot_bundle_and_hot_view_projection_work() {
        let mut bundle = StateSnapshotBundle::default();
        bundle.task_diffs.insert(
            "t_a".to_string(),
            GitDiffResponse {
                available: true,
                raw_diff: "+big diff a".to_string(),
                ..GitDiffResponse::default()
            },
        );
        bundle.task_diffs.insert(
            "t_b".to_string(),
            GitDiffResponse {
                available: true,
                raw_diff: "+big diff b".to_string(),
                ..GitDiffResponse::default()
            },
        );
        let mut state = AppState::from_snapshot_bundle(bundle, "dev-state.json");
        assert!(state.connection.is_snapshot());
        assert!(state.read_only);
        assert_eq!(state.connection.mode_badge(true), "SNAPSHOT");

        state.inspector_task_id = Some("t_a".to_string());
        let projected = state.hot_view_projection();
        assert!(projected.task_diffs.contains_key("t_a"));
        assert!(!projected.task_diffs.contains_key("t_b"));

        let ro_client = BackendClient::new(DEFAULT_BACKEND_URL, None).with_read_only(true);
        assert!(ro_client.is_read_only());
    }

    #[test]
    fn split_brain_running_task_stays_out_of_deck_cards_and_attention() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.tasks = vec![
            OrchTask {
                id: "otask_split_plan".to_string(),
                ticket_number: 21,
                title: "Split-brain plan".to_string(),
                status: OrchTaskStatus::Running,
                ..OrchTask::default()
            },
            OrchTask {
                id: "otask_split_dec".to_string(),
                ticket_number: 22,
                title: "Split-brain decision".to_string(),
                status: OrchTaskStatus::Testing,
                ..OrchTask::default()
            },
            OrchTask {
                id: "otask_real_plan".to_string(),
                ticket_number: 23,
                title: "Real waiting plan".to_string(),
                status: OrchTaskStatus::NeedsDecision,
                ..OrchTask::default()
            },
        ];
        state.decisions = vec![
            OrchDecision {
                id: "d_stale_plan".to_string(),
                task_id: "otask_split_plan".to_string(),
                kind: "plan".to_string(),
                status: "pending".to_string(),
                ..OrchDecision::default()
            },
            OrchDecision {
                id: "d_stale_dec".to_string(),
                task_id: "otask_split_dec".to_string(),
                kind: "decision".to_string(),
                status: "pending".to_string(),
                ..OrchDecision::default()
            },
            OrchDecision {
                id: "d_real_plan".to_string(),
                task_id: "otask_real_plan".to_string(),
                kind: "plan".to_string(),
                status: "pending".to_string(),
                ..OrchDecision::default()
            },
        ];

        let card_task_ids: Vec<String> = state.deck_cards().into_iter().map(|c| c.task_id).collect();
        assert_eq!(card_task_ids, vec!["otask_real_plan"]);
        assert_eq!(state.needs_attention_task_ids(), vec!["otask_real_plan"]);

        // New follow-up turn supersedes pending plan with outcome="revise".
        assert!(state.resolve_pending_decisions_for_new_turn(
            "otask_real_plan",
            Some("Adjust step 2")
        ));
        let resolved = state.decision_by_id("d_real_plan").unwrap();
        assert_eq!(resolved.status, "resolved");
        assert_eq!(resolved.outcome.as_deref(), Some("revise"));
        assert_eq!(resolved.answer.as_deref(), Some("Adjust step 2"));
        assert!(state.deck_cards().is_empty());
    }

    #[test]
    fn standalone_chat_archive_restore_discard_and_read_only_guard() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.standalone_chats = vec![
            OrchStandaloneChat {
                id: "sc_1".to_string(),
                title: "First".to_string(),
                status: OrchStandaloneChatStatus::Open,
                position: 0,
                ..OrchStandaloneChat::default()
            },
            OrchStandaloneChat {
                id: "sc_2".to_string(),
                title: "Second".to_string(),
                status: OrchStandaloneChatStatus::Open,
                position: 1,
                ..OrchStandaloneChat::default()
            },
        ];
        state.active_standalone_chat_id = Some("sc_2".to_string());

        let eff = state.apply_action(UiAction::ArchiveStandaloneChat("sc_2".to_string()));
        assert!(matches!(eff, Some(BackendEffect::PatchStandaloneChat { .. })));
        assert_eq!(state.active_standalone_chat_id.as_deref(), Some("sc_1"));
        assert_eq!(state.open_standalone_chats().len(), 1);
        assert_eq!(state.archived_standalone_chats().len(), 1);

        let eff_restore = state.apply_action(UiAction::RestoreStandaloneChat("sc_2".to_string()));
        assert!(matches!(eff_restore, Some(BackendEffect::PatchStandaloneChat { .. })));
        assert_eq!(state.active_standalone_chat_id.as_deref(), Some("sc_2"));
        assert_eq!(state.open_standalone_chats().len(), 2);
        assert!(state.archived_standalone_chats().is_empty());

        let eff_model = state.apply_action(UiAction::SetStandaloneChatModel {
            chat_id: "sc_2".to_string(),
            model_override: Some("claude::sonnet-high".to_string()),
        });
        assert!(matches!(eff_model, Some(BackendEffect::PatchStandaloneChat { .. })));
        assert_eq!(
            state
                .active_standalone_chat()
                .and_then(|c| c.model_override.as_deref()),
            Some("claude::sonnet-high")
        );

        let eff_discard = state.apply_action(UiAction::DiscardStandaloneChat("sc_2".to_string()));
        assert!(matches!(eff_discard, Some(BackendEffect::DiscardStandaloneChat { .. })));
        assert_eq!(state.standalone_chats.len(), 1);
        assert_eq!(state.active_standalone_chat_id.as_deref(), Some("sc_1"));

        // Read-only mode blocks mutations on standalone chats.
        state.read_only = true;
        assert!(state
            .apply_action(UiAction::ArchiveStandaloneChat("sc_1".to_string()))
            .is_none());
        assert_eq!(state.open_standalone_chats().len(), 1);
    }

    #[test]
    fn repoless_launcher_and_cross_repo_handoff_preserve_null_project_and_source_links() {
        // Demo mode: strict project_id: None with no worktree/branch/project fallback
        let mut demo = AppState::demo();
        demo.chat = Some(Chat {
            id: "chat_demo".to_string(),
            project_id: Some("Pixel Fruit Shop".to_string()),
            ..Chat::default()
        });
        demo.apply_action(UiAction::SelectProject(Some(NO_REPO_PROJECT_ID.to_string())));
        demo.composer_text = "Compare metal vs wgpu".to_string();
        let before_len = demo.tasks.len();
        assert!(demo.apply_action(UiAction::SubmitComposer).is_none());
        assert_eq!(demo.tasks.len(), before_len + 1);
        let research = demo.tasks.last().unwrap().clone();
        assert!(research.project_id.is_none());
        assert!(research.branch.is_none());
        assert!(research.base_branch.is_none());
        assert!(research.worktree_path.is_none());
        assert_eq!(research.work_stage, "research");
        assert!(research.is_repoless());

        // Inspector refuses git-only tabs on repo-less threads
        demo.apply_action(UiAction::OpenInspector {
            task_id: research.id.clone(),
            tab: InspectorTab::Diff,
        });
        assert_eq!(demo.inspector_tab, InspectorTab::Activity);
        demo.apply_action(UiAction::SelectInspectorTab(InspectorTab::Impact));
        assert_eq!(demo.inspector_tab, InspectorTab::Activity);

        // Cross-repo Action in repo creates linked Plan task with source_task_ids
        demo.apply_action(UiAction::ActionTaskInRepo {
            source_task_id: research.id.clone(),
            project_id: "Pixel Fruit Shop".to_string(),
        });
        let handed_off = demo.tasks.last().unwrap();
        assert_eq!(handed_off.project_id.as_deref(), Some("Pixel Fruit Shop"));
        assert_eq!(handed_off.work_stage, "plan");
        assert_eq!(handed_off.source_task_ids, vec![research.id.clone()]);
        assert_eq!(
            demo.format_source_thread_ref(&research.id),
            research.work_key.clone().unwrap()
        );

        // Live mode: launcher prefixes [Repo-less research: omit project_id]
        let mut live = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        live.chat = Some(Chat {
            id: "chat_live".to_string(),
            project_id: Some("proj_1".to_string()),
            ..Chat::default()
        });
        live.projects = vec![
            Project {
                id: "proj_1".to_string(),
                name: "roger".to_string(),
                ticket_prefix: "RGR".to_string(),
                ..Project::default()
            },
            Project {
                id: "proj_2".to_string(),
                name: "roger-rust".to_string(),
                ticket_prefix: "RR".to_string(),
                ..Project::default()
            },
        ];
        live.tasks = vec![OrchTask {
            id: "otask_src".to_string(),
            ticket_number: 7,
            title: "Audit cross-repo sync".to_string(),
            status: OrchTaskStatus::Completed,
            project_id: None,
            work_stage: "research".to_string(),
            suggested_actions: vec![roger_protocol::OrchSuggestedAction {
                id: "act_1".to_string(),
                label: "Port to roger-rust".to_string(),
                prompt: "Implement parity".to_string(),
                kind: "plan".to_string(),
                project_id: Some("proj_2".to_string()),
                ..roger_protocol::OrchSuggestedAction::default()
            }],
            ..OrchTask::default()
        }];
        live.apply_action(UiAction::SelectProject(Some(NO_REPO_PROJECT_ID.to_string())));
        live.composer_text = "Survey native UI crates".to_string();
        match live.apply_action(UiAction::SubmitComposer) {
            Some(BackendEffect::SendLauncherMessage { content, .. }) => {
                assert_eq!(
                    content,
                    "[Repo-less research: omit project_id]\nSurvey native UI crates"
                );
            }
            other => panic!("expected SendLauncherMessage, got {:?}", other),
        }

        // Live StartAuditThreads respects action.project_id and sends source_task_ids
        live.apply_action(UiAction::ToggleAuditSuggestion("act_1".to_string()));
        match live.apply_action(UiAction::StartAuditThreads) {
            Some(BackendEffect::SpawnFollowupTasks {
                source_task_id,
                bodies,
            }) => {
                assert_eq!(source_task_id, "otask_src");
                assert_eq!(bodies.len(), 1);
                assert_eq!(bodies[0].project_id, Some(Some("proj_2".to_string())));
                assert_eq!(bodies[0].source_task_ids, vec!["otask_src".to_string()]);
                assert!(bodies[0].start_in_plan_mode);
            }
            other => panic!("expected SpawnFollowupTasks, got {:?}", other),
        }

        // Live StartAuditThreads with explicit No repo override emits Some(None) -> JSON null
        live.apply_action(UiAction::SelectAuditTargetProject(None));
        live.apply_action(UiAction::ToggleAuditSuggestion("act_1".to_string()));
        match live.apply_action(UiAction::StartAuditThreads) {
            Some(BackendEffect::SpawnFollowupTasks { bodies, .. }) => {
                assert_eq!(bodies[0].project_id, Some(None));
            }
            other => panic!("expected SpawnFollowupTasks with null project_id, got {:?}", other),
        }

        // Live ActionTaskInRepo emits explicit target project_id + source_task_ids
        match live.apply_action(UiAction::ActionTaskInRepo {
            source_task_id: "otask_src".to_string(),
            project_id: "proj_2".to_string(),
        }) {
            Some(BackendEffect::SpawnFollowupTasks {
                source_task_id,
                bodies,
            }) => {
                assert_eq!(source_task_id, "otask_src");
                assert_eq!(bodies[0].project_id, Some(Some("proj_2".to_string())));
                assert_eq!(bodies[0].source_task_ids, vec!["otask_src".to_string()]);
                assert!(bodies[0].start_in_plan_mode);
            }
            other => panic!("expected SpawnFollowupTasks, got {:?}", other),
        }

        // Live OpenInspector on repo-less task must NOT request Diff
        assert!(matches!(
            live.apply_action(UiAction::OpenInspector {
                task_id: "otask_src".to_string(),
                tab: InspectorTab::Diff,
            }),
            Some(BackendEffect::FetchTaskDetail { ref task_id }) if task_id == "otask_src"
        ));
        assert_eq!(live.inspector_tab, InspectorTab::Activity);
    }

    #[test]
    fn reload_dev_backend_failure_sets_error_toast_with_autofix_disabled() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        let build_error =
            "error[E0599]: no variant, associated function, or constant named `SiteShowcase` found for enum `SceneLayout` in the current scope";
        let error_status = DevBackendStatus {
            enabled: true,
            state: DevBackendState::Error,
            changed_files: vec!["src/creator/video/mod.rs".to_string()],
            error: Some(build_error.to_string()),
            ..Default::default()
        };
        state.dev_backend_status = DevBackendStatus {
            enabled: true,
            state: DevBackendState::Stale,
            changed_files: vec!["src/creator/video/mod.rs".to_string()],
            error: None,
            ..Default::default()
        };

        let eff = state.apply_action(UiAction::ReloadDevBackend);
        assert!(matches!(eff, Some(BackendEffect::ReloadDevBackend)));
        assert_eq!(state.dev_backend_status.state, DevBackendState::Building);
        // Busy state ignores duplicate click attempts.
        assert!(state.apply_action(UiAction::ReloadDevBackend).is_none());

        state.apply_dev_backend_reload_result(
            false,
            Some(build_error.to_string()),
            0,
            Some(error_status.clone()),
        );
        assert_eq!(state.dev_backend_status, error_status);
        assert_eq!(state.status_toast.as_deref(), Some(build_error));
        assert_eq!(state.status_toast_variant, ToastVariant::Error);
        assert!(!state.status_toast_auto_fix);
        assert!(!state.should_auto_fix_toast());

        // Fallback message when error string is missing.
        state.apply_dev_backend_reload_result(false, None, 0, None);
        assert_eq!(state.status_toast.as_deref(), Some("Backend build failed"));
        assert!(!state.should_auto_fix_toast());

        state.dev_backend_status.target = DevBuildTarget::App;
        state.dev_backend_status.state = DevBackendState::Stale;
        assert!(state.apply_action(UiAction::ReloadDevBackend).is_some());
        assert_eq!(state.dev_backend_status.state, DevBackendState::Reloading);

        // Success toast formats resumed thread count.
        state.apply_dev_backend_reload_result(
            true,
            None,
            1,
            Some(DevBackendStatus {
                enabled: true,
                state: DevBackendState::Clean,
                ..Default::default()
            }),
        );
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Backend reloaded — continuing 1 thread")
        );
        assert_eq!(state.status_toast_variant, ToastVariant::Success);
        assert!(!state.should_auto_fix_toast());

        // Regular error toast keeps auto-fix enabled.
        state.set_error_toast("unexpected crash");
        assert!(state.should_auto_fix_toast());

        // Info toast clears error variant and restores default auto-fix flag.
        state.apply_action(UiAction::ShowToast("Done".to_string()));
        assert_eq!(state.status_toast_variant, ToastVariant::Info);
        assert!(state.status_toast_auto_fix);
        assert!(!state.should_auto_fix_toast());
    }

    #[test]
    fn live_ws_orch_events_mutate_state_using_roger_wire_shapes() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.tasks.push(OrchTask {
            id: "otask_ws_1".to_string(),
            title: "Wire parity".to_string(),
            status: OrchTaskStatus::Running,
            merge_in_progress: true,
            ..OrchTask::default()
        });
        state.pending_permissions.push(PermissionRequestEvent {
            id: "perm_live".to_string(),
            title: "Run tests".to_string(),
            ..PermissionRequestEvent::default()
        });
        state.pending_approvals.push(ApprovalRequestRecord {
            id: "appr_live".to_string(),
            summary: "Push tag".to_string(),
            ..ApprovalRequestRecord::default()
        });

        let events = [
            r#"{"type":"orchestrator:event","payload":{"kind":"standalone_chat_updated","side_chat":{"id":"sc_ws","scope":"standalone","title":"Side thread","status":"open","position":0}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"task_activity_summary_updated","summary":{"task_id":"otask_ws_1","headline":"Checking parity","current_focus":"Auditing WS events","source":"helium","fingerprint":"f1","message_count":2,"tool_call_count":3,"updated_at":"2026-12-26T15:00:00Z"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"permission_resolved","task_id":"otask_ws_1","permission_id":"perm_live","outcome":"allow_once"}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"approval_resolved","task_id":"otask_ws_1","approval":{"id":"appr_live","status":"approved","summary":"Push tag"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"task_merge_blocked","task_id":"otask_ws_1","title":"Wire parity","error":"Dirty main branch","blocker":{"code":"dirty_primary","summary":"Dirty"}}}"#,
        ];

        for raw in events {
            let ev: ServerEvent = serde_json::from_str(raw).unwrap();
            state.apply_server_event(ev);
        }

        assert_eq!(state.standalone_chats.len(), 1);
        assert_eq!(state.standalone_chats[0].id, "sc_ws");
        assert_eq!(
            state.live_activity.get("otask_ws_1").map(String::as_str),
            Some("Auditing WS events")
        );
        assert_eq!(
            state
                .task_by_id("otask_ws_1")
                .unwrap()
                .current_activity
                .as_deref(),
            Some("Auditing WS events")
        );
        assert!(state.pending_permissions.is_empty());
        assert!(state.pending_approvals.is_empty());
        assert!(!state.task_by_id("otask_ws_1").unwrap().merge_in_progress);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Merge blocked (Wire parity): Dirty main branch")
        );
        assert_eq!(state.status_toast_variant, ToastVariant::Warning);
    }
}
