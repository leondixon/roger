use super::composer::{composer_field, LAUNCHER_DRAFT};
use super::toggle;
use crate::responses::waiting_notice;
use crate::logic::integrations::models::{build_unified_model_families, format_task_model_label};
use crate::logic::integrations::provider_usage::{
    build_visible_provider_usage, ProviderUsageSummary, UsageSource,
};
use crate::logic::threads::assignments::{secondary_ticket_id, thread_label, TicketPrefixes};
use crate::logic::threads::crew::{resolve_crew_identities, CrewIdentities};
use crate::logic::threads::live_status::{describe_live_status, LiveStatus};
use crate::logic::threads::subthreads::format_run_duration;
use crate::logic::threads::routing_feedback::{
    can_switch_thread_model, default_switch_active_thread, infer_task_routing_tier,
    pick_default_expected_tier,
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
use crate::{AppState, BackendEffect, DeckCard, DeckCardKind, OpenedCard};
use roger_core::{
    CanvasMode, ComposerAction, DockAction, PerfDisplayStyle, PerfSample,
    ThreadsDockView, UiAction, UiCommand,
};
use roger_protocol::{
    lookup_work_type, ApiCommand, BlockTaskBody, ComputeSnapshot, CreateOrchRoutingFeedbackRequest,
    OrchTask, OrchTaskBlocker, OrchTaskStatus, RoutingSlot, SettingsCommand, TaskCommand,
    TaskReply, WorkTypeIndexOverrides, WorkerCommand,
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
    #[serde(default)]
    pub expected_work_type: Option<String>,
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
    SwitchModel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelDraft {
    pub task_id: String,
    pub choice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelMenuTarget {
    pub menu_id: String,
    pub anchor_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DockState {
    pub menu_task: Option<String>,
    pub confirm_remove: Option<String>,
    pub block_picker: Option<BlockPicker>,
    pub flag: Option<FlagDraft>,
    pub model_draft: Option<ModelDraft>,
    pub model_menu: Option<ModelMenuTarget>,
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

const QUIET_LABEL_AFTER_MS: i64 = 10_000;

impl DockThreads<'_> {
    pub fn card_index(&self, task_id: &str) -> Option<usize> {
        self.cards.iter().position(|card| {
            // why: opening the blocked card must not move the thread out of Blocked.
            !matches!(
                card.kind,
                DeckCardKind::Blocked | DeckCardKind::Failed | DeckCardKind::Thread
            ) && card.task_ids().any(|id| id == task_id)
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
                | DeckCardKind::Thread
                | DeckCardKind::Chat
                | DeckCardKind::Reply
                | DeckCardKind::McpSetup
                | DeckCardKind::WorkerPair
                | DeckCardKind::WorkspaceRepo
                | DeckCardKind::MachineRun
                | DeckCardKind::Terminal
                | DeckCardKind::VaultSecret => continue,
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

fn fits_paused_card(task: &OrchTask) -> bool {
    can_resume(task, false) && !is_thread_blocked(task)
}

impl AppState {
    pub fn paused_card_task(&self) -> Option<&OrchTask> {
        let task = self.task_by_id(self.paused_card_task_id.as_deref()?)?;
        fits_paused_card(task).then_some(task)
    }

    pub(crate) fn opens_paused_card(&self, task_id: &str) -> bool {
        self.task_by_id(task_id).is_some_and(fits_paused_card)
            && !self
                .deck_cards()
                .iter()
                .any(|card| card.task_ids().any(|id| id == task_id))
    }

    pub(crate) fn close_stale_paused_card(&mut self, task: &OrchTask) {
        if self.paused_card_task_id.as_deref() == Some(task.id.as_str()) && !fits_paused_card(task)
        {
            self.paused_card_task_id = None;
        }
    }

    fn send_from_card(&mut self, task_id: &str) -> Option<BackendEffect> {
        let field = composer_field(task_id);
        let text = self.field_text(&field).trim().to_string();
        let sent = |state: &Self| state.task_notes.get(task_id).map_or(0, Vec::len);
        let before = sent(self);
        let effect = self.send_to_thread(task_id, text, "Follow-up");
        if sent(self) > before {
            self.features.shell.fields.remove(&field);
        }
        effect
    }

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
            DockAction::ClosePaused => self.paused_card_task_id = None,
            DockAction::SendFromCard(task_id) => return self.send_from_card(&task_id),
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
            DockAction::SetFlagWorkType(work_type) => {
                let normalized = work_type
                    .map(|w| w.trim().to_string())
                    .filter(|w| !w.is_empty());
                let matched_slot = normalized.as_deref().and_then(|slug| {
                    let default_overrides = WorkTypeIndexOverrides::default();
                    let overrides = self
                        .settings
                        .as_ref()
                        .map_or(&default_overrides, |s| &s.work_type_index_overrides);
                    lookup_work_type(slug, overrides).map(|entry| entry.slot)
                });
                if let Some(flag) = &mut self.features.dock.flag {
                    flag.expected_work_type = normalized;
                    if let Some(slot) = matched_slot {
                        flag.tier = slot.as_str().to_string();
                        flag.specific.clear();
                    }
                }
                return Some(BackendEffect::Ui(UiCommand::ClosePopover {
                    id: "dock-flag-work-types".to_string(),
                }));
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
            DockAction::ModelMenu(task_id) => return Some(self.open_model_menu(task_id)),
            DockAction::CardModelMenu {
                task_id,
                menu_id,
                anchor_id,
            } => return Some(self.open_model_menu_at(task_id, menu_id, anchor_id)),
            DockAction::ModelMenuBack => return Some(self.model_menu_back()),
            DockAction::PickModel { task_id, choice } => {
                return Some(self.pick_model(task_id, choice));
            }
            DockAction::ApplyModel {
                when,
                continue_last,
            } => return self.apply_model(when, continue_last),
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
        self.open_thread_card(task_id)
    }

    pub fn opened_card_shown(&self) -> bool {
        let Some(opened) = &self.opened_card else {
            return false;
        };
        self.canvas_mode == CanvasMode::Cards
            && self
                .deck_cards()
                .get(self.selected_deck_index)
                .is_some_and(|card| card.task_ids().any(|id| id == opened.task_id))
    }

    pub(crate) fn close_opened_card(&mut self) -> Option<BackendEffect> {
        let opened = self.opened_card.take()?;
        if self.thread_card_task_id.as_deref() == Some(opened.task_id.as_str()) {
            self.thread_card_task_id = None;
        }
        if self.blocked_card_task_id.as_deref() == Some(opened.task_id.as_str()) {
            self.blocked_card_task_id = None;
        }
        self.plan_step = 0;
        self.close_card_menus();
        let cards = self.deck_cards();
        if let Some(index) = cards
            .iter()
            .position(|card| Some(&card.id) == opened.from_card.as_ref())
        {
            self.selected_deck_index = index;
        }
        self.keep_viewed_card();
        self.sync_task_to_selected_deck();
        if opened.from_canvas == self.canvas_mode {
            return None;
        }
        self.apply_action_inner(UiAction::SetCanvasMode(opened.from_canvas))
    }

    pub(crate) fn drop_left_thread_card(&mut self) {
        let Some(task_id) = self.thread_card_task_id.clone() else {
            return;
        };
        self.keep_viewed_card();
        let Some(viewed) = self.selected_deck_card() else {
            return;
        };
        if viewed.task_ids().any(|id| id == task_id) {
            return;
        }
        self.thread_card_task_id = None;
        if self
            .opened_card
            .as_ref()
            .is_some_and(|opened| opened.task_id == task_id)
        {
            self.opened_card = None;
        }
        if let Some(index) = self
            .deck_cards()
            .iter()
            .position(|card| card.id == viewed.id)
        {
            self.selected_deck_index = index;
        }
        self.keep_viewed_card();
    }

    fn remember_opened_card(&mut self, task_id: &str) {
        let (from_canvas, from_card) = match self.opened_card.take() {
            Some(opened) => (opened.from_canvas, opened.from_card),
            None => (
                self.canvas_mode,
                self.deck_cards()
                    .get(self.selected_deck_index)
                    .map(|card| card.id.clone()),
            ),
        };
        self.opened_card = Some(OpenedCard {
            task_id: task_id.to_string(),
            from_canvas,
            from_card,
        });
    }

    pub(crate) fn open_thread_card(&mut self, task_id: String) -> Option<BackendEffect> {
        self.paused_card_task_id = None;
        if self.thread_card_task_id.as_deref() == Some(task_id.as_str())
            && self.task_by_id(&task_id).is_some_and(fits_paused_card)
        {
            self.thread_card_task_id = None;
        }
        let task = self.task_by_id(&task_id)?;
        let blocked = is_thread_blocked(task);
        self.features.inspector.steps_open = None;
        self.inspector_switcher_open = false;
        self.slack_panel_open = false;
        self.linear_pane_open = false;
        self.perf_popover_open = false;
        self.repos_popover_open = false;
        self.repo_popover_open = false;
        self.action_in_repo_menu_open = false;
        self.audit_target_repo_menu_open = false;
        self.settings_open = false;
        if self.inspector_open() {
            self.apply_action_inner(UiAction::CloseInspector);
        }
        if self.opens_paused_card(&task_id) {
            self.paused_card_task_id = Some(task_id);
            return None;
        }
        self.bring_cards_forward();
        self.remember_opened_card(&task_id);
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
        self.thread_card_task_id = Some(task_id.clone());
        self.apply_action_inner(UiAction::SetCanvasMode(CanvasMode::Cards));
        if let Some(index) = self
            .deck_cards()
            .iter()
            .position(|card| card.task_ids().any(|id| id == task_id))
        {
            return self.apply_action_inner(UiAction::SelectDeckIndex(index));
        }
        None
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
            self.clamp_deck_selection();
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
            tier: pick_default_expected_tier(actual).as_str().to_string(),
            expected_work_type: task
                .work_type
                .as_deref()
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(str::to_string),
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
        self.routing_tier_of(task).map(RoutingSlot::as_str) != Some(flag.tier.as_str())
    }

    pub fn flag_has_changes(&self) -> bool {
        let Some(flag) = &self.features.dock.flag else {
            return false;
        };
        let Some(task) = self.task_by_id(&flag.task_id) else {
            return false;
        };
        let current_wt = task
            .work_type
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty());
        let expected_wt = flag
            .expected_work_type
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty());
        self.flag_changes_model() || current_wt != expected_wt
    }

    pub fn is_model_flagged(&self, task_id: &str) -> bool {
        let feedback = &self.features.settings.routing_feedback;
        feedback
            .iter()
            .any(|item| item.task_id.as_deref() == Some(task_id))
    }

    pub fn routing_tier_of(&self, task: &OrchTask) -> Option<RoutingSlot> {
        let settings = self.settings.clone().unwrap_or_default();
        infer_task_routing_tier(task, &settings)
    }

    fn submit_flag(&mut self) -> Option<BackendEffect> {
        if !self.flag_has_changes() {
            return None;
        }
        let flag = self.features.dock.flag.clone()?;
        let model_changed = self.flag_changes_model();
        let can_switch = self
            .task_by_id(&flag.task_id)
            .is_some_and(|task| can_switch_thread_model(task.status));
        let specific = flag.specific.split_once("::");
        let expected_slot = specific
            .is_none()
            .then(|| RoutingSlot::parse_legacy_tier(&flag.tier))
            .flatten();
        let body = CreateOrchRoutingFeedbackRequest {
            expected_slot,
            expected_work_type: flag.expected_work_type.clone(),
            expected_model: specific.map(|(_, model)| model.to_string()),
            expected_agent_id: specific.map(|(agent, _)| agent.to_string()),
            reason: Some(self.field_text(DOCK_FLAG_REASON).trim().to_string()),
            switch_active_thread: Some(can_switch && model_changed && flag.switch_now),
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
        let settings = &self.features.settings;
        let families = build_unified_model_families(
            settings.models.as_ref(),
            &self.agents,
            settings.integrations.as_ref(),
        );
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
            TaskCommand::SwitchModel { task_id, .. } => (task_id, |a| *a == Awaited::SwitchModel),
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
        if let TaskReply::SwitchModel(reply) = reply {
            self.announce_model_switch(task_id, reply);
            return;
        }
        if let Some(notice) = self.still_waiting(task_id, reply) {
            self.set_info_toast(notice);
            return;
        }
        if matches!(awaited, Awaited::StartNow { .. }) {
            self.enqueue(WorkerCommand::Compute {});
        }
        self.announce_thread_action(task_id, awaited);
    }

    fn still_waiting(&self, task_id: &str, reply: &TaskReply) -> Option<String> {
        let title = self.task_by_id(task_id).map(|task| task.title.as_str());
        let title = title.unwrap_or_default();
        match reply {
            TaskReply::Cancel(task) if task.status != OrchTaskStatus::Cancelled => {
                let activity = task.current_activity.as_deref()?;
                Some(format!("“{title}”: {activity}"))
            }
            TaskReply::CancelMerge(reply) => reply
                .waiting_for
                .as_deref()
                .map(|machine| waiting_notice(machine, "cancel the merge for", title)),
            TaskReply::Delete(reply) => reply
                .waiting_for
                .as_deref()
                .map(|machine| waiting_notice(machine, "delete", title)),
            _ => None,
        }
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
            Awaited::SwitchModel => {}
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
        for card in cards.iter().filter(|c| {
            !matches!(
                c.kind,
                DeckCardKind::Blocked | DeckCardKind::Failed | DeckCardKind::Thread
            )
        }) {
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

    pub fn live_status(&self, task: &OrchTask) -> Option<LiveStatus> {
        describe_live_status(task, self.live_activity_of(task))
    }

    pub fn live_quiet_label(&self, task: &OrchTask) -> Option<String> {
        self.quiet_label_at(task, self.now_ms)
    }

    fn quiet_label_at(&self, task: &OrchTask, now_ms: i64) -> Option<String> {
        let runs_a_turn = matches!(
            task.status,
            OrchTaskStatus::Running | OrchTaskStatus::Testing
        );
        if !runs_a_turn || task.merge_in_progress || !self.live_status(task)?.working {
            return None;
        }
        let quiet_ms = now_ms - self.live_activity_at.get(&task.id)?;
        if quiet_ms < QUIET_LABEL_AFTER_MS {
            return None;
        }
        format_run_duration(quiet_ms).map(|duration| format!("{duration} since last update"))
    }

    pub(crate) fn refresh_quiet_labels(&self, previous_now_ms: i64) -> bool {
        self.tasks.iter().any(|task| {
            self.quiet_label_at(task, previous_now_ms) != self.quiet_label_at(task, self.now_ms)
        })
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

    pub fn safeguard_block_tooltip(&self, task: &OrchTask) -> Option<String> {
        let block = task.safeguard_block.as_ref()?;
        let provider = self.provider_name(&block.agent_id);
        let provider = provider.trim();
        let models = self.features.settings.models.as_ref();
        let model = crate::logic::integrations::models::format_task_model_label(&block.model, models);
        let model = model.trim();
        let source = match (provider.is_empty(), model.is_empty()) {
            (false, false) => {
                if model
                    .to_ascii_lowercase()
                    .contains(&provider.to_ascii_lowercase())
                {
                    model.to_string()
                } else {
                    format!("{provider} · {model}")
                }
            }
            (false, true) => provider.to_string(),
            (true, false) => model.to_string(),
            (true, true) => String::new(),
        };
        let mut tip = if source.is_empty() {
            "Blocked by safeguards".to_string()
        } else {
            format!("Blocked by safeguards ({source})")
        };
        let reason = block.reason.trim();
        if !reason.is_empty() {
            tip.push('\n');
            tip.push_str(reason);
        }
        Some(tip)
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
        } else if task.is_safeguard_blocked() && task.status == OrchTaskStatus::NeedsDecision {
            self.safeguard_block_tooltip(task)
                .unwrap_or_else(|| "Blocked by safeguards".to_string())
        } else if let Some(pill) = describe_merge_pill(task) {
            pill.title
        } else if has_card {
            "Click to open card".to_string()
        } else if let Some(activity) =
            activity.filter(|_| task.status.is_live() || task.status == OrchTaskStatus::ReadyToShip)
        {
            match self.live_quiet_label(task) {
                Some(quiet) => format!("{activity} · {quiet}"),
                None => activity.to_string(),
            }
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
            "Click to open card".to_string()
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
