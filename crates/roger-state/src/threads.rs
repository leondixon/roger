use crate::features::composer::composer_field;
use crate::{AppState, BackendEffect, DeckCardKind};
use roger_core::{CanvasMode, CanvasStyle, ThemeMode};
use roger_protocol::*;
use serde_json::Value;

const DEMO_ACTIVITY: &str = "Building · Claude Haiku 5.5 (Medium)";

impl AppState {
    pub(crate) fn block_if_read_only(&mut self, action_label: &str) -> bool {
        if self.connection.is_demo() || !self.read_only {
            return false;
        }
        self.set_warning_toast(format!(
            "Read-only mode blocked {action_label} — launch with --writable to mutate live state"
        ));
        true
    }

    pub(crate) fn send_to_thread(
        &mut self,
        task_id: &str,
        text: String,
        kind: &str,
    ) -> Option<BackendEffect> {
        let attachments = self.ready_attachments(task_id);
        if text.is_empty() && attachments.is_empty() {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(task_id) {
            self.set_warning_toast(blocker);
            return None;
        }
        let mut effect = None;
        if self.connection.is_demo() {
            let activity = format!("{kind}: {text}");
            self.live_activity
                .insert(task_id.to_string(), activity.clone());
            self.edit_task(task_id, |task| task.current_activity = Some(activity));
            self.set_info_toast(if kind == "Note" {
                "Note sent to thread"
            } else {
                "Follow-up sent"
            });
        } else {
            let command = TaskCommand::Send {
                task_id: task_id.to_string(),
                body: SendTaskMessageBody {
                    content: text.clone(),
                    attachments,
                    requested_node_id: None,
                },
            };
            if self.is_loading(command.clone()) {
                return None;
            }
            effect = self.request(command);
            effect.as_ref()?;
        }
        self.features.composer.extras.remove(task_id);
        self.task_notes
            .entry(task_id.to_string())
            .or_default()
            .push(text);
        if self.inspector_task_id.as_deref() == Some(task_id) || kind == "Follow-up" {
            self.inspector_input_text.clear();
        }
        effect
    }

    pub(crate) fn return_thread_message(&mut self, task_id: &str, content: &str) {
        if let Some(notes) = self.task_notes.get_mut(task_id) {
            if let Some(index) = notes.iter().rposition(|note| note == content) {
                notes.remove(index);
            }
        }
        self.store_card_inputs();
        let on_card = self.inspector_task_id.as_deref() != Some(task_id)
            && self.deck_cards().iter().any(|card| {
                card.task_id == task_id
                    && matches!(
                        card.kind,
                        DeckCardKind::Thread
                            | DeckCardKind::Failed
                            | DeckCardKind::Permission
                            | DeckCardKind::Approval
                            | DeckCardKind::Terminal
                    )
            });
        if on_card || self.paused_card_task_id.as_deref() == Some(task_id) {
            let field = composer_field(task_id);
            let typed = self.field_text(&field);
            let restored = if typed.trim().is_empty() {
                content.to_string()
            } else {
                format!("{content}\n\n{typed}")
            };
            self.set_field(field, restored);
            return;
        }
        let draft = self
            .features
            .inspector
            .drafts
            .entry(task_id.to_string())
            .or_default();
        *draft = if draft.trim().is_empty() {
            content.to_string()
        } else {
            format!("{content}\n\n{draft}")
        };
        self.inspector_input_for = None;
        self.reconcile_card_inputs();
    }

    pub fn launcher_autonomy(&self) -> AutonomyMode {
        match (self.turbo_mode, self.autonomous_mode) {
            (true, _) => AutonomyMode::Turbo,
            (false, true) => AutonomyMode::Full,
            (false, false) => AutonomyMode::Off,
        }
    }

    pub(crate) fn set_launcher_autonomy(&mut self, mode: AutonomyMode) {
        self.turbo_mode = mode == AutonomyMode::Turbo;
        self.autonomous_mode = mode.is_autonomous();
    }

    pub fn is_autonomous(&self, task_id: &str) -> bool {
        self.card_autonomy_overrides
            .get(task_id)
            .copied()
            .unwrap_or_else(|| {
                self.task_by_id(task_id)
                    .is_some_and(|task| task.autonomy_mode.is_autonomous())
            })
    }

    pub fn is_turbo(&self, task_id: &str) -> bool {
        self.is_autonomous(task_id)
            && self
                .task_by_id(task_id)
                .is_some_and(|task| task.autonomy_mode == AutonomyMode::Turbo)
    }

    pub fn autonomy_tag(&self, task_id: &str) -> &'static str {
        if self.is_turbo(task_id) {
            "Turbo"
        } else {
            "Auto"
        }
    }

    /// why: a Turbo thread's slices are spread out, so each says where it is, this Mac included.
    pub fn runs_on(&self, task: &OrchTask) -> Option<String> {
        let parent = self.task_by_id(task.parent_task_id.as_deref()?)?;
        let named = self.node_name_of(task);
        if parent.autonomy_mode == AutonomyMode::Turbo && task.worker_id().is_none() {
            Some(named.unwrap_or_else(|| self.this_machine_label()))
        } else {
            named
        }
    }

    /// why: workers are not synced between machines, so a thread from elsewhere can arrive unnamed.
    pub fn node_name_of(&self, task: &OrchTask) -> Option<String> {
        let sent = task.node_name.clone().filter(|name| !name.is_empty());
        sent.or_else(|| {
            let id = task.worker_id()?;
            let paired = self.workers.iter().find(|w| w.id == id).map(|w| &w.name);
            let on_hub = || {
                let hub = &self.features.settings.hub;
                hub.workers.iter().find(|w| w.id == id).map(|w| &w.name)
            };
            paired.or_else(on_hub).cloned()
        })
    }

    pub fn preview_target_node(&self, project_id: Option<&str>) -> String {
        const LOCAL_HEADROOM_BIAS: f32 = 0.08;
        let default_node = project_id
            .and_then(|id| self.projects.iter().find(|p| p.id == id))
            .and_then(|p| p.default_node_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
        if self.this_machine.hub {
            let worker = default_node.filter(|id| !self.is_hub_node(id));
            return worker.unwrap_or("auto").to_string();
        }
        if let Some(default_node) = default_node {
            if default_node.eq_ignore_ascii_case("local") {
                return "local".to_string();
            }
            return default_node.to_string();
        }
        let hub = &self.features.settings.hub;
        if hub.connected && !hub.is_unreachable() {
            return "auto".to_string();
        }

        let settings = self.settings.as_ref();
        let cpu_cap = settings
            .map(|s| s.compute_max_cpu_pct)
            .filter(|&v| v > 0)
            .unwrap_or(85) as f32;
        let ram_cap = settings
            .map(|s| s.compute_max_ram_pct)
            .filter(|&v| v > 0)
            .unwrap_or(85) as f32;
        let gpu_cap = settings
            .map(|s| s.compute_max_gpu_pct)
            .filter(|&v| v > 0)
            .unwrap_or(90) as f32;

        let is_excluded = |id: &str| {
            settings.is_some_and(|s| {
                s.node_routing_excluded_nodes
                    .iter()
                    .any(|excluded| excluded.trim().eq_ignore_ascii_case(id.trim()))
            })
        };
        let local_excluded = is_excluded("local");

        let mut eligible: Vec<(&WorkerNodeView, f32, usize)> = self
            .workers
            .iter()
            .filter(|w| w.enabled && w.status == WorkerNodeStatus::Online)
            .filter(|w| !is_excluded(&w.id))
            .filter_map(|w| {
                let max_slots =
                    crate::features::settings::effective_worker_max_slots(w).max(1) as usize;
                let active = w.telemetry.active_slots;
                if active >= max_slots {
                    return None;
                }
                let free = max_slots.saturating_sub(active);
                let cpu_h = ((cpu_cap - w.telemetry.cpu_pct) / cpu_cap).clamp(0.0, 1.0);
                let ram_h = ((ram_cap - w.telemetry.ram_pct) / ram_cap).clamp(0.0, 1.0);
                let slot_h = (free as f32 / max_slots as f32).clamp(0.0, 1.0);
                let mut headroom = cpu_h.min(ram_h).min(slot_h);
                if let Some(gpu) = w.telemetry.gpu_pct {
                    headroom = headroom.min(((gpu_cap - gpu) / gpu_cap).clamp(0.0, 1.0));
                }
                Some((w, headroom, free))
            })
            .collect();

        eligible.sort_by(|(wa, ha, fa), (wb, hb, fb)| {
            wb.routing_priority
                .cmp(&wa.routing_priority)
                .then_with(|| hb.total_cmp(ha))
                .then_with(|| fb.cmp(fa))
                .then_with(|| wa.name.cmp(&wb.name))
        });

        let Some(&(best_worker, best_headroom, _)) = eligible.first() else {
            return if local_excluded { "auto" } else { "local" }.to_string();
        };

        let routing_mode = settings
            .map(|s| s.node_routing_mode)
            .unwrap_or_default();
        let local_max = settings
            .map(|s| s.compute_max_concurrent_tasks)
            .filter(|&v| v > 0)
            .unwrap_or(3) as usize;
        let local_active = self
            .tasks
            .iter()
            .filter(|t| t.status == OrchTaskStatus::Running && t.node_id.is_none())
            .count();

        if local_excluded {
            return best_worker.id.clone();
        }

        match routing_mode {
            NodeRoutingMode::PreferWorkers => best_worker.id.clone(),
            NodeRoutingMode::LocalFirst => {
                if local_active < local_max {
                    "local".to_string()
                } else {
                    best_worker.id.clone()
                }
            }
            NodeRoutingMode::Balanced => {
                if local_active >= local_max {
                    return best_worker.id.clone();
                }
                let local_slot_h =
                    (local_max.saturating_sub(local_active) as f32 / local_max as f32).clamp(0.0, 1.0);
                let local_score = local_slot_h - LOCAL_HEADROOM_BIAS;
                if best_worker.routing_priority > 0 || best_headroom >= local_score {
                    best_worker.id.clone()
                } else {
                    "local".to_string()
                }
            }
        }
    }

    pub fn resolved_proposal_node(&self, proposal: &OrchThreadProposal) -> String {
        if let Some(explicit) = proposal
            .requested_node_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
        {
            if explicit.eq_ignore_ascii_case("local") {
                return "local".to_string();
            }
            return explicit.to_string();
        }
        self.preview_target_node(proposal.project_id.as_deref())
    }

    pub(crate) fn toggle_autonomy(&mut self, task_id: String) -> Option<BackendEffect> {
        let mode = if self.is_autonomous(&task_id) {
            AutonomyMode::Off
        } else {
            AutonomyMode::Full
        };
        self.set_autonomy(task_id, mode)
    }

    pub fn can_lead_turbo(&self, task_id: &str) -> bool {
        self.task_by_id(task_id)
            .is_some_and(|task| task.parent_task_id.is_none())
    }

    pub(crate) fn toggle_turbo(&mut self, task_id: String) -> Option<BackendEffect> {
        if !self.can_lead_turbo(&task_id) {
            return None;
        }
        let mode = if self.is_turbo(&task_id) {
            AutonomyMode::Off
        } else {
            AutonomyMode::Turbo
        };
        self.set_autonomy(task_id, mode)
    }

    fn set_autonomy(&mut self, task_id: String, mode: AutonomyMode) -> Option<BackendEffect> {
        let command = TaskCommand::SetAutonomy {
            task_id: task_id.clone(),
            autonomy_mode: mode,
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        let effect = self.request(command);
        if effect.is_some() || self.connection.is_demo() {
            self.edit_task(&task_id, |task| task.autonomy_mode = mode);
            self.card_autonomy_overrides.insert(task_id, mode.is_autonomous());
        }
        effect
    }

    pub(crate) fn set_task_node(
        &mut self,
        task_id: String,
        node_id: Option<String>,
    ) -> Option<BackendEffect> {
        let normalized = node_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
            .map(|id| {
                if id.eq_ignore_ascii_case("local") {
                    "local".to_string()
                } else {
                    id.to_string()
                }
            });
        let command = TaskCommand::SetNode {
            task_id: task_id.clone(),
            requested_node_id: normalized.clone(),
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        let effect = self.request(command);
        if effect.is_some() || self.connection.is_demo() {
            let worker_name = normalized
                .as_deref()
                .filter(|id| *id != "local")
                .and_then(|id| self.workers.iter().find(|w| w.id == id))
                .map(|w| w.name.clone());
            self.edit_task(&task_id, |task| {
                task.requested_node_id = normalized.clone();
                if task.status != OrchTaskStatus::Running {
                    task.node_id = None;
                    task.node_name = worker_name.clone();
                }
            });
        }
        effect
    }

    pub(crate) fn stop_thread(&mut self, task_id: String) -> Option<BackendEffect> {
        let command = TaskCommand::Stop {
            task_id: task_id.clone(),
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        let effect = self.request(command);
        if effect.is_none() && !self.connection.is_demo() {
            return None;
        }
        let title = self.task_by_id(&task_id)?.title.clone();
        self.edit_task(&task_id, |task| {
            task.status = OrchTaskStatus::Paused;
            task.current_activity = None;
            task.work_stage = "paused".to_string();
            task.block_note = Some("Stopped by user.".to_string());
        });
        self.live_activity.remove(&task_id);
        self.set_info_toast(format!("Stopped “{title}”"));
        if self.inspector_task_id.as_deref() == Some(task_id.as_str()) {
            self.pending_effects
                .push(BackendEffect::Ui(roger_core::UiCommand::Focus {
                    id: "inspector-input".to_string(),
                }));
        }
        effect
    }

    pub(crate) fn start_blocked_thread(&mut self, task_id: String) -> Option<BackendEffect> {
        let effect = self.request(TaskCommand::Unblock {
            task_id: task_id.clone(),
            body: UnblockTaskBody::default(),
        });
        let demo = self.connection.is_demo();
        if effect.is_none() && !demo {
            return None;
        }
        let title = self.task_by_id(&task_id)?.title.clone();
        if demo {
            self.edit_task(&task_id, |task| {
                task.status = OrchTaskStatus::Running;
                task.blocked_by.clear();
                task.block_note = None;
                task.work_stage = "implement".to_string();
                task.current_activity = Some(DEMO_ACTIVITY.to_string());
            });
            self.live_activity
                .insert(task_id.clone(), DEMO_ACTIVITY.to_string());
        }
        self.set_info_toast(format!("Started {title}"));
        if self.blocked_card_task_id.as_ref() == Some(&task_id) {
            self.blocked_card_task_id = None;
        }
        if self.deck_cards().is_empty() {
            self.selected_deck_index = 0;
            self.selected_task_id = Some(task_id);
        } else {
            self.sync_task_to_selected_deck();
        }
        effect
    }

    pub(crate) fn merge_demo_thread(&mut self, task_id: &str) {
        let now = self.now_iso();
        if let Some(pos) = self.tasks.iter().position(|t| t.id == task_id) {
            let mut task = self.tasks.remove(pos);
            task.status = OrchTaskStatus::Completed;
            task.merge_in_progress = false;
            task.merged_at = Some(now.clone());
            task.acknowledged_at = Some(now.clone());
            task.work_stage = "merged".to_string();
            task.current_activity = Some("Merged to main".to_string());
            self.live_activity.remove(task_id);
            self.history_tasks.insert(0, task);
            self.history_count = self.history_tasks.len();
        }
        for other in &mut self.tasks {
            let before = other.blocked_by.len();
            other.blocked_by.retain(|b| b.task_id != task_id);
            if before > 0 && other.blocked_by.is_empty() && other.status == OrchTaskStatus::Paused {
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
    }

    pub(crate) fn accept_thread(&mut self, task_id: String) -> Option<BackendEffect> {
        let task = self.task_by_id(&task_id)?;
        let title = task.title.clone();
        if task.status == OrchTaskStatus::NeedsApproval {
            // why: closing the thread is not an answer, and must never stand in for one.
            self.set_error_toast_no_autofix("Answer the permission request on this card first");
            return None;
        }
        let effect = self.request(TaskCommand::Accept {
            task_id: task_id.clone(),
            body: None,
        });
        if effect.is_none() && !self.connection.is_demo() {
            return None;
        }
        let now = self.now_iso();
        self.edit_task(&task_id, |task| {
            task.status = OrchTaskStatus::Completed;
            task.acknowledged_at = Some(now);
        });
        self.set_info_toast(format!("Accepted: {title}"));
        self.sync_task_to_selected_deck();
        effect
    }

    pub fn set_system_theme(&mut self, mode: ThemeMode) {
        self.system_theme = mode;
        if self.theme_system && self.theme != mode {
            self.show_theme(mode);
            self.bump_rev();
        }
    }

    pub(crate) fn show_theme(&mut self, mode: ThemeMode) {
        self.theme = mode;
    }

    pub(crate) fn theme_setting(&self) -> &'static str {
        match (self.theme_system, self.theme) {
            (true, _) => "Follow system",
            (false, ThemeMode::Light) => "Light",
            (false, ThemeMode::Dark) => "Dark",
        }
    }

    /// why: in read-only mode the look lasts only until Roger closes.
    pub(crate) fn save_look(&mut self, patch: Value) -> Option<BackendEffect> {
        if self.read_only {
            return None;
        }
        self.patch_settings(patch)
    }

    pub(crate) fn canvas_style_setting(style: CanvasStyle) -> &'static str {
        match style {
            CanvasStyle::Orbit25Light => "orbit25light",
            CanvasStyle::Orbit25 => "orbit25",
            CanvasStyle::Classic => "network",
        }
    }

    pub(crate) fn saved_orbit_style_pref(&self) -> Option<CanvasStyle> {
        let parse_orbit_style = |value: Option<&str>| match value.map(str::trim) {
            Some("orbit25") => Some(CanvasStyle::Orbit25),
            Some("orbit25light") => Some(CanvasStyle::Orbit25Light),
            _ => None,
        };
        if matches!(
            self.prefs.canvas_view.as_deref().map(str::trim),
            Some("network" | "cards")
        ) {
            return None;
        }
        parse_orbit_style(self.prefs.canvas_view.as_deref())
            .or_else(|| parse_orbit_style(self.prefs.orbit_style.as_deref()))
    }

    pub(crate) fn apply_canvas_setting(&mut self, raw: &str) {
        match raw.trim().to_ascii_lowercase().as_str() {
            "network" | "cards" => {
                self.canvas_mode = CanvasMode::Cards;
                self.canvas_style = CanvasStyle::Classic;
            }
            "orbit25light" => {
                self.canvas_mode = CanvasMode::Orbit25;
                self.canvas_style = CanvasStyle::Orbit25Light;
            }
            "orbit25" | "orbit" | "classic" | "classic_orbit" | "board" | "graph" => {
                self.canvas_mode = CanvasMode::Orbit25;
                self.canvas_style = CanvasStyle::Orbit25;
            }
            _ => {}
        }
    }

    pub(crate) fn remember_canvas(&mut self) {
        let view = match (self.canvas_mode, self.canvas_style) {
            (_, CanvasStyle::Orbit25Light) => "orbit25light",
            (_, CanvasStyle::Orbit25) => "orbit25",
            (CanvasMode::Cards, CanvasStyle::Classic) => "network",
            (CanvasMode::Orbit25, CanvasStyle::Classic) => "orbit25",
        };
        let orbit = view.starts_with("orbit");
        self.edit_prefs(|prefs| {
            prefs.canvas_view = Some(view.to_string());
            if orbit {
                prefs.orbit_style = Some(view.to_string());
            }
        });
    }

    pub(crate) fn restore_canvas(&mut self) {
        let (mode, style) = match self.prefs.canvas_view.as_deref().map(str::trim) {
            Some("network" | "cards") => (CanvasMode::Cards, CanvasStyle::Classic),
            Some("orbit25") => (CanvasMode::Orbit25, CanvasStyle::Orbit25),
            Some("orbit25light") => (CanvasMode::Orbit25, CanvasStyle::Orbit25Light),
            Some(_) => (
                CanvasMode::Orbit25,
                self.saved_orbit_style_pref().unwrap_or(CanvasStyle::Orbit25),
            ),
            None => match self.saved_orbit_style_pref() {
                Some(style) => (CanvasMode::Orbit25, style),
                None => return,
            },
        };
        self.canvas_mode = mode;
        self.canvas_style = style;
    }

    pub(crate) fn toggle_claude_agent(&mut self) -> Option<BackendEffect> {
        let mut effect = None;
        if !self.connection.is_demo() {
            let Some(agent) = self.agents.iter().find(|agent| agent.id == "claude") else {
                self.set_error_toast_no_autofix("Claude Code isn't set up yet");
                return None;
            };
            let body = UpsertAgentReq {
                id: agent.id.clone(),
                name: agent.name.clone(),
                description: agent.description.clone(),
                transport: agent.transport.clone(),
                command: agent.command.clone(),
                args: agent.args.clone(),
                env: agent.env.clone(),
                default_model: agent.default_model.clone(),
                enabled: !agent.enabled,
            };
            effect = self.request(SettingsCommand::UpdateAgent {
                id: body.id.clone(),
                body,
            });
            effect.as_ref()?;
        }
        self.claude_agent_enabled = !self.claude_agent_enabled;
        self.set_info_toast(if self.claude_agent_enabled {
            "Claude Code enabled"
        } else {
            "Claude Code disabled"
        });
        effect
    }
}
