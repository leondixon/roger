use crate::features::canvas::ORBIT_DRAG;
use crate::features::shell::{ToastAction, LIGHTBOX_IMAGE};
use crate::logic::plan::plan_card::PlanAction;
use crate::side_chat::next_standalone_chat_after_discard;
use crate::{AppState, BackendEffect};
use roger_core::*;
use roger_protocol::*;
use serde_json::json;

impl AppState {
    pub fn apply_action(&mut self, action: UiAction) -> Option<BackendEffect> {
        self.note_user_activity();
        self.store_card_inputs();
        let effect = self.apply_action_inner(action);
        self.drop_left_thread_card();
        self.reconcile_card_inputs();
        self.sync_front_card_catch_up(0);
        self.sync_file_filter();
        self.sync_test_results_filter();
        self.close_offscreen_script();
        self.sync_impact();
        self.forget_unseen_orbit_events();
        self.record_location();
        self.sync_workspace_trust();
        self.bump_rev();
        effect
    }

    pub(crate) fn apply_action_inner(&mut self, action: UiAction) -> Option<BackendEffect> {
        match action {
            UiAction::NoOp => None,
            UiAction::Run(command) => {
                if let ApiCommand::Plan(
                    PlanCommand::SetSideChatModel { chat_id, .. }
                    | PlanCommand::MergeSideChat { chat_id, .. }
                    | PlanCommand::DiscardSideChat { chat_id, .. }
                    | PlanCommand::RevertSideChat { chat_id, .. }
                    | PlanCommand::SettleSideChat { chat_id, .. },
                ) = command.as_ref()
                {
                    let target = StreamTarget::PlanSideChat {
                        chat_id: chat_id.clone(),
                    };
                    if self.features.chats.is_local(&target) {
                        self.pending_effects.push(BackendEffect::StopStream(target));
                    }
                }
                if self.connection.is_demo() {
                    self.set_info_toast(format!(
                        "Demo: nothing was sent to {}",
                        command.request().label
                    ));
                }
                self.request(*command)
            }
            UiAction::Stream(command) => self.start_stream(*command),
            UiAction::StopStream(target) => self.stop_stream(target),
            UiAction::Feature(action) => self.apply_feature(*action),
            UiAction::FocusComposer => {
                self.active_input = TextInputTarget::Launcher;
                None
            }
            UiAction::FocusInput(target) => {
                self.active_input = target;
                None
            }
            UiAction::TypeText(text) => {
                if let Some(effect) = self.review_key(&text) {
                    return effect;
                }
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
                TextInputTarget::Launcher => self.apply_action_inner(UiAction::SubmitComposer),
                TextInputTarget::CardNote => self.submit_card_note(),
                TextInputTarget::Discuss => {
                    let prompt = self.discuss_input_text.trim().to_string();
                    if prompt.is_empty() {
                        return None;
                    }
                    self.apply_action_inner(UiAction::AskDiscussPrompt(prompt))
                }
                TextInputTarget::Inspector => {
                    let text = self.inspector_input_text.trim().to_string();
                    let task_id = self
                        .inspector_task_id
                        .clone()
                        .or_else(|| self.selected_task_id.clone())?;
                    self.send_to_thread(&task_id, text, "Follow-up")
                }
                TextInputTarget::CustomDecision => {
                    if !self.custom_decision_text.trim().is_empty() {
                        self.set_info_toast("Custom instruction saved");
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
                        self.features.cards.return_to_decision_step = None;
                    }
                    self.selected_deck_index = idx;
                }
                None
            }
            UiAction::SelectDeckIndex(index) => {
                self.plan_step = 0;
                self.features.cards.return_to_decision_step = None;
                self.decision_discuss_open = false;
                self.close_card_menus();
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
                self.features.cards.return_to_decision_step = None;
                self.decision_discuss_open = false;
                self.close_card_menus();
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
                self.features.cards.return_to_decision_step = None;
                self.decision_discuss_open = false;
                self.close_card_menus();
                let cards = self.deck_cards();
                if !cards.is_empty() {
                    self.selected_deck_index = (self.selected_deck_index + 1).min(cards.len() - 1);
                    self.selected_task_id = Some(cards[self.selected_deck_index].task_id.clone());
                } else {
                    self.selected_deck_index = 0;
                }
                None
            }
            UiAction::DismissDeckCard(card_id) => self.dismiss_deck_card(card_id),
            UiAction::SelectDecisionOption {
                decision_id,
                option_id,
            } => {
                self.select_option(decision_id, option_id);
                None
            }
            UiAction::ApproveDecision { decision_id } => {
                self.resolve_decision(&decision_id, PlanAction::Approve)
            }
            UiAction::ReviseDecision { decision_id } => {
                self.resolve_decision(&decision_id, PlanAction::Revise)
            }
            UiAction::ToggleAutonomous => {
                let next = if self.launcher_autonomy().is_autonomous() {
                    AutonomyMode::Off
                } else {
                    AutonomyMode::Full
                };
                self.set_launcher_autonomy(next);
                None
            }
            UiAction::SetTheme(mode) => {
                self.theme_override = None;
                self.show_theme(mode);
                self.theme_system = false;
                self.save_look(json!({ "theme": self.theme_setting() }))
            }
            UiAction::SetThemeSystem => {
                self.theme_override = None;
                self.theme_system = true;
                self.show_theme(self.system_theme);
                self.save_look(json!({ "theme": self.theme_setting() }))
            }
            UiAction::SetAccent(accent) => {
                self.accent = accent;
                self.save_look(json!({ "accent": accent.as_str() }))
            }
            UiAction::CycleTheme => {
                self.apply_action_inner(UiAction::SetTheme(self.theme.toggle()))
            }
            UiAction::CycleAccent => {
                self.apply_action_inner(UiAction::SetAccent(self.accent.cycle()))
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
                match self.dev_backend_status {
                    DevBackendStatus {
                        target: DevBuildTarget::App,
                        state: DevBackendState::Stale | DevBackendState::WaitingSafePoint,
                        backend_also_stale: true,
                        ..
                    } => {
                        self.dev_backend_status.target = DevBuildTarget::Backend;
                        self.dev_backend_status.state = DevBackendState::Building;
                        self.dev_backend_status.backend_also_stale = false;
                    }
                    DevBackendStatus {
                        target: DevBuildTarget::App,
                        state: DevBackendState::Stale | DevBackendState::WaitingSafePoint,
                        ..
                    } => {
                        self.dev_backend_status.state = DevBackendState::Reloading;
                    }
                    _ => {
                        self.dev_backend_status.state = DevBackendState::Building;
                    }
                }
                self.dev_backend_status.waiting_reason = None;
                self.dev_backend_status.error = None;
                Some(BackendEffect::ReloadDevBackend)
            }
            UiAction::ToggleDevAutoSync => {
                let next = !self.dev_backend_status.auto_sync_enabled;
                self.dev_backend_status.auto_sync_enabled = next;
                self.edit_prefs(|prefs| prefs.dev_auto_sync = Some(next));
                Some(BackendEffect::SetDevAutoSync(next))
            }
            UiAction::ComposerInput(text) => {
                self.composer_text = text;
                None
            }
            UiAction::SubmitComposer => {
                // why: quick entry has no connection; the main window sends and reports back.
                if self.view_mode == ViewMode::QuickEntry {
                    self.begin_quick_send();
                    return None;
                }
                if self.holds_back_secret() {
                    return None;
                }
                let from_sheet = self.features.shell.new_thread_open;
                if from_sheet && !self.can_start_new_thread() {
                    return None;
                }
                let effect = if self.connection.is_demo() {
                    self.dispatch_demo_thread();
                    None
                } else {
                    self.submit_launcher()
                };
                if from_sheet && self.composer_text.is_empty() {
                    self.finish_new_thread();
                }
                effect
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
                self.features.cards.return_to_decision_step = None;
                None
            }
            UiAction::ToggleThreadsDock => {
                let has_recent = self.dock_threads().selection.visible_count > 0;
                if self.threads_dock_expanded
                    && !has_recent
                    && self.threads_dock_view == ThreadsDockView::Recent
                {
                    self.threads_dock_view = ThreadsDockView::History;
                } else {
                    self.threads_dock_expanded = !self.threads_dock_expanded;
                    if !self.threads_dock_expanded {
                        self.perf_popover_open = false;
                        self.threads_dock_view = ThreadsDockView::Recent;
                    } else if !has_recent {
                        self.threads_dock_view = ThreadsDockView::History;
                    }
                }
                None
            }
            UiAction::SetCanvasMode(mode) => {
                self.canvas_mode = mode;
                if mode == CanvasMode::Orbit25 {
                    self.close_opened_card();
                }
                let mut switched_style = false;
                if mode == CanvasMode::Cards {
                    self.sync_task_to_selected_deck();
                } else if mode == CanvasMode::Orbit25
                    && !matches!(
                        self.canvas_style,
                        CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
                    )
                {
                    self.canvas_style = CanvasStyle::Orbit25;
                    switched_style = true;
                }
                self.remember_canvas();
                if switched_style {
                    let setting = Self::canvas_style_setting(self.canvas_style);
                    self.save_look(json!({ "orchestrator_canvas_mode": setting }))
                } else {
                    None
                }
            }
            UiAction::SetCanvasStyle(style) => {
                self.canvas_style = style;
                match style {
                    CanvasStyle::Orbit25Light | CanvasStyle::Orbit25 => {
                        self.canvas_mode = CanvasMode::Orbit25;
                    }
                    CanvasStyle::Classic => {
                        self.canvas_mode = CanvasMode::Cards;
                        self.sync_task_to_selected_deck();
                    }
                }
                self.remember_canvas();
                let setting = Self::canvas_style_setting(style);
                self.save_look(json!({ "orchestrator_canvas_mode": setting }))
            }
            UiAction::PlanNoteInput(txt) => {
                self.card_note_text = txt.clone();
                self.plan_note = txt;
                None
            }
            UiAction::OpenSettings(section) => {
                self.close_api_key_dialog();
                self.setup_open = false;
                self.perf_popover_open = false;
                self.repos_popover_open = false;
                self.repo_popover_open = false;
                self.slack_panel_open = false;
                self.linear_pane_open = false;
                self.inspector_switcher_open = false;
                self.active_input = TextInputTarget::Launcher;
                if !self.settings_open {
                    self.reset_settings_draft();
                }
                self.settings_open = true;
                self.settings_section = section;
                self.load_settings_section(section);
                None
            }
            UiAction::CloseSettings => {
                self.save_cli_paths_before_closing();
                self.reset_settings_draft();
                self.settings_open = false;
                self.active_input = TextInputTarget::Launcher;
                None
            }
            UiAction::SelectSettingsSection(section) => {
                self.settings_section = section;
                self.settings_search_text.clear();
                self.features.settings.draft.recording = None;
                self.load_settings_section(section);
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
                        Some(
                            json!({ "auto_generate_plan_explainer_video": self.auto_plan_explainer }),
                        )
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
                self.patch_settings(patch?)
            }
            UiAction::ToggleClaudeAgent => self.toggle_claude_agent(),
            UiAction::ToggleLinearKeyReveal => {
                self.reveal_linear_key = !self.reveal_linear_key;
                None
            }
            UiAction::ToggleSlackTokenReveal => {
                self.reveal_slack_token = !self.reveal_slack_token;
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
            UiAction::ToggleCardAutonomy(task_id) => self.toggle_autonomy(task_id),
            UiAction::ToggleCardTurbo(task_id) => self.toggle_turbo(task_id),
            UiAction::SetTaskNode { task_id, node_id } => self.set_task_node(task_id, node_id),
            UiAction::DenyPermission { task_id, .. } => {
                let Some(request) = self.permission_for_task(&task_id) else {
                    self.set_error_toast_no_autofix(
                        "This thread has no permission request waiting",
                    );
                    return None;
                };
                let id = request.id.clone();
                self.answer_permission(&id, PermissionTier::Deny, None)
            }
            UiAction::RevokeApproval(rule_id) => {
                self.revoke_rule(&rule_id);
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
            UiAction::StopActiveThread(task_id) => self.stop_thread(task_id),
            UiAction::OpenSetup(step) => {
                self.save_cli_paths_before_closing();
                self.settings_open = false;
                self.perf_popover_open = false;
                self.repos_popover_open = false;
                self.repo_popover_open = false;
                self.slack_panel_open = false;
                self.linear_pane_open = false;
                self.inspector_switcher_open = false;
                self.setup_open = true;
                self.setup_step = step;
                self.open_setup_draft();
                None
            }
            UiAction::CloseSetup => {
                self.setup_open = false;
                self.active_input = TextInputTarget::Launcher;
                self.edit_prefs(|prefs| prefs.setup_seen = true);
                self.complete_onboarding()
            }
            UiAction::SelectModelPreset(preset) => {
                self.model_preset = preset;
                None
            }
            UiAction::ToggleLinearPane => {
                self.linear_pane_open = !self.linear_pane_open;
                self.repo_popover_open = false;
                if self.linear_pane_open {
                    return self.load_linear_issues();
                }
                None
            }
            UiAction::ToggleSlackPanel => {
                self.slack_panel_open = !self.slack_panel_open;
                if self.slack_panel_open {
                    self.perf_popover_open = false;
                    self.repos_popover_open = false;
                    self.repo_popover_open = false;
                    return self.request(SlackCommand::Threads {});
                } else {
                    self.repo_popover_open = false;
                }
                None
            }
            UiAction::ToggleRepoPopover => {
                self.repo_popover_open = !self.repo_popover_open;
                if self.repo_popover_open {
                    self.linear_pane_open = false;
                    self.repos_popover_open = false;
                    return self.on_workspace_selector_opened();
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
                self.features.inspector.open_file = None;
                self.inspector_switcher_open = false;
                self.slack_panel_open = false;
                self.linear_pane_open = false;
                self.perf_popover_open = false;
                self.repos_popover_open = false;
                self.repo_popover_open = false;
                self.action_in_repo_menu_open = false;
                self.audit_target_repo_menu_open = false;
                let effective_tab = if self.task_by_id(&task_id).is_some_and(OrchTask::is_repoless)
                    && matches!(
                        tab,
                        InspectorTab::Diff | InspectorTab::Impact | InspectorTab::ReviewGuide
                    ) {
                    InspectorTab::Activity
                } else {
                    tab
                };
                self.selected_task_id = Some(task_id.clone());
                self.inspector_task_id = Some(task_id.clone());
                self.paused_card_task_id = None;
                self.inspector_tab = effective_tab;
                self.inspector_dialogue_expanded = false;
                self.active_input = TextInputTarget::Inspector;
                self.features.diff.filter = None;
                self.want_guide();
                self.reload_task(&task_id);
                None
            }
            UiAction::CloseInspector => {
                self.inspector_task_id = None;
                self.features.inspector.open_file = None;
                self.inspector_switcher_open = false;
                self.action_in_repo_menu_open = false;
                self.active_input = TextInputTarget::Launcher;
                self.release_closed_inspector_caches();
                None
            }
            UiAction::SelectInspectorTab(tab) => {
                self.features.inspector.open_file = None;
                self.features.diff.filter = None;
                let is_repoless = self
                    .inspector_task_id
                    .as_deref()
                    .and_then(|id| self.task_by_id(id))
                    .is_some_and(OrchTask::is_repoless);
                let effective_tab = if is_repoless
                    && matches!(
                        tab,
                        InspectorTab::Diff | InspectorTab::Impact | InspectorTab::ReviewGuide
                    ) {
                    InspectorTab::Activity
                } else {
                    tab
                };
                self.inspector_tab = effective_tab;
                self.inspector_switcher_open = false;
                self.action_in_repo_menu_open = false;
                self.active_input = TextInputTarget::Inspector;
                if let Some(task_id) = self.inspector_task_id.clone() {
                    self.want_guide();
                    self.load_inspector_tab(task_id);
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
                if !self.decision_discuss_open {
                    self.features.chats.discussion = Default::default();
                }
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
                    if let Some((decision_id, question_id)) = self.discussed() {
                        let target = crate::features::chats::discussion_target(
                            &decision_id,
                            question_id.as_deref(),
                        );
                        let id = crate::fields::chat_field(&target);
                        self.pending_effects
                            .push(BackendEffect::Ui(UiCommand::Focus { id }));
                    }
                    return self.load_discussion();
                }
                None
            }
            UiAction::AskDiscussPrompt(prompt) => self.ask_discuss(prompt),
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
                let value = match style {
                    PerfDisplayStyle::ThreeChip => "chips",
                    PerfDisplayStyle::Compact => "compact",
                };
                self.patch_settings(json!({ "performance_strip_style": value }))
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
            } => self.plan_in_repo(&source_task_id, project_id),
            UiAction::StartAuditThreads => self.start_audit_threads(),
            UiAction::OpenBlockedCard(task_id) => {
                self.blocked_card_task_id = Some(task_id.clone());
                let cards = self.deck_cards();
                if let Some(idx) = cards.iter().position(|c| c.task_id == task_id) {
                    self.selected_deck_index = idx;
                    self.selected_task_id = Some(task_id);
                }
                None
            }
            UiAction::OpenThreadCard(task_id) => self.open_thread_card(task_id),
            UiAction::CloseThreadCard => self.close_opened_card(),
            UiAction::StartBlockedThread(task_id) => self.start_blocked_thread(task_id),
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
                let world = self.orbit_world();
                self.selected_project = self
                    .orbit_focused_planet
                    .and_then(|i| world.planets.get(i))
                    .map(|p| p.id.clone());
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
                self.orbit_focused_planet = None;
                self.open_thread_card(task_id)
            }
            UiAction::CloseOverlay => {
                if self.close_shell_layer() {
                } else if self.features.chats.renaming_terminal.is_some() {
                    self.cancel_terminal_rename();
                    self.focus_selected_terminal();
                } else if self.inspector_switcher_open {
                    self.inspector_switcher_open = false;
                } else if self.settings_open {
                    self.save_cli_paths_before_closing();
                    self.reset_settings_draft();
                    self.settings_open = false;
                    self.active_input = TextInputTarget::Launcher;
                } else if self.setup_open {
                    self.setup_open = false;
                    self.active_input = TextInputTarget::Launcher;
                    self.edit_prefs(|prefs| prefs.setup_seen = true);
                    return self.complete_onboarding();
                } else if self.paused_card_task().is_some() {
                    self.paused_card_task_id = None;
                } else if self.inspector_open() {
                    self.features.inspector.open_file = None;
                    self.inspector_task_id = None;
                    self.active_input = TextInputTarget::Launcher;
                    self.release_closed_inspector_caches();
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
                    if !self.close_discussion_layer() {
                        self.decision_discuss_open = false;
                        self.active_input = TextInputTarget::Launcher;
                    }
                } else if self.opened_card_shown() {
                    return self.close_opened_card();
                } else if self.threads_dock_view != ThreadsDockView::Recent {
                    self.threads_dock_view = ThreadsDockView::Recent;
                } else if self.orbit_focused_planet.is_some() {
                    self.orbit_focused_planet = None;
                    self.selected_project = None;
                }
                None
            }
            UiAction::MergeTask(task_id) => {
                self.merge_review(&task_id, MergeChoice::Default)
            }
            UiAction::AcceptTask(task_id) => self.accept_thread(task_id),
            UiAction::ArchiveStandaloneChat(chat_id) => {
                if self.block_if_read_only("archiving chat") {
                    return None;
                }
                let command = ChatCommand::PatchStandalone {
                    chat_id: chat_id.clone(),
                    body: PatchStandaloneChatBody {
                        status: Some(OrchStandaloneChatStatus::Archived),
                        ..PatchStandaloneChatBody::default()
                    },
                };
                let target = StreamTarget::StandaloneChat {
                    chat_id: chat_id.clone(),
                };
                if let Some(stop) = self.stop_stream(target.clone()) {
                    self.pending_effects.push(stop);
                }
                self.features.chats.drafts.remove(&target.key());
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
                self.close_chat_card_if_empty();
                let undo = ToastAction {
                    label: "Undo".to_string(),
                    action: Box::new(UiAction::RestoreStandaloneChat(chat_id)),
                };
                self.push_toast("Chat archived", ToastVariant::Info, false, Some(undo));
                self.request(command)
            }
            UiAction::RestoreStandaloneChat(chat_id) => {
                if self.block_if_read_only("restoring chat") {
                    return None;
                }
                let command = ChatCommand::PatchStandalone {
                    chat_id: chat_id.clone(),
                    body: PatchStandaloneChatBody {
                        status: Some(OrchStandaloneChatStatus::Open),
                        ..PatchStandaloneChatBody::default()
                    },
                };
                if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.status = OrchStandaloneChatStatus::Open;
                    chat.updated_at = "just now".to_string();
                }
                self.active_standalone_chat_id = Some(chat_id);
                self.archived_chats_popover_open = false;
                self.close_archived_chats();
                self.show_chat_conversation();
                self.request(command)
            }
            UiAction::DiscardStandaloneChat(chat_id) => {
                if self.block_if_read_only("discarding chat") {
                    return None;
                }
                let command = ChatCommand::DiscardStandalone {
                    chat_id: chat_id.clone(),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                let target = StreamTarget::StandaloneChat {
                    chat_id: chat_id.clone(),
                };
                if let Some(stop) = self.stop_stream(target.clone()) {
                    self.pending_effects.push(stop);
                }
                self.features.chats.drafts.remove(&target.key());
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
                    self.close_archived_chats();
                }
                self.close_chat_card_if_empty();
                self.request(command)
            }
            UiAction::SelectStandaloneChat(chat_id) => {
                if self
                    .standalone_chats
                    .iter()
                    .any(|c| c.id == chat_id && c.status == OrchStandaloneChatStatus::Open)
                {
                    self.active_standalone_chat_id = Some(chat_id.clone());
                    self.features.chats.rail_open = false;
                    self.side_chat_model_picker_open = false;
                    self.archived_chats_popover_open = false;
                    if self.chat_card_shown() {
                        self.focus_chat_composer();
                    }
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
                let command = ChatCommand::PatchStandalone {
                    chat_id: chat_id.clone(),
                    body: PatchStandaloneChatBody {
                        model_override: Some(normalized.clone()),
                        ..PatchStandaloneChatBody::default()
                    },
                };
                let target = StreamTarget::StandaloneChat {
                    chat_id: chat_id.clone(),
                };
                if let Some(stop) = self.stop_stream(target) {
                    self.pending_effects.push(stop);
                }
                if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.model_override = normalized;
                }
                self.side_chat_model_picker_open = false;
                self.request(command)
            }
            UiAction::ScrollChat { delta_y } => {
                self.chat_scroll.on_wheel(delta_y as f32);
                None
            }
            UiAction::JumpChatToBottom => {
                self.chat_scroll.pin(true);
                None
            }
            UiAction::InputChanged { id, text } => self.apply_input(&id, text),
            UiAction::DropFiles { target, paths } => {
                self.drop_files(&target, paths);
                None
            }
            UiAction::Drag(event) if event.id == LIGHTBOX_IMAGE => {
                self.features.shell.lightbox.as_mut()?.drag(&event);
                None
            }
            UiAction::Drag(event)
                if event.id == crate::features::artifacts::image_compare::IMAGE_COMPARE_SLIDER =>
            {
                self.drag_image_compare_slider(&event);
                None
            }
            UiAction::Drag(event) if event.id.starts_with(ORBIT_DRAG) => {
                self.turn_orbit(&event);
                None
            }
            // why: the toolkit runs these itself, and nothing else here moves things by dragging.
            UiAction::Ui(_) | UiAction::Drag(_) | UiAction::Drop { .. } => None,
            UiAction::Native(action) => Some(BackendEffect::Native(action)),
            UiAction::WheelZoom {
                factor,
                from_center,
            } => {
                if let Some(lightbox) = &mut self.features.shell.lightbox {
                    lightbox.zoom_about(factor, from_center);
                }
                None
            }
            UiAction::KeyCaptured { key, modifiers, .. } => {
                self.apply_feature(FeatureAction::Settings(SettingsAction::KeyPressed {
                    key,
                    modifiers,
                }))
            }
            UiAction::Custom(message) => {
                if message.starts_with("hub:") {
                    return self.apply_hub_action(&message);
                }
                self.set_info_toast(message);
                None
            }
        }
    }
}
