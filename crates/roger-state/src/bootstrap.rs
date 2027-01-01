use crate::events::{task_home, TaskHome};
use crate::logic::plan::plan_replies::merge_plan_reply_snapshot;
use crate::AppState;
use roger_core::{AccentName, CanvasMode, PerfDisplayStyle, ThemeMode};
use roger_protocol::*;

const MAX_CACHED_TASK_DATA: usize = 4;

impl AppState {
    pub fn apply_bootstrap(&mut self, mut bundle: StateSnapshotBundle) {
        let failures = std::mem::take(&mut bundle.failures);
        let loaded = |command: ApiCommand| {
            let key = command.key();
            failures.iter().all(|failure| failure.key != key)
        };
        self.report_missing(&failures);
        self.note_loaded();
        if loaded(ProjectCommand::List {}.into()) {
            self.projects = bundle.projects;
        }
        if loaded(ProjectCommand::RepoIndexes {}.into()) {
            self.repo_indexes = bundle.repo_indexes;
        }
        if loaded(WorkerCommand::List {}.into()) {
            self.workers = bundle.workers;
            self.sync_worker_alert();
        }
        if loaded(HubCommand::Info {}.into()) {
            self.apply_hub_info(bundle.this_machine, false);
        }
        if loaded(HubCommand::Workers {}.into()) {
            self.apply_hub_workers(bundle.hub_workers);
        }
        if loaded(SettingsCommand::ListAgents {}.into()) {
            self.receive_agents(bundle.agents);
        }
        if loaded(McpCommand::ListServers {}.into()) {
            self.mcp_servers = bundle.mcp_servers;
        }
        if !bundle.linear_issues.is_empty() {
            self.linear_issues = bundle.linear_issues;
        }
        self.task_diffs.extend(bundle.task_diffs);
        self.task_messages.extend(bundle.task_messages);
        if let Some(settings) = bundle.settings {
            self.apply_app_settings(settings);
        }
        if loaded(SlackCommand::Threads {}.into()) {
            self.receive_slack_threads(bundle.slack_threads);
        }
        if let Some(compute) = bundle.compute {
            self.apply_compute_snapshot(compute);
        }
        let chat_id = bundle.orchestrator.chat.as_ref().map(|c| c.id.clone());
        self.apply_snapshot(bundle.orchestrator);
        if let Some(chat_id) = chat_id {
            let messages = ChatCommand::Messages {
                chat_id: chat_id.clone(),
            };
            if loaded(messages.into()) {
                self.receive_history(&chat_id, bundle.chat_messages);
            }
        }
        // why: a connected socket reports live replies itself, and this copy can be older.
        if !self.connection.is_connected() && loaded(ChatCommand::ActiveStreams {}.into()) {
            self.sync_active_streams(bundle.active_streams);
        }
        self.restore_reply_cards();
        self.load_the_rest();
        self.load_hub_update();
        if self.connection.is_live() {
            self.check_first_run();
            self.notice_restart_resume();
            self.queue_catch_up();
        }
        self.sync_impact();
    }

    pub fn resync_after_reconnect(&mut self, bundle: StateSnapshotBundle) {
        self.apply_resync(bundle);
        self.enqueue(SettingsCommand::ProviderLimits {});
        self.enqueue(TaskCommand::RepoActivity {});
        if self.linear_loaded() || !self.linear_issues.is_empty() {
            let linear = self.load_linear_issues();
            self.pending_effects.extend(linear);
        }
        if let Some(task_id) = self.inspector_task_id.clone() {
            if let Some(artifact_id) = self.effective_artifact(&task_id).map(|a| a.id.clone()) {
                self.features.artifacts.contents.remove(&artifact_id);
                self.enqueue(ArtifactCommand::Content { artifact_id });
            }
            self.reload_task(&task_id);
        }
        if let Some(card) = self.selected_deck_card() {
            match card.kind {
                crate::DeckCardKind::Review
                | crate::DeckCardKind::Audit
                | crate::DeckCardKind::Results => {
                    self.enqueue(ReviewCommand::Diff {
                        task_id: card.task_id,
                    });
                }
                crate::DeckCardKind::Plan => {
                    if let Some(artifact_id) = self.effective_artifact(&card.task_id).map(|a| a.id.clone()) {
                        self.features.artifacts.contents.remove(&artifact_id);
                        self.enqueue(ArtifactCommand::Content { artifact_id });
                    }
                }
                _ => {}
            }
        }
        self.reload_terminals();
    }

    fn report_missing(&mut self, failures: &[LoadFailure]) {
        let Some(first) = failures.first() else {
            return;
        };
        let more = match failures.len() - 1 {
            0 => String::new(),
            count => format!(" ({count} more failed)"),
        };
        self.set_error_toast_no_autofix(format!("Couldn't {}: {}{more}", first.label, first.error));
    }

    /// why: the first screen can do without these.
    fn load_the_rest(&mut self) {
        self.enqueue(ChatCommand::Permissions {});
        self.enqueue(ChatCommand::Approvals {});
        self.enqueue(McpCommand::ListSetups {});
        self.enqueue(WorkerCommand::ListPairCards {});
        self.enqueue(ProjectCommand::ListRepoCards {});
        self.enqueue(RunCommand::ListTerminalCards {});
        self.enqueue(VaultCommand::Status {});
        self.enqueue(VaultCommand::ListCards {});
        self.reload_api_keys();
        self.enqueue(McpCommand::SignIns {});
        self.enqueue(ProjectCommand::OriginStatuses {});
        if self.features.settings.models.is_some() {
            return;
        }
        self.enqueue(SettingsCommand::Models { refresh: false });
        self.enqueue(SettingsCommand::IntegrationsStatus {});
        self.enqueue(SettingsCommand::ProviderLimits {});
        self.enqueue(SettingsCommand::ClaudeUsage { refresh: false });
        self.enqueue(SettingsCommand::AntigravityUsage { refresh: false });
        self.enqueue(SettingsCommand::AgentUpdates { refresh: false });
        self.enqueue(TaskCommand::RepoActivity {});
        self.enqueue(TaskCommand::ListRoutingFeedback {});
        self.enqueue(SettingsCommand::ExternalStatus {});
        self.enqueue(RunCommand::ListSandboxes {});
        let linear = self.load_linear_issues();
        self.pending_effects.extend(linear);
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
        if self.theme_override.is_none() {
            match settings.theme.to_ascii_lowercase().as_str() {
                "light" => {
                    self.theme = ThemeMode::Light;
                    self.theme_system = false;
                }
                "dark" => {
                    self.theme = ThemeMode::Dark;
                    self.theme_system = false;
                }
                "system" | "follow system" => {
                    self.theme_system = true;
                    self.theme = self.system_theme;
                }
                _ => {}
            }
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
        if settings
            .performance_strip_style
            .eq_ignore_ascii_case("compact")
        {
            self.perf_display_style = PerfDisplayStyle::Compact;
        } else if settings
            .performance_strip_style
            .eq_ignore_ascii_case("chips")
        {
            self.perf_display_style = PerfDisplayStyle::ThreeChip;
        }
        let mut settings = settings;
        let prev_canvas = self
            .settings
            .as_ref()
            .map(|s| s.orchestrator_canvas_mode.as_str());
        let first_settings = prev_canvas.is_none();
        let canvas_changed = prev_canvas != Some(settings.orchestrator_canvas_mode.as_str());
        if first_settings {
            if let Some(pref_style) = self.saved_orbit_style_pref() {
                self.canvas_mode = CanvasMode::Orbit25;
                self.canvas_style = pref_style;
                let pref_setting = Self::canvas_style_setting(pref_style);
                if !settings
                    .orchestrator_canvas_mode
                    .trim()
                    .eq_ignore_ascii_case(pref_setting)
                {
                    settings.orchestrator_canvas_mode = pref_setting.to_string();
                    if self.connection.is_live() && !self.read_only {
                        self.enqueue(SettingsCommand::Patch {
                            patch: serde_json::json!({ "orchestrator_canvas_mode": pref_setting }),
                        });
                    }
                }
            } else {
                self.apply_canvas_setting(&settings.orchestrator_canvas_mode);
            }
        } else if canvas_changed {
            self.apply_canvas_setting(&settings.orchestrator_canvas_mode);
            self.remember_canvas();
        }
        self.check_slack_keys(&settings.slack_bot_token, &settings.slack_user_token);
        self.settings = Some(settings);
        self.bump_rev();
    }

    pub fn apply_task_diff(&mut self, task_id: String, diff: GitDiffResponse) {
        if self.connection.is_live()
            && self.task_diffs.len() >= MAX_CACHED_TASK_DATA
            && !self.task_diffs.contains_key(&task_id)
        {
            let keep_inspector = self.inspector_task_id.clone();
            let keep_selected = self.selected_task_id.clone();
            self.task_diffs.retain(|id, _| {
                keep_inspector.as_deref() == Some(id.as_str())
                    || keep_selected.as_deref() == Some(id.as_str())
            });
        }
        self.task_diffs.insert(task_id, diff);
        self.bump_rev();
    }

    pub fn apply_task_detail(&mut self, detail: TaskDetailResponse) {
        if self.connection.is_live()
            && self.task_messages.len() >= MAX_CACHED_TASK_DATA
            && !self.task_messages.contains_key(&detail.task.id)
        {
            let keep_inspector = self.inspector_task_id.clone();
            let keep_selected = self.selected_task_id.clone();
            let keeps = |id: &String| {
                keep_inspector.as_deref() == Some(id.as_str())
                    || keep_selected.as_deref() == Some(id.as_str())
            };
            self.task_messages.retain(|id, _| keeps(id));
            self.model_changes.retain(|id, _| keeps(id));
        }
        self.task_messages
            .insert(detail.task.id.clone(), detail.messages);
        self.model_changes
            .insert(detail.task.id.clone(), detail.model_changes);
        let task_id = detail.task.id.clone();
        self.receive_task(detail.task);
        self.reveal_pending_step(&task_id);
        for decision in detail.decisions {
            self.receive_decision(decision);
        }
        for artifact in detail.artifacts {
            self.receive_artifact(artifact);
        }
        self.bump_rev();
    }

    pub(crate) fn release_closed_inspector_caches(&mut self) {
        if !self.connection.is_live() {
            return;
        }
        self.features.files = crate::features::files::FilesState::default();
        self.features.artifacts.open = None;
        self.features.artifacts.documents.clear_json_cache();
        self.features.artifacts.test_results.clear_cache();
        self.features.artifacts.contents.clear();
        let steps_open = self.features.inspector.steps_open.clone();
        self.task_messages
            .retain(|id, _| steps_open.as_ref() == Some(id));
        self.model_changes
            .retain(|id, _| steps_open.as_ref() == Some(id));
        let keep_card = self.selected_deck_card().map(|c| c.task_id);
        self.task_diffs
            .retain(|id, _| keep_card.as_deref() == Some(id.as_str()));
        crate::features::diff::clear_diff_doc_cache();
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
            match task_home(&task) {
                TaskHome::Active => active.push(task),
                TaskHome::Finished => history.push(task),
                TaskHome::Ended => failed.push(task),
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
        self.features.shell.recent_events = snapshot.events;
        self.card_autonomy_overrides.clear();
        self.sync_thread_requests(snapshot.pending_permissions, snapshot.pending_approvals);
        merge_plan_reply_snapshot(&mut self.features.cards.plan_replies, snapshot.plan_replies);
        for chat in snapshot.plan_side_chats {
            self.upsert_plan_side_chat(chat);
        }
        let mut merged_chats = Vec::new();
        for chat in snapshot.standalone_chats {
            if chat.status != OrchStandaloneChatStatus::Discarded {
                if let Some(existing) = merged_chats
                    .iter_mut()
                    .find(|c: &&mut OrchStandaloneChat| c.id == chat.id)
                {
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
        self.live_activity_at.clear();
        let inspector = &mut self.features.inspector;
        inspector.tool_calls.clear();
        inspector.modified_files.clear();
        for (task_id, telemetry) in snapshot.live_task_activity {
            let mut files = telemetry.modified_files;
            files.extend(telemetry.added_files);
            inspector.modified_files.insert(task_id.clone(), files);
            inspector
                .tool_calls
                .insert(task_id.clone(), telemetry.tool_calls);
            if let Some(quiet_ms) = telemetry.quiet_ms.filter(|_| self.now_ms > 0) {
                self.live_activity_at
                    .insert(task_id.clone(), self.now_ms - quiet_ms);
            }
            if let Some(text) = telemetry.activity.filter(|text| !text.trim().is_empty()) {
                self.live_activity.insert(task_id, text);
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
        self.reconcile_card_inputs();
        self.prune_thread_last_seen();
        self.sync_front_card_catch_up(0);
        self.bump_rev();
    }
}
