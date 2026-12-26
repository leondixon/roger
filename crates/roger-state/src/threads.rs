//! What the user does to one thread.

use crate::{AppState, BackendEffect};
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

    /// Sends a message to a thread. `kind` names it in the notice.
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
        } else {
            effect = self.request(TaskCommand::Send {
                task_id: task_id.to_string(),
                body: SendTaskMessageBody {
                    content: text.clone(),
                    attachments,
                    requested_node_id: None,
                },
            });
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
        self.set_info_toast(if kind == "Note" {
            "Note sent to thread"
        } else {
            "Follow-up sent"
        });
        effect
    }

    /// Gives the user back a message that could not be sent.
    pub(crate) fn return_thread_message(&mut self, task_id: &str, content: &str) {
        if let Some(notes) = self.task_notes.get_mut(task_id) {
            if let Some(index) = notes.iter().rposition(|note| note == content) {
                notes.remove(index);
            }
        }
        self.store_card_inputs();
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

    pub fn is_autonomous(&self, task_id: &str) -> bool {
        self.card_autonomy_overrides
            .get(task_id)
            .copied()
            .unwrap_or_else(|| {
                self.task_by_id(task_id)
                    .is_some_and(|task| task.autonomy_mode == AutonomyMode::Full)
            })
    }

    pub(crate) fn toggle_autonomy(&mut self, task_id: String) -> Option<BackendEffect> {
        let autonomous = !self.is_autonomous(&task_id);
        let mode = if autonomous {
            AutonomyMode::Full
        } else {
            AutonomyMode::Off
        };
        let effect = self.request(TaskCommand::SetAutonomy {
            task_id: task_id.clone(),
            autonomy_mode: mode,
        });
        if effect.is_some() || self.connection.is_demo() {
            self.edit_task(&task_id, |task| task.autonomy_mode = mode);
            self.card_autonomy_overrides.insert(task_id, autonomous);
        }
        effect
    }

    pub(crate) fn stop_thread(&mut self, task_id: String) -> Option<BackendEffect> {
        let effect = self.request(TaskCommand::Stop {
            task_id: task_id.clone(),
        });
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
        self.set_info_toast(format!("Stopped turn: {title}"));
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

    /// Runs the thread's first run command. The backend picks it when none is named.
    pub(crate) fn run_to_test(&mut self, task_id: String) -> Option<BackendEffect> {
        let effect = self.request(RunCommand::Start {
            task_id: task_id.clone(),
            body: StartTaskTestRunBody::default(),
        });
        if effect.is_some() || self.connection.is_demo() {
            let title = self.task_by_id(&task_id).map(|task| task.title.clone());
            let title = title.unwrap_or(task_id);
            self.set_info_toast(format!("Launching preview for {title}…"));
        }
        effect
    }

    pub(crate) fn merge_thread(&mut self, task_id: String) -> Option<BackendEffect> {
        let title = self.task_by_id(&task_id)?.title.clone();
        if self.connection.is_demo() {
            self.merge_demo_thread(&task_id);
            self.set_info_toast(format!("Merged: {title}"));
            self.sync_task_to_selected_deck();
            return None;
        }
        let effect = self.request(TaskCommand::Merge {
            task_id: task_id.clone(),
            body: None,
        })?;
        self.edit_task(&task_id, |task| {
            task.status = OrchTaskStatus::Shipping;
            task.merge_in_progress = true;
            task.merge_blocker = None;
        });
        self.set_info_toast(format!("Merging: {title}"));
        self.sync_task_to_selected_deck();
        Some(effect)
    }

    fn merge_demo_thread(&mut self, task_id: &str) {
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
        self.refresh_linear_summary();
        self.refresh_linear_summary();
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
        self.refresh_linear_summary();
        self.set_info_toast(format!("Accepted: {title}"));
        self.sync_task_to_selected_deck();
        effect
    }

    // --- Look ---

    /// Follows the look macOS is set to.
    pub fn set_system_theme(&mut self, mode: ThemeMode) {
        self.system_theme = mode;
        if self.theme_system && self.theme != mode {
            self.show_theme(mode);
            self.bump_rev();
        }
    }

    pub(crate) fn show_theme(&mut self, mode: ThemeMode) {
        self.theme = mode;
        self.canvas_style = match (mode, self.canvas_style) {
            (ThemeMode::Light, CanvasStyle::Orbit25) => CanvasStyle::Orbit25Light,
            (ThemeMode::Dark, CanvasStyle::Orbit25Light) => CanvasStyle::Orbit25,
            (_, style) => style,
        };
    }

    pub(crate) fn theme_setting(&self) -> &'static str {
        match (self.theme_system, self.theme) {
            (true, _) => "Follow system",
            (false, ThemeMode::Light) => "Light",
            (false, ThemeMode::Dark) => "Dark",
        }
    }

    /// Saves a look that is already shown. In read-only mode it lasts until Roger closes.
    pub(crate) fn save_look(&mut self, patch: Value) -> Option<BackendEffect> {
        if self.read_only {
            return None;
        }
        self.patch_settings(patch)
    }

    pub(crate) fn remember_canvas(&mut self) {
        let shows_graph = self.prefs.canvas_view.as_deref() == Some("graph");
        let view = match (self.canvas_mode, self.canvas_style) {
            (CanvasMode::Orbit25, CanvasStyle::Orbit25Light) => "orbit25light",
            (CanvasMode::Orbit25, _) => "orbit25",
            (CanvasMode::Cards, CanvasStyle::Classic) => "orbit",
            (CanvasMode::Cards, _) if shows_graph => "graph",
            (CanvasMode::Cards, _) => "board",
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
        let (mode, style) = match self.prefs.canvas_view.as_deref() {
            Some("board" | "graph") => (CanvasMode::Cards, CanvasStyle::Network),
            Some("orbit") => (CanvasMode::Cards, CanvasStyle::Classic),
            Some("orbit25") => (CanvasMode::Orbit25, CanvasStyle::Orbit25),
            Some("orbit25light") => (CanvasMode::Orbit25, CanvasStyle::Orbit25Light),
            _ => return,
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
