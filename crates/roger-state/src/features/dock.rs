use super::composer::LAUNCHER_DRAFT;
use super::toggle;
use crate::logic::integrations::build_team::encode_build_team;
use crate::logic::integrations::models::{
    build_unified_model_families, format_task_model_label, STAGE2_ORCHESTRATOR_NEON_MODEL,
};
use crate::logic::integrations::provider_usage::{
    build_visible_provider_usage, ProviderUsageSummary, UsageSource,
};
use crate::logic::threads::assignments::{secondary_ticket_id, thread_label, TicketPrefixes};
use crate::logic::threads::crew::{resolve_crew_identities, CrewIdentities};
use crate::logic::threads::routing_feedback::{
    can_switch_thread_model, default_switch_active_thread, infer_task_routing_tier,
    pick_default_expected_tier, ModelTier,
};
use crate::logic::threads::subthreads::{
    group_subthreads, is_waiting_on_subthreads, SubthreadGroups,
};
use crate::logic::threads::thread_blocking::{
    block_candidates, format_waiting_label, is_thread_blocked, waiting_blockers,
};
use crate::logic::threads::thread_context::{build_thread_context_item, ThreadContextOptions};
use crate::logic::threads::threads_hud::{
    describe_merge_pill, is_compute_paused_task, select_recent_ended_threads,
    select_threads_hud_state, thread_timestamp_ms, ThreadDockSection, ThreadStep,
    ThreadsHudOptions, ThreadsHudSelection,
};
use crate::{AppState, BackendEffect, DeckCard, DeckCardKind};
use roger_core::{
    CanvasMode, ComposerAction, DockAction, InspectorTab, PerfDisplayStyle, PerfSample,
    ThreadsDockView, UiAction, UiCommand,
};
use roger_protocol::{
    ApiCommand, BlockTaskBody, ComputeSnapshot, CreateOrchRoutingFeedbackRequest, OrchTask,
    OrchTaskBlocker, OrchTaskStatus, SettingsCommand, TaskCommand, TaskReply, WorkerCommand,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_ACKNOWLEDGED: usize = 200;
pub const DOCK_MENU: &str = "dock-thread-menu";
pub const DOCK_BLOCK_PICKER: &str = "dock-block-picker";
pub const DOCK_BLOCK_SEARCH: &str = "dock-block-search";
pub const DOCK_FLAG_REASON: &str = "dock-flag-reason";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BlockPicker {
    pub task_id: String,
    pub selected: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FlagDraft {
    pub task_id: String,
    pub tier: String,
    pub show_specific: bool,
    pub specific: String,
    pub switch_now: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Awaited {
    Cancel,
    Resume,
    StartNow { resumed: bool },
    CancelMerge,
    Block,
    Remove { title: String, subthreads: usize },
    Flag,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DockState {
    pub menu_task: Option<String>,
    pub confirm_remove: Option<String>,
    pub block_picker: Option<BlockPicker>,
    pub flag: Option<FlagDraft>,
    pub folded: Vec<String>,
    pub queued_only: bool,
    pub readout_open: bool,
    pub previous_sample: Option<PerfSample>,
    pub awaiting: HashMap<String, Awaited>,
}

pub struct DockThreads<'a> {
    pub selection: ThreadsHudSelection<'a>,
    pub subthreads: HashMap<&'a str, Vec<&'a OrchTask>>,
    pub cards: Vec<DeckCard>,
    pub recent_ended: Vec<&'a OrchTask>,
    pub ended_in_window: usize,
}

impl DockThreads<'_> {
    pub fn card_index(&self, task_id: &str) -> Option<usize> {
        self.cards.iter().position(|card| {
            // why: opening the blocked card must not move the thread out of Blocked.
            !matches!(card.kind, DeckCardKind::Blocked | DeckCardKind::Failed)
                && card.task_ids().any(|id| id == task_id)
        })
    }

    pub fn steps(&self) -> HashMap<&str, ThreadStep> {
        thread_steps(&self.cards)
    }
}

fn thread_steps(cards: &[DeckCard]) -> HashMap<&str, ThreadStep> {
    let mut steps = HashMap::new();
    for card in cards {
        let own = (card.task_id.as_str(), card.kind);
        let asked = card.ask.iter().flat_map(|ask| &ask.waiting);
        let asked = asked.map(|(task_id, kind)| (task_id.as_str(), *kind));
        for (task_id, kind) in std::iter::once(own).chain(asked) {
            let step = match kind {
                DeckCardKind::Plan => ThreadStep::Plan,
                DeckCardKind::Decision => ThreadStep::Decision,
                DeckCardKind::Permission | DeckCardKind::Approval => ThreadStep::Approval,
                DeckCardKind::Review | DeckCardKind::Audit | DeckCardKind::Results => {
                    ThreadStep::Review
                }
                DeckCardKind::Blocked
                | DeckCardKind::Failed
                | DeckCardKind::Chat
                | DeckCardKind::Reply
                | DeckCardKind::McpSetup => continue,
            };
            steps.entry(task_id).or_insert(step);
        }
    }
    steps
}

pub fn section_key(section: ThreadDockSection) -> &'static str {
    match section {
        ThreadDockSection::Plan => "plan",
        ThreadDockSection::Decision => "decision",
        ThreadDockSection::Approval => "approval",
        ThreadDockSection::Review => "review",
        ThreadDockSection::Working => "working",
        ThreadDockSection::Queued => "queued",
        ThreadDockSection::Blocked => "blocked",
        ThreadDockSection::Paused => "paused",
        ThreadDockSection::Completed => "completed",
        ThreadDockSection::Ended => "ended",
    }
}

pub fn is_cancellable(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::Queued
            | OrchTaskStatus::Running
            | OrchTaskStatus::Paused
            | OrchTaskStatus::NeedsDecision
            | OrchTaskStatus::NeedsApproval
    )
}

pub fn can_block(task: &OrchTask) -> bool {
    let set = |value: &Option<String>| value.as_deref().is_some_and(|text| !text.is_empty());
    if set(&task.parent_task_id)
        || task.status == OrchTaskStatus::Shipping
        || task.merge_in_progress
    {
        return false;
    }
    match task.status {
        OrchTaskStatus::Completed => !set(&task.merged_at) && !set(&task.acknowledged_at),
        status => !matches!(status, OrchTaskStatus::Failed | OrchTaskStatus::Cancelled),
    }
}

pub fn can_resume(task: &OrchTask, has_card: bool) -> bool {
    !has_card && !is_waiting_on_subthreads(task) && matches!(task.status, OrchTaskStatus::Paused)
}

impl AppState {
    pub(crate) fn apply_dock(&mut self, action: DockAction) -> Option<BackendEffect> {
        match action {
            DockAction::ToggleSection(section) => {
                self.edit_prefs(|prefs| toggle(&mut prefs.collapsed_thread_sections, section));
            }
            DockAction::DismissEnded(task_id) => {
                let now = self.now_ms;
                self.edit_prefs(|prefs| {
                    prefs.dismissed_ended_tasks.insert(task_id, now);
                });
            }
            DockAction::Open(task_id) => return self.open_from_dock(task_id),
            DockAction::Attach(task_id) => return self.attach_thread(&task_id),
            DockAction::OpenMenu(task_id) => {
                self.features.dock.menu_task = Some(task_id);
                return Some(BackendEffect::Ui(UiCommand::OpenPopover {
                    id: DOCK_MENU.to_string(),
                    anchor: roger_core::AnchorTo::Pointer,
                }));
            }
            DockAction::Expand => {
                let selection = self.dock_threads().selection;
                let nothing_recent =
                    selection.visible_count == 0 && !selection.hidden_history.is_empty();
                if nothing_recent {
                    self.threads_dock_view = ThreadsDockView::History;
                }
                return self.apply_action_inner(UiAction::ToggleThreadsDock);
            }
            DockAction::Resume(task_id) => {
                return self.act_on_thread(
                    task_id.clone(),
                    Awaited::Resume,
                    TaskCommand::Resume {
                        task_id,
                        prompt: None,
                    },
                    |task| task.status = OrchTaskStatus::Running,
                );
            }
            DockAction::StartNow(task_id) => {
                let resumed = self
                    .task_by_id(&task_id)
                    .is_some_and(is_compute_paused_task);
                return self.act_on_thread(
                    task_id.clone(),
                    Awaited::StartNow { resumed },
                    TaskCommand::StartNow { task_id },
                    |task| task.status = OrchTaskStatus::Running,
                );
            }
            DockAction::Cancel(task_id) => {
                return self.act_on_thread(
                    task_id.clone(),
                    Awaited::Cancel,
                    TaskCommand::Cancel { task_id },
                    |task| task.status = OrchTaskStatus::Cancelled,
                );
            }
            DockAction::CancelMerge(task_id) => {
                return self.act_on_thread(
                    task_id.clone(),
                    Awaited::CancelMerge,
                    TaskCommand::CancelMerge { task_id },
                    |task| task.merge_queued = false,
                );
            }
            DockAction::Remove(task_id) => {
                if self.may_hold_work(&task_id) {
                    self.features.dock.confirm_remove = Some(task_id);
                } else {
                    return self.remove_thread(task_id);
                }
            }
            DockAction::ConfirmRemove(task_id) => {
                if self.features.dock.confirm_remove.take() == Some(task_id.clone()) {
                    return self.remove_thread(task_id);
                }
            }
            DockAction::CancelRemove => self.features.dock.confirm_remove = None,
            DockAction::ShowResults(task_id) => {
                return self.request(TaskCommand::ShowResults { task_id });
            }
            DockAction::ToggleSubthreads(task_id) => {
                toggle(&mut self.features.dock.folded, task_id);
            }
            DockAction::ShowQueuedOnly(only) => self.features.dock.queued_only = only,
            DockAction::StopLoop { task_id, graceful } => {
                return self.request(TaskCommand::StopLoop { task_id, graceful });
            }
            DockAction::PickBlockers(task_id) => {
                self.features.dock.block_picker = Some(BlockPicker {
                    task_id,
                    selected: Vec::new(),
                });
                self.features.shell.fields.remove(DOCK_BLOCK_SEARCH);
                return Some(BackendEffect::Ui(UiCommand::OpenPopover {
                    id: DOCK_BLOCK_PICKER.to_string(),
                    anchor: roger_core::AnchorTo::Pointer,
                }));
            }
            DockAction::ToggleBlocker(id) => {
                if let Some(picker) = &mut self.features.dock.block_picker {
                    toggle(&mut picker.selected, id);
                }
            }
            DockAction::ConfirmBlock => return self.confirm_block(),
            DockAction::FlagModel(task_id) => self.open_flag(task_id),
            DockAction::FlagTier(tier) => {
                if let Some(flag) = &mut self.features.dock.flag {
                    flag.tier = tier;
                    flag.specific.clear();
                }
            }
            DockAction::FlagToggleSpecific => {
                if let Some(flag) = &mut self.features.dock.flag {
                    flag.show_specific = !flag.show_specific;
                    if !flag.show_specific {
                        flag.specific.clear();
                    }
                }
            }
            DockAction::FlagSpecific(choice) => {
                if let Some(flag) = &mut self.features.dock.flag {
                    flag.specific = choice;
                }
                return Some(BackendEffect::Ui(UiCommand::ClosePopover {
                    id: "dock-flag-models".to_string(),
                }));
            }
            DockAction::FlagReason(reason) => {
                let fields = &mut self.features.shell.fields;
                let known = fields.get(DOCK_FLAG_REASON).map(|text| text.trim());
                if known == Some(reason.as_str()) {
                    fields.remove(DOCK_FLAG_REASON);
                } else {
                    fields.insert(DOCK_FLAG_REASON.to_string(), reason);
                }
            }
            DockAction::FlagToggleSwitch => {
                if let Some(flag) = &mut self.features.dock.flag {
                    flag.switch_now = !flag.switch_now;
                }
            }
            DockAction::FlagSubmit => return self.submit_flag(),
            DockAction::CloseFlag => self.features.dock.flag = None,
            DockAction::RefreshUsage(provider) => {
                let command = if provider == "claude" {
                    SettingsCommand::ClaudeUsage { refresh: true }
                } else {
                    SettingsCommand::AntigravityUsage { refresh: true }
                };
                return self.request(command);
            }
            DockAction::SetStripStyle(style) => {
                self.perf_display_style = if style == "compact" {
                    PerfDisplayStyle::Compact
                } else {
                    PerfDisplayStyle::ThreeChip
                };
                return self
                    .patch_settings(serde_json::json!({ "performance_strip_style": style }));
            }
            DockAction::TogglePerfReadout => {
                let open = !self.features.dock.readout_open;
                self.features.dock.readout_open = open;
                if !open {
                    self.features.dock.previous_sample = None;
                    self.native.perf_sample = None;
                }
                return Some(BackendEffect::Native(roger_core::NativeAction::WatchPerf(
                    open,
                )));
            }
        }
        None
    }

    fn open_from_dock(&mut self, task_id: String) -> Option<BackendEffect> {
        let task = self.task_by_id(&task_id)?;
        let blocked = is_thread_blocked(task);
        if let Some(index) = self
            .deck_cards()
            .iter()
            .position(|card| card.task_ids().any(|id| id == task_id))
        {
            self.apply_action_inner(UiAction::SetCanvasMode(CanvasMode::Cards));
            return self.apply_action_inner(UiAction::SelectDeckIndex(index));
        }
        if blocked {
            self.apply_action_inner(UiAction::SetCanvasMode(CanvasMode::Cards));
            return self.apply_action_inner(UiAction::OpenBlockedCard(task_id));
        }
        self.apply_action_inner(UiAction::OpenInspector {
            task_id,
            tab: InspectorTab::Activity,
        })
    }

    fn attach_thread(&mut self, task_id: &str) -> Option<BackendEffect> {
        let task = self.task_by_id(task_id)?;
        let project_name = task.project_id.as_ref().and_then(|id| {
            let project = self.projects.iter().find(|project| project.id == *id)?;
            Some(project.name.as_str())
        });
        let pending_decisions = self
            .decisions
            .iter()
            .filter(|decision| decision.task_id == task_id && decision.status == "pending")
            .count() as u64;
        let crew_identity = self.crew_identities(&self.dock_threads()).get(task_id).copied();
        let item = build_thread_context_item(
            task,
            &ThreadContextOptions {
                project_name,
                crew_identity,
                live_activity: self.live_activity.get(task_id).map(String::as_str),
                pending_decisions: Some(pending_decisions),
                ..Default::default()
            },
        );
        self.apply_composer(ComposerAction::AttachContext {
            draft: LAUNCHER_DRAFT.to_string(),
            item,
        });
        Some(BackendEffect::Ui(UiCommand::Focus {
            id: "launcher-input".to_string(),
        }))
    }

    fn act_on_thread(
        &mut self,
        task_id: String,
        awaited: Awaited,
        command: TaskCommand,
        demo_edit: impl FnOnce(&mut OrchTask),
    ) -> Option<BackendEffect> {
        if self.connection.is_demo() {
            self.edit_task(&task_id, demo_edit);
            self.announce_thread_action(&task_id, awaited);
            return None;
        }
        if self.is_loading(command.clone()) {
            return None;
        }
        let effect = self.request(command)?;
        self.features.dock.awaiting.insert(task_id, awaited);
        Some(effect)
    }

    /// why: removing deletes the worktree and branch, so anything not known to be merged counts.
    fn may_hold_work(&self, task_id: &str) -> bool {
        let filled = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.is_empty());
        self.every_task()
            .filter(|task| task.id == task_id || task.parent_task_id.as_deref() == Some(task_id))
            .any(|task| {
                filled(&task.worktree_path)
                    || (!filled(&task.merged_at) && (filled(&task.branch) || task.changed_code))
            })
    }

    fn remove_thread(&mut self, task_id: String) -> Option<BackendEffect> {
        let title = self.task_by_id(&task_id)?.title.clone();
        let subthreads = self
            .every_task()
            .filter(|task| task.parent_task_id.as_deref() == Some(task_id.as_str()))
            .count();
        let awaited = Awaited::Remove { title, subthreads };
        if self.connection.is_demo() {
            self.remove_task(&task_id);
            self.announce_thread_action(&task_id, awaited);
            return None;
        }
        let command = TaskCommand::Delete {
            task_id: task_id.clone(),
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        let effect = self.request(command)?;
        self.features.dock.awaiting.insert(task_id, awaited);
        Some(effect)
    }

    fn confirm_block(&mut self) -> Option<BackendEffect> {
        let picker = self.features.dock.block_picker.as_ref()?;
        if picker.selected.is_empty() {
            return None;
        }
        let task_id = picker.task_id.clone();
        let blocker_task_ids = picker.selected.clone();
        let blockers: Vec<OrchTaskBlocker> = blocker_task_ids
            .iter()
            .map(|id| OrchTaskBlocker {
                task_id: id.clone(),
                title: self
                    .task_by_id(id)
                    .map_or_else(String::new, |task| task.title.clone()),
                ..Default::default()
            })
            .collect();
        let effect = self.act_on_thread(
            task_id.clone(),
            Awaited::Block,
            TaskCommand::Block {
                task_id,
                body: BlockTaskBody {
                    blocker_task_ids,
                    note: None,
                },
            },
            |task| task.blocked_by = blockers,
        );
        if effect.is_none() && !self.connection.is_demo() {
            return None;
        }
        self.features.dock.block_picker = None;
        self.pending_effects.extend(effect);
        Some(BackendEffect::Ui(UiCommand::ClosePopover {
            id: DOCK_BLOCK_PICKER.to_string(),
        }))
    }

    fn open_flag(&mut self, task_id: String) {
        let Some(task) = self.task_by_id(&task_id) else {
            return;
        };
        let actual = self.routing_tier_of(task);
        let flag = FlagDraft {
            tier: pick_default_expected_tier(actual).id().to_string(),
            show_specific: false,
            specific: String::new(),
            switch_now: default_switch_active_thread(task.status),
            task_id,
        };
        self.features.shell.fields.remove(DOCK_FLAG_REASON);
        self.features.dock.flag = Some(flag);
    }

    pub fn flag_changes_model(&self) -> bool {
        let Some(flag) = &self.features.dock.flag else {
            return false;
        };
        let Some(task) = self.task_by_id(&flag.task_id) else {
            return false;
        };
        if let Some((_, model)) = flag.specific.split_once("::") {
            return !model.eq_ignore_ascii_case(task.model.trim());
        }
        self.routing_tier_of(task).map(ModelTier::id) != Some(flag.tier.as_str())
    }

    pub fn is_model_flagged(&self, task_id: &str) -> bool {
        let feedback = &self.features.settings.routing_feedback;
        feedback
            .iter()
            .any(|item| item.task_id.as_deref() == Some(task_id))
    }

    pub fn routing_tier_of(&self, task: &OrchTask) -> Option<ModelTier> {
        let settings = self.settings.clone().unwrap_or_default();
        infer_task_routing_tier(task, &settings)
    }

    fn submit_flag(&mut self) -> Option<BackendEffect> {
        if !self.flag_changes_model() {
            return None;
        }
        let flag = self.features.dock.flag.clone()?;
        let can_switch = self
            .task_by_id(&flag.task_id)
            .is_some_and(|task| can_switch_thread_model(task.status));
        let specific = flag.specific.split_once("::");
        let body = CreateOrchRoutingFeedbackRequest {
            expected_tier: specific.is_none().then(|| flag.tier.clone()),
            expected_model: specific.map(|(_, model)| model.to_string()),
            expected_agent_id: specific.map(|(agent, _)| agent.to_string()),
            reason: Some(self.field_text(DOCK_FLAG_REASON).trim().to_string()),
            switch_active_thread: Some(can_switch && flag.switch_now),
        };
        if self.connection.is_demo() {
            self.features.dock.flag = None;
            self.announce_thread_action(&flag.task_id, Awaited::Flag);
            return None;
        }
        let effect = self.request(TaskCommand::SubmitRoutingFeedback {
            task_id: flag.task_id.clone(),
            body,
        })?;
        self.features
            .dock
            .awaiting
            .insert(flag.task_id, Awaited::Flag);
        Some(effect)
    }

    pub fn routing_model_choices(&self) -> Vec<(String, String)> {
        let mut choices: Vec<(String, String)> = Vec::new();
        let mut add = |agent: &str, model: &str, label: String| {
            let value = format!("{agent}::{model}");
            if !choices
                .iter()
                .any(|(known, _)| known.eq_ignore_ascii_case(&value))
            {
                choices.push((value, label));
            }
        };
        add(
            "agy",
            STAGE2_ORCHESTRATOR_NEON_MODEL,
            "Orchestrator (Neon)".to_string(),
        );
        let settings = &self.features.settings;
        let families = build_unified_model_families(
            settings.models.as_ref(),
            &self.agents,
            settings.integrations.as_ref(),
        );
        let opus = families.iter().find(|family| {
            family.agent_id.as_deref() == Some("claude")
                && family.label.to_lowercase().contains("opus")
        });
        for variant in opus.iter().flat_map(|family| &family.supported_efforts) {
            let model = encode_build_team(&format!("opus-{}", variant.id.as_str()), "sonnet-high");
            let label = format!(
                "{} ({})",
                format_task_model_label(&model, None),
                variant.id.label()
            );
            add("claude", &model, label);
        }
        for family in &families {
            let agent = family.agent_id.as_deref().unwrap_or("agy");
            for variant in &family.supported_efforts {
                let label = format!("{} ({})", family.label, variant.id.label());
                add(agent, &variant.model_id, label);
            }
            if family.supported_efforts.is_empty() {
                add(agent, &family.fallback_model_id, family.label.clone());
            }
        }
        choices
    }

    pub(crate) fn dock_task_replied(&mut self, command: &TaskCommand, reply: &TaskReply) {
        let (task_id, matches): (&String, fn(&Awaited) -> bool) = match command {
            TaskCommand::Cancel { task_id } => (task_id, |a| *a == Awaited::Cancel),
            TaskCommand::Resume { task_id, .. } => (task_id, |a| *a == Awaited::Resume),
            TaskCommand::StartNow { task_id } => {
                (task_id, |a| matches!(a, Awaited::StartNow { .. }))
            }
            TaskCommand::CancelMerge { task_id } => (task_id, |a| *a == Awaited::CancelMerge),
            TaskCommand::Block { task_id, .. } => (task_id, |a| *a == Awaited::Block),
            TaskCommand::Delete { task_id } => (task_id, |a| matches!(a, Awaited::Remove { .. })),
            TaskCommand::SubmitRoutingFeedback { task_id, .. } => {
                (task_id, |a| *a == Awaited::Flag)
            }
            _ => return,
        };
        if !self
            .features
            .dock
            .awaiting
            .get(task_id)
            .is_some_and(matches)
        {
            return;
        }
        let Some(awaited) = self.features.dock.awaiting.remove(task_id) else {
            return;
        };
        if let TaskReply::SubmitRoutingFeedback(reply) = reply {
            if self.features.dock.flag.as_ref().map(|f| &f.task_id) == Some(task_id) {
                self.features.dock.flag = None;
            }
            if reply.switched {
                let models = self.features.settings.models.as_ref();
                let label = format_task_model_label(&reply.task.model, models);
                self.set_success_toast(format!(
                    "Saved routing feedback & switched thread to {label}"
                ));
                return;
            }
        }
        if matches!(awaited, Awaited::StartNow { .. }) {
            self.enqueue(WorkerCommand::Compute {});
        }
        self.announce_thread_action(task_id, awaited);
    }

    fn announce_thread_action(&mut self, task_id: &str, awaited: Awaited) {
        let title = self
            .task_by_id(task_id)
            .map_or_else(String::new, |task| task.title.clone());
        match awaited {
            Awaited::Cancel => self.set_info_toast(format!("Cancelled “{title}”")),
            Awaited::Resume => self.set_success_toast(format!("Resumed “{title}”")),
            Awaited::StartNow { resumed } => {
                let verb = if resumed { "Resumed" } else { "Started" };
                self.set_success_toast(format!("{verb} “{title}”"));
            }
            Awaited::CancelMerge => {
                self.set_info_toast(format!("Cancelled automatic merge for “{title}”"));
            }
            Awaited::Block => self.set_success_toast(format!("“{title}” is on hold")),
            Awaited::Remove {
                title,
                subthreads: 0,
            } => {
                self.set_info_toast(format!("Removed “{title}”"));
            }
            Awaited::Remove { title, subthreads } => {
                self.set_info_toast(format!(
                    "Removed “{title}” and its {subthreads} sub-threads"
                ));
            }
            Awaited::Flag => self.set_success_toast(
                "Saved routing feedback — Roger will apply this to future threads",
            ),
        }
    }

    pub fn every_task(&self) -> impl Iterator<Item = &OrchTask> {
        self.tasks
            .iter()
            .chain(&self.history_tasks)
            .chain(&self.failed_tasks)
    }

    pub fn dock_threads(&self) -> DockThreads<'_> {
        let SubthreadGroups {
            top_level,
            by_parent,
        } = group_subthreads(self.every_task());
        let cards = self.deck_cards();
        let mut card_keys: HashMap<String, String> = HashMap::new();
        for card in cards
            .iter()
            .filter(|c| !matches!(c.kind, DeckCardKind::Blocked | DeckCardKind::Failed))
        {
            for task_id in card.task_ids() {
                card_keys
                    .entry(task_id.to_string())
                    .or_insert_with(|| card.id.clone());
            }
        }
        let selection = select_threads_hud_state(
            top_level,
            &ThreadsHudOptions {
                card_keys: Some(&card_keys),
                ..ThreadsHudOptions::at(self.now_ms)
            },
        );
        let in_window =
            select_recent_ended_threads(&selection.all.ended, self.now_ms, &HashMap::new());
        let ended_in_window = in_window.len();
        let dismissed = &self.prefs.dismissed_ended_tasks;
        let recent_ended = in_window
            .into_iter()
            .filter(|task| {
                dismissed
                    .get(&task.id)
                    .is_none_or(|at| thread_timestamp_ms(task).is_some_and(|t| t > *at))
            })
            .collect();
        DockThreads {
            selection,
            subthreads: by_parent,
            cards,
            recent_ended,
            ended_in_window,
        }
    }

    pub fn crew_identities(&self, threads: &DockThreads<'_>) -> CrewIdentities {
        let mut seen = std::collections::HashSet::new();
        let mut ids: Vec<&str> = Vec::new();
        for task in self
            .every_task()
            .filter(|t| t.status == OrchTaskStatus::Running)
        {
            if seen.insert(task.id.as_str()) {
                ids.push(&task.id);
            }
        }
        for task in &threads.selection.all.attention {
            if seen.insert(task.id.as_str()) {
                ids.push(&task.id);
            }
        }
        resolve_crew_identities(&ids, &CrewIdentities::new())
    }

    pub fn orbit_crew_identities(
        &self,
        threads: &DockThreads<'_>,
        orbit_ids: &[&str],
    ) -> CrewIdentities {
        let dock = self.crew_identities(threads);
        resolve_crew_identities(orbit_ids, &dock)
    }

    pub fn ticket_prefixes(&self) -> TicketPrefixes {
        self.projects
            .iter()
            .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
            .collect()
    }

    pub fn is_section_collapsed(&self, section: &str) -> bool {
        self.prefs
            .collapsed_thread_sections
            .iter()
            .any(|known| known == section)
    }

    pub fn live_activity_of<'a>(&'a self, task: &'a OrchTask) -> Option<&'a str> {
        self.live_activity
            .get(&task.id)
            .map(String::as_str)
            .or(task.current_activity.as_deref())
            .filter(|text| !text.is_empty())
    }

    pub fn blocked_row_detail(&self, task: &OrchTask) -> String {
        let waiting = format_waiting_label(task);
        if task.status.is_live() {
            let mut rest = waiting.chars();
            let first = rest.next().map(|c| c.to_lowercase().to_string());
            return format!(
                "Finishing its turn, then {}{}",
                first.unwrap_or_default(),
                rest.as_str()
            );
        }
        waiting_blockers(task)
            .find(|blocker| {
                self.task_by_id(&blocker.task_id)
                    .is_some_and(|task| task.status == OrchTaskStatus::Failed)
            })
            .map_or(waiting, |blocker| format!("{} failed", blocker.title))
    }

    pub fn thread_row_tooltip(
        &self,
        task: &OrchTask,
        prefixes: &TicketPrefixes,
        has_card: bool,
    ) -> String {
        let mut name = thread_label(task, prefixes);
        if let Some(secondary) = secondary_ticket_id(task, prefixes) {
            name = format!("{name} · {secondary}");
        }
        let activity = self.live_activity_of(task);
        let detail = if is_thread_blocked(task) {
            return format!(
                "{name} — Blocked. {} · Shift+Click to attach",
                self.blocked_row_detail(task)
            );
        } else if let Some(pill) = describe_merge_pill(task) {
            pill.title
        } else if has_card {
            "Click to open card".to_string()
        } else if let Some(activity) =
            activity.filter(|_| task.status.is_live() || task.status == OrchTaskStatus::ReadyToShip)
        {
            activity.to_string()
        } else if is_waiting_on_subthreads(task) {
            "Waiting for its sub-threads".to_string()
        } else if is_compute_paused_task(task) {
            task.queue_reason
                .clone()
                .unwrap_or_else(|| "Paused for compute — will resume automatically".to_string())
        } else if let Some(reason) = task
            .queue_reason
            .as_ref()
            .filter(|_| task.status == OrchTaskStatus::Queued)
        {
            reason.clone()
        } else if matches!(task.status, OrchTaskStatus::Paused | OrchTaskStatus::Queued) {
            activity
                .unwrap_or("Paused — click Resume to continue")
                .to_string()
        } else if let Some(error) = task
            .error
            .as_ref()
            .filter(|_| task.status == OrchTaskStatus::Failed)
        {
            error.clone()
        } else if !task.latest_summary.is_empty() {
            task.latest_summary.clone()
        } else {
            "Click to view activity".to_string()
        };
        format!("{name} — {detail} · Shift+Click to attach")
    }

    pub fn blocker_choices(&self, task_id: &str) -> (usize, Vec<&OrchTask>) {
        let acknowledged: Vec<&str> = self
            .prefs
            .acknowledged_task_ids
            .iter()
            .map(String::as_str)
            .collect();
        let candidates = block_candidates(self.every_task(), task_id, &acknowledged, self.now_ms);
        let total = candidates.len();
        let query = self.field_text(DOCK_BLOCK_SEARCH).to_lowercase();
        let shown = candidates
            .into_iter()
            .filter(|task| {
                let title = task.title.to_lowercase();
                query.split_whitespace().all(|word| title.contains(word))
            })
            .collect();
        (total, shown)
    }

    pub fn provider_usage(&self) -> Vec<ProviderUsageSummary> {
        let settings = &self.features.settings;
        let claude = SettingsCommand::ClaudeUsage { refresh: true };
        let antigravity = SettingsCommand::AntigravityUsage { refresh: true };
        build_visible_provider_usage(
            settings.integrations.as_ref(),
            UsageSource {
                usage: settings.claude_usage.as_ref(),
                loading: self.is_loading(claude.clone()),
                error: self.load_error(claude),
            },
            UsageSource {
                usage: settings.antigravity_usage.as_ref(),
                loading: self.is_loading(antigravity.clone()),
                error: self.load_error(antigravity),
            },
            self.now_ms,
        )
    }

    pub fn compute_reading(&self) -> Option<ComputeSnapshot> {
        if let Some(compute) = &self.compute {
            return Some(compute.clone());
        }
        self.connection.is_demo().then(|| ComputeSnapshot {
            cpu_pct: f32::from(self.perf_cpu_pct),
            gpu_pct: self.perf_gpu_pct.map(f32::from),
            ram_pct: f32::from(self.perf_ram_pct),
            active_tasks: usize::from(self.perf_slots_used),
            max_concurrent_tasks: u32::from(self.perf_slots_total),
            max_cpu_pct: 90,
            max_gpu_pct: 85,
            max_ram_pct: 85,
            caps_enabled: self.compute_caps_enabled,
            queue_paused: self.perf_pause_queue,
            ..Default::default()
        })
    }

    pub fn is_thread_busy(&self, task_id: &str) -> bool {
        let id = || task_id.to_string();
        [
            ApiCommand::from(TaskCommand::Cancel { task_id: id() }),
            TaskCommand::Resume {
                task_id: id(),
                prompt: None,
            }
            .into(),
            TaskCommand::StartNow { task_id: id() }.into(),
            TaskCommand::CancelMerge { task_id: id() }.into(),
            TaskCommand::Delete { task_id: id() }.into(),
            TaskCommand::ShowResults { task_id: id() }.into(),
        ]
        .into_iter()
        .any(|command| self.is_loading(command))
    }

    pub(crate) fn acknowledge_task(&mut self, task_id: &str) {
        self.edit_prefs(|prefs| {
            let known = &mut prefs.acknowledged_task_ids;
            known.retain(|id| id != task_id);
            known.push(task_id.to_string());
            let excess = known.len().saturating_sub(MAX_ACKNOWLEDGED);
            known.drain(..excess);
        });
    }

    pub(crate) fn unacknowledge_task(&mut self, task_id: &str) {
        self.edit_prefs(|prefs| prefs.acknowledged_task_ids.retain(|id| id != task_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::NativeAction;
    use roger_protocol::{ApiResponse, Project};

    fn thread(id: &str, status: OrchTaskStatus) -> OrchTask {
        OrchTask {
            id: id.into(),
            title: format!("Thread {id}"),
            status,
            updated_at: "2026-12-26T10:00:00Z".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_thread_with_several_cards_is_listed_under_its_first() {
        let card = |kind| DeckCard {
            id: format!("{kind:?}"),
            kind,
            task_id: "a".into(),
            ticket_number: 1,
            decision_id: None,
            title: String::new(),
            subtitle: String::new(),
            summary: String::new(),
            ask: None,
        };
        let cards = [
            card(DeckCardKind::Blocked),
            card(DeckCardKind::Approval),
            card(DeckCardKind::Review),
        ];
        assert_eq!(thread_steps(&cards)["a"], ThreadStep::Approval);
    }

    fn live(tasks: Vec<OrchTask>) -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:47999", false);
        state.connection = crate::ConnectionStatus::Connected;
        state.projects = vec![Project {
            id: "p1".into(),
            name: "payments".into(),
            ticket_prefix: "PAY".into(),
            ..Default::default()
        }];
        for task in tasks {
            state.receive_task(task);
        }
        state.take_effects();
        state
    }

    fn sent(effect: Option<BackendEffect>) -> ApiCommand {
        match effect {
            Some(BackendEffect::Api(command)) => *command,
            other => panic!("expected one request, got {other:?}"),
        }
    }

    fn toast(state: &AppState) -> &str {
        state.status_toast.as_deref().unwrap_or_default()
    }

    #[test]
    fn removing_a_thread_that_may_hold_work_asks_first() {
        type Change = fn(&mut OrchTask);
        let kept: [(Change, bool); 5] = [
            (|_| {}, false),
            (|task| task.merged_at = Some("2026-01-01".into()), false),
            (|task| task.branch = Some("roger/t1".into()), true),
            (|task| task.changed_code = true, true),
            (|task| task.worktree_path = Some("/w".into()), true),
        ];
        for (change, asks) in kept {
            let mut state = live(vec![thread("t1", OrchTaskStatus::Running)]);
            change(&mut state.tasks[0]);
            let remove = || DockAction::Remove("t1".into()).into();
            let confirm = |id: &str| DockAction::ConfirmRemove(id.into()).into();
            if !asks {
                assert!(state.apply_action(remove()).is_some());
                assert_eq!(state.features.dock.confirm_remove, None);
                continue;
            }
            assert_eq!(state.apply_action(remove()), None);
            assert_eq!(state.apply_action(confirm("other")), None);
            assert_eq!(state.apply_action(remove()), None);
            assert_eq!(
                sent(state.apply_action(confirm("t1"))),
                ApiCommand::from(TaskCommand::Delete {
                    task_id: "t1".into()
                })
            );
        }
    }

    #[test]
    fn each_row_action_sends_exactly_its_own_command_for_that_thread() {
        let id = || "t1".to_string();
        let cases: [(DockAction, TaskCommand); 7] = [
            (
                DockAction::Resume(id()),
                TaskCommand::Resume {
                    task_id: id(),
                    prompt: None,
                },
            ),
            (
                DockAction::StartNow(id()),
                TaskCommand::StartNow { task_id: id() },
            ),
            (
                DockAction::Cancel(id()),
                TaskCommand::Cancel { task_id: id() },
            ),
            (
                DockAction::Remove(id()),
                TaskCommand::Delete { task_id: id() },
            ),
            (
                DockAction::CancelMerge(id()),
                TaskCommand::CancelMerge { task_id: id() },
            ),
            (
                DockAction::ShowResults(id()),
                TaskCommand::ShowResults { task_id: id() },
            ),
            (
                DockAction::StopLoop {
                    task_id: id(),
                    graceful: true,
                },
                TaskCommand::StopLoop {
                    task_id: id(),
                    graceful: true,
                },
            ),
        ];
        for (action, command) in cases {
            let mut state = live(vec![
                thread("t1", OrchTaskStatus::Paused),
                thread("t2", OrchTaskStatus::Paused),
            ]);
            assert_eq!(
                sent(state.apply_action(action.into())),
                ApiCommand::from(command)
            );
        }
    }

    #[test]
    fn an_answer_is_announced_only_for_what_the_dock_asked() {
        let mut state = live(vec![thread("t1", OrchTaskStatus::Running)]);
        let command = sent(state.apply_action(DockAction::Cancel("t1".into()).into()));
        let cancelled = thread("t1", OrchTaskStatus::Cancelled);
        let reply = || ApiResponse::Task(TaskReply::Cancel(Box::new(cancelled.clone())));
        state.apply_response(&command, reply());
        assert_eq!(toast(&state), "Cancelled “Thread t1”");
        assert!(state.failed_tasks.iter().any(|task| task.id == "t1"));

        state.status_toast = None;
        state.apply_response(&command, reply());
        assert_eq!(state.status_toast, None);
    }

    #[test]
    fn read_only_mode_sends_nothing_and_changes_nothing() {
        let mut state = live(vec![thread("t1", OrchTaskStatus::Running)]);
        state.read_only = true;
        assert_eq!(
            state.apply_action(DockAction::Cancel("t1".into()).into()),
            None
        );
        assert!(state.features.dock.awaiting.is_empty());
        assert_eq!(state.tasks[0].status, OrchTaskStatus::Running);
    }

    #[test]
    fn holding_a_thread_sends_the_picked_blockers() {
        let mut state = live(vec![
            thread("t1", OrchTaskStatus::Running),
            thread("t2", OrchTaskStatus::Running),
            thread("t3", OrchTaskStatus::Running),
        ]);
        state.apply_action(DockAction::PickBlockers("t1".into()).into());
        let (total, choices) = state.blocker_choices("t1");
        assert_eq!((total, choices.len()), (2, 2));
        assert_eq!(state.apply_action(DockAction::ConfirmBlock.into()), None);

        state.apply_action(DockAction::ToggleBlocker("t3".into()).into());
        state.apply_action(DockAction::ConfirmBlock.into());
        let expected = ApiCommand::from(TaskCommand::Block {
            task_id: "t1".into(),
            body: BlockTaskBody {
                blocker_task_ids: vec!["t3".into()],
                note: None,
            },
        });
        assert_eq!(
            state.take_effects(),
            [BackendEffect::Api(Box::new(expected))]
        );
        assert!(state.features.dock.block_picker.is_none());
    }

    #[test]
    fn flagging_sends_the_tier_or_the_specific_model_shown() {
        let mut task = thread("t1", OrchTaskStatus::Running);
        task.model_tier = Some("sub".into());
        task.model = "sonnet-medium".into();
        let mut state = live(vec![task]);
        state.apply_action(DockAction::FlagModel("t1".into()).into());
        assert!(state.flag_changes_model());
        state.apply_action(DockAction::FlagTier("sub".into()).into());
        assert!(!state.flag_changes_model());
        assert_eq!(state.apply_action(DockAction::FlagSubmit.into()), None);

        state.apply_action(DockAction::FlagTier("main".into()).into());
        state.apply_action(DockAction::FlagReason("needs more care".into()).into());
        let body = CreateOrchRoutingFeedbackRequest {
            expected_tier: Some("main".into()),
            expected_model: None,
            expected_agent_id: None,
            reason: Some("needs more care".into()),
            switch_active_thread: Some(false),
        };
        let expected = TaskCommand::SubmitRoutingFeedback {
            task_id: "t1".into(),
            body,
        };
        assert_eq!(
            sent(state.apply_action(DockAction::FlagSubmit.into())),
            ApiCommand::from(expected)
        );

        state.apply_action(DockAction::FlagSpecific("claude::opus-high".into()).into());
        state.apply_action(DockAction::FlagToggleSwitch.into());
        assert!(!state.is_model_flagged("t1"));
        let command = sent(state.apply_action(DockAction::FlagSubmit.into()));
        let feedback = roger_protocol::OrchRoutingFeedback {
            id: "f1".into(),
            task_id: Some("t1".into()),
            ..Default::default()
        };
        state.apply_response(
            &command,
            ApiResponse::Task(TaskReply::SubmitRoutingFeedback(Box::new(
                roger_protocol::CreateOrchRoutingFeedbackResponse {
                    feedback,
                    task: state.tasks[0].clone(),
                    switched: false,
                },
            ))),
        );
        assert!(state.is_model_flagged("t1"));
        assert!(state.features.dock.flag.is_none());
        let ApiCommand::Task(TaskCommand::SubmitRoutingFeedback { body, .. }) = command else {
            panic!("not a feedback request");
        };
        assert_eq!(body.expected_tier, None);
        assert_eq!(body.expected_model.as_deref(), Some("opus-high"));
        assert_eq!(body.expected_agent_id.as_deref(), Some("claude"));
        assert_eq!(body.switch_active_thread, Some(true));
    }

    #[test]
    fn a_click_on_a_row_opens_the_activity_and_attach_adds_the_thread_to_the_launcher() {
        let mut state = live(vec![thread("t1", OrchTaskStatus::Running)]);
        state.apply_action(DockAction::Open("t1".into()).into());
        assert_eq!(state.inspector_task_id.as_deref(), Some("t1"));

        state.apply_action(DockAction::Attach("t1".into()).into());
        let context = &state.features.composer.extras[LAUNCHER_DRAFT].context;
        assert_eq!(context[0].ref_id, "t1");
    }

    #[test]
    fn opening_the_blocked_card_leaves_the_thread_in_blocked() {
        let mut held = thread("t1", OrchTaskStatus::Queued);
        held.blocked_by = vec![roger_protocol::OrchTaskBlocker {
            task_id: "otask_other".into(),
            ..Default::default()
        }];
        let mut state = live(vec![held]);
        state.apply_action(DockAction::Open("t1".into()).into());

        let threads = state.dock_threads();
        assert_eq!(threads.cards[0].kind, DeckCardKind::Blocked);
        assert_eq!(threads.selection.visible.blocked.len(), 1);
        assert_eq!(threads.card_index("t1"), None);
    }

    #[test]
    fn every_sub_thread_on_a_shared_card_opens_it() {
        let asking = |id: &str| {
            let mut task = thread(id, OrchTaskStatus::NeedsDecision);
            task.parent_task_id = Some("parent".into());
            task
        };
        let mut state = live(vec![
            thread("parent", OrchTaskStatus::Paused),
            asking("a"),
            asking("b"),
        ]);
        state.decisions = ["a", "b"]
            .map(|id| roger_protocol::OrchDecision {
                id: format!("d-{id}"),
                task_id: id.into(),
                kind: "decision".into(),
                status: "pending".into(),
                ..Default::default()
            })
            .into();

        let threads = state.dock_threads();
        assert_eq!(threads.card_index("a"), Some(0));
        assert_eq!(threads.card_index("b"), Some(0));
        state.apply_action(DockAction::Open("b".into()).into());
        assert_eq!(state.canvas_mode, CanvasMode::Cards);
        assert_eq!(state.inspector_task_id, None);
    }

    #[test]
    fn sections_subthreads_and_dismissed_threads_are_remembered() {
        let mut child = thread("t2", OrchTaskStatus::Running);
        child.parent_task_id = Some("t1".into());
        let mut state = live(vec![
            thread("t1", OrchTaskStatus::Running),
            child,
            thread("t3", OrchTaskStatus::Failed),
        ]);
        state.now_ms = 1_798_279_300_000;
        let threads = state.dock_threads();
        assert_eq!(threads.selection.visible.working.len(), 1);
        assert_eq!(threads.subthreads["t1"].len(), 1);
        assert_eq!(threads.recent_ended.len(), 1);

        state.apply_action(DockAction::ToggleSection("working".into()).into());
        assert!(state.is_section_collapsed("working"));
        state.apply_action(DockAction::ToggleSubthreads("t1".into()).into());
        assert_eq!(state.features.dock.folded, ["t1"]);
        state.apply_action(DockAction::DismissEnded("t3".into()).into());
        let threads = state.dock_threads();
        assert_eq!(
            (threads.recent_ended.len(), threads.ended_in_window),
            (0, 1)
        );
    }

    #[test]
    fn the_readout_watches_the_processes_only_while_it_is_open() {
        let mut state = live(Vec::new());
        let watch = |on| Some(BackendEffect::Native(NativeAction::WatchPerf(on)));
        let toggle = || UiAction::from(DockAction::TogglePerfReadout);
        assert_eq!(state.apply_action(toggle()), watch(true));
        assert_eq!(state.apply_action(toggle()), watch(false));
        assert!(state.native.perf_sample.is_none());
    }
}
