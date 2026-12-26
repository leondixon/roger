use super::deck_card::{DeckCardRef, DeckCardType};
use super::subthreads::is_waiting_on_subthreads;
use super::text::non_empty;
use super::thread_blocking::is_thread_blocked;
use super::time::parse_ms;
use roger_protocol::{AfterResolve, LoopMode, LoopPhase, LoopStopReason, OrchTask, OrchTaskStatus};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThreadHudGroup {
    Attention,
    Working,
    Queued,
    Blocked,
    Paused,
    Completed,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThreadStep {
    Plan,
    Decision,
    Approval,
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThreadStepTone {
    Plan,
    Warn,
    Danger,
    Accent,
}

impl ThreadStep {
    pub fn tone(self) -> ThreadStepTone {
        match self {
            Self::Plan => ThreadStepTone::Plan,
            Self::Decision => ThreadStepTone::Warn,
            Self::Approval => ThreadStepTone::Danger,
            Self::Review => ThreadStepTone::Accent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadDockSection {
    Plan,
    Decision,
    Approval,
    Review,
    Working,
    Queued,
    Blocked,
    Paused,
    Completed,
    Ended,
}

impl ThreadDockSection {
    pub const ORDER: [Self; 10] = [
        Self::Plan,
        Self::Decision,
        Self::Approval,
        Self::Review,
        Self::Working,
        Self::Queued,
        Self::Blocked,
        Self::Paused,
        Self::Completed,
        Self::Ended,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Plan => "Plan",
            Self::Decision => "Decision",
            Self::Approval => "Approval",
            Self::Review => "Review",
            Self::Working => "Working",
            Self::Queued => "Queued · Compute",
            Self::Blocked => "Blocked",
            Self::Paused => "Paused",
            Self::Completed => "Completed",
            Self::Ended => "Failed / Cancelled",
        }
    }

    pub fn step(self) -> Option<ThreadStep> {
        match self {
            Self::Plan => Some(ThreadStep::Plan),
            Self::Decision => Some(ThreadStep::Decision),
            Self::Approval => Some(ThreadStep::Approval),
            Self::Review => Some(ThreadStep::Review),
            _ => None,
        }
    }
}

/// Completed (and failed/cancelled) threads age out of the compact dock after 5 minutes.
pub const COMPLETED_THREAD_TTL_MS: i64 = 5 * 60 * 1000;
/// Compact total row budget for the bottom-right dock; completed threads yield first.
pub const DEFAULT_HUD_MAX_ROWS: usize = 7;
/// Ticker cadence so aged-out completed threads fade without a reload.
pub const HUD_TICK_INTERVAL_MS: i64 = 15_000;
/// How far back the dock's Failed / Cancelled view reaches.
pub const FAILED_THREADS_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadsHudGroups<'a> {
    pub attention: Vec<&'a OrchTask>,
    pub working: Vec<&'a OrchTask>,
    pub queued: Vec<&'a OrchTask>,
    pub blocked: Vec<&'a OrchTask>,
    pub paused: Vec<&'a OrchTask>,
    pub completed: Vec<&'a OrchTask>,
    pub ended: Vec<&'a OrchTask>,
}

impl<'a> ThreadsHudGroups<'a> {
    fn group_mut(&mut self, group: ThreadHudGroup) -> &mut Vec<&'a OrchTask> {
        match group {
            ThreadHudGroup::Attention => &mut self.attention,
            ThreadHudGroup::Working => &mut self.working,
            ThreadHudGroup::Queued => &mut self.queued,
            ThreadHudGroup::Blocked => &mut self.blocked,
            ThreadHudGroup::Paused => &mut self.paused,
            ThreadHudGroup::Completed => &mut self.completed,
            ThreadHudGroup::Ended => &mut self.ended,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThreadsHudOptions<'a> {
    pub now_ms: i64,
    /// Key of the card waiting in the deck, by task id.
    pub card_keys: Option<&'a HashMap<String, String>>,
    pub completed_ttl_ms: i64,
    /// Maximum total rows before completed/terminal threads yield.
    pub max_visible_rows: usize,
}

impl ThreadsHudOptions<'_> {
    pub fn at(now_ms: i64) -> Self {
        Self {
            now_ms,
            card_keys: None,
            completed_ttl_ms: COMPLETED_THREAD_TTL_MS,
            max_visible_rows: DEFAULT_HUD_MAX_ROWS,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadsHudSelection<'a> {
    /// Filtered groups shown in the compact bottom-right dock.
    pub visible: ThreadsHudGroups<'a>,
    /// Full groups shown when the user expands History.
    pub all: ThreadsHudGroups<'a>,
    pub visible_count: usize,
    pub active_count: usize,
    /// Terminal threads hidden by age or by the row budget.
    pub hidden_history: Vec<&'a OrchTask>,
    pub total_history_count: usize,
    /// Milliseconds until the earliest visible terminal thread ages out.
    pub next_expiry_ms: Option<i64>,
}

/// When the thread was last updated, or created when that is missing or invalid.
pub fn thread_timestamp_ms(task: &OrchTask) -> Option<i64> {
    parse_ms(&task.updated_at).or_else(|| parse_ms(&task.created_at))
}

fn is_merging_after_resolve(task: &OrchTask) -> bool {
    task.conflict_resolution
        .as_ref()
        .is_some_and(|resolution| resolution.mode == AfterResolve::Merge)
}

/// A merge that will happen without the user can still be called off until it starts.
pub fn can_cancel_merge(task: &OrchTask) -> bool {
    !task.merge_in_progress && (task.merge_queued || is_merging_after_resolve(task))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePill {
    pub label: &'static str,
    pub title: String,
}

pub fn describe_merge_pill(task: &OrchTask) -> Option<MergePill> {
    let base = non_empty(task.base_branch.as_deref()).unwrap_or("main");
    let (label, title) = if task.merge_in_progress {
        ("Merging…", format!("Merging into {base}…"))
    } else if task.status == OrchTaskStatus::Shipping {
        ("Shipping", format!("Waiting to merge into {base}…"))
    } else if is_merging_after_resolve(task) {
        (
            "Merges after",
            format!("Merges into {base} once the conflicts are resolved and the checks pass"),
        )
    } else if !task.merge_queued {
        return None;
    } else if task.status == OrchTaskStatus::Testing {
        (
            "Ships after testing",
            format!("Ships into {base} when testing finishes"),
        )
    } else {
        (
            "Merge queued",
            format!("Ships into {base} after this thread finishes and its final checks end"),
        )
    };
    Some(MergePill { label, title })
}

fn is_set(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|text| !text.is_empty())
}

pub fn is_compute_paused_task(task: &OrchTask) -> bool {
    task.status == OrchTaskStatus::Queued && is_set(&task.compute_paused_at)
}

/// `card_key` is the key of the card this thread has in the deck, if any.
pub fn classify_thread_group(task: &OrchTask, card_key: Option<&str>) -> ThreadHudGroup {
    // why: a stale decision or early review card must not pull a live thread out of Working.
    let has_card = card_key.is_some_and(|key| {
        !(task.status.is_live() && (key.starts_with("decision:") || key.starts_with("review:")))
    });
    if has_card {
        return ThreadHudGroup::Attention;
    }
    if is_thread_blocked(task) {
        return ThreadHudGroup::Blocked;
    }
    match task.status {
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => ThreadHudGroup::Attention,
        OrchTaskStatus::Queued if is_set(&task.queue_reason) || is_set(&task.compute_paused_at) => {
            ThreadHudGroup::Queued
        }
        status
            if status.is_live()
                || is_waiting_on_subthreads(task)
                || task.merge_queued
                || task.merge_in_progress =>
        {
            ThreadHudGroup::Working
        }
        OrchTaskStatus::ReadyToShip => ThreadHudGroup::Attention,
        OrchTaskStatus::Paused | OrchTaskStatus::Queued => ThreadHudGroup::Paused,
        OrchTaskStatus::Completed => ThreadHudGroup::Completed,
        _ => ThreadHudGroup::Ended,
    }
}

fn deck_card_step(kind: DeckCardType) -> Option<ThreadStep> {
    match kind {
        DeckCardType::Plan => Some(ThreadStep::Plan),
        DeckCardType::Decision => Some(ThreadStep::Decision),
        DeckCardType::Approval | DeckCardType::Permission => Some(ThreadStep::Approval),
        DeckCardType::Review | DeckCardType::Results => Some(ThreadStep::Review),
        _ => None,
    }
}

pub fn thread_steps_by_task_id<'a>(cards: &[DeckCardRef<'a>]) -> HashMap<&'a str, ThreadStep> {
    let mut steps = HashMap::new();
    for card in cards {
        if let Some(step) = deck_card_step(card.kind) {
            for task_id in card.task_ids() {
                steps.entry(task_id).or_insert(step);
            }
        }
    }
    steps
}

fn thread_step(task: &OrchTask, steps: &HashMap<&str, ThreadStep>) -> ThreadStep {
    match (steps.get(task.id.as_str()), task.status) {
        (Some(step), _) => *step,
        (None, OrchTaskStatus::NeedsDecision) => ThreadStep::Decision,
        (None, OrchTaskStatus::NeedsApproval) => ThreadStep::Approval,
        _ => ThreadStep::Review,
    }
}

/// Every dock section in display order, including the empty ones.
pub fn split_dock_sections<'a>(
    groups: &ThreadsHudGroups<'a>,
    steps: &HashMap<&str, ThreadStep>,
) -> [(ThreadDockSection, Vec<&'a OrchTask>); 10] {
    ThreadDockSection::ORDER.map(|section| {
        let tasks = match section {
            ThreadDockSection::Working => groups.working.clone(),
            ThreadDockSection::Queued => groups.queued.clone(),
            ThreadDockSection::Blocked => groups.blocked.clone(),
            ThreadDockSection::Paused => groups.paused.clone(),
            ThreadDockSection::Completed => groups.completed.clone(),
            ThreadDockSection::Ended => groups.ended.clone(),
            _ => groups
                .attention
                .iter()
                .copied()
                .filter(|task| section.step() == Some(thread_step(task, steps)))
                .collect(),
        };
        (section, tasks)
    })
}

/// Saved sections in display order. Unknown entries and unreadable text are left out.
pub fn parse_collapsed_thread_sections(raw: Option<&str>) -> Vec<ThreadDockSection> {
    let saved: Vec<serde_json::Value> = raw
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let saved: Vec<ThreadDockSection> = saved
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect();
    ThreadDockSection::ORDER
        .into_iter()
        .filter(|section| saved.contains(section))
        .collect()
}

/// Select which threads the compact HUD shows and which are only in History.
///
/// Active threads always stay visible. Completed and ended ones only appear while fresh and
/// while the row budget has room, newest first.
pub fn select_threads_hud_state<'a>(
    tasks: impl IntoIterator<Item = &'a OrchTask>,
    options: &ThreadsHudOptions,
) -> ThreadsHudSelection<'a> {
    let ttl_ms = options.completed_ttl_ms.max(0);
    let mut all = ThreadsHudGroups::default();
    for task in tasks {
        let card_key = options
            .card_keys
            .and_then(|keys| keys.get(&task.id))
            .map(String::as_str)
            .filter(|key| !key.is_empty());
        all.group_mut(classify_thread_group(task, card_key))
            .push(task);
    }
    for group in [&mut all.paused, &mut all.completed, &mut all.ended] {
        group.sort_by_cached_key(|task| Reverse(thread_timestamp_ms(task)));
    }

    let active_count = all.attention.len()
        + all.working.len()
        + all.queued.len()
        + all.blocked.len()
        + all.paused.len();
    let mut remaining_slots = options.max_visible_rows.saturating_sub(active_count);
    let mut visible = ThreadsHudGroups {
        attention: all.attention.clone(),
        working: all.working.clone(),
        queued: all.queued.clone(),
        blocked: all.blocked.clone(),
        paused: all.paused.clone(),
        ..Default::default()
    };

    let mut terminal: Vec<_> = all
        .completed
        .iter()
        .map(|task| (thread_timestamp_ms(task), ThreadHudGroup::Completed, *task))
        .chain(
            all.ended
                .iter()
                .map(|task| (thread_timestamp_ms(task), ThreadHudGroup::Ended, *task)),
        )
        .collect();
    terminal.sort_by_key(|(updated, ..)| Reverse(*updated));

    let mut hidden_history = Vec::new();
    let mut next_expiry_ms: Option<i64> = None;
    for (updated, group, task) in terminal {
        let time_left = updated
            .map(|updated| updated + ttl_ms - options.now_ms)
            .filter(|left| *left >= 0);
        match time_left {
            Some(left) if remaining_slots > 0 => {
                remaining_slots -= 1;
                visible.group_mut(group).push(task);
                next_expiry_ms = Some(next_expiry_ms.map_or(left, |next| next.min(left)));
            }
            _ => hidden_history.push(task),
        }
    }

    ThreadsHudSelection {
        visible_count: active_count + visible.completed.len() + visible.ended.len(),
        total_history_count: all.completed.len() + all.ended.len(),
        visible,
        all,
        active_count,
        hidden_history,
        next_expiry_ms,
    }
}

/// Threads for the Failed / Cancelled view, in the order given.
/// A thread updated after its dismissal (resumed, then failed again) is listed again.
pub fn select_recent_ended_threads<'a>(
    ended: &[&'a OrchTask],
    now_ms: i64,
    dismissed_at_ms: &HashMap<String, i64>,
) -> Vec<&'a OrchTask> {
    ended
        .iter()
        .copied()
        .filter(|task| {
            thread_timestamp_ms(task).is_some_and(|updated| {
                now_ms - updated <= FAILED_THREADS_WINDOW_MS
                    && dismissed_at_ms
                        .get(&task.id)
                        .is_none_or(|dismissed| updated > *dismissed)
            })
        })
        .collect()
}

pub fn format_thread_age(task: &OrchTask, now_ms: i64) -> String {
    let Some(updated) = thread_timestamp_ms(task) else {
        return String::new();
    };
    let seconds = (now_ms - updated).max(0) / 1000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    if seconds < 45 {
        "now".into()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else if hours < 24 {
        format!("{hours}h")
    } else {
        format!("{}d", hours / 24)
    }
}

pub const THREADS_DOCK_LAUNCHER_MAX_WIDTH: f32 = 680.0;
pub const THREADS_DOCK_EDGE_INSET: f32 = 16.0;
pub const THREADS_DOCK_LAUNCHER_GAP: f32 = 16.0;
pub const THREADS_DOCK_MAX_WIDTH: f32 = 264.0;
pub const THREADS_DOCK_EXPANDED_MAX_WIDTH: f32 = 308.0;
pub const THREADS_DOCK_MIN_SIDE_WIDTH: f32 = 264.0;
pub const THREADS_DOCK_EXPANDED_MIN_SIDE_WIDTH: f32 = 308.0;
pub const ORCH_STAGE_MIN_PADDING_X: f32 = 20.0;
pub const THREADS_DOCK_LIFTED_BOTTOM: f32 = 88.0;
/// why: clears the canvas toolbar, its legend and the second-row card strip.
pub const THREADS_DOCK_TOP_CLEARANCE: f32 = 80.0;
pub const THREADS_DOCK_MIN_HEIGHT_BESIDE_SLACK_PANEL: f32 = 380.0;

fn is_real_size(size: f32) -> bool {
    size.is_finite() && size > 0.0
}

/// Horizontal stage space a side dock needs, or the plain stage padding when there is none.
fn dock_clearance(dock_width: f32) -> f32 {
    if !is_real_size(dock_width) {
        return ORCH_STAGE_MIN_PADDING_X;
    }
    (dock_width.ceil() + THREADS_DOCK_EDGE_INSET + THREADS_DOCK_LAUNCHER_GAP)
        .max(ORCH_STAGE_MIN_PADDING_X)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardDeckStagePadding {
    pub left: f32,
    pub right: f32,
}

/// Stage padding that keeps deck cards clear of the open docks. A dock that is closed or drawn
/// over the stage has width 0. Cards stay centred while `card_max_width` fits between equal
/// paddings, and shift only as far as needed below that.
pub fn compute_card_deck_stage_padding(
    canvas_width: f32,
    right_dock_width: f32,
    left_dock_width: f32,
    card_max_width: f32,
) -> CardDeckStagePadding {
    if !is_real_size(canvas_width) {
        return CardDeckStagePadding {
            left: ORCH_STAGE_MIN_PADDING_X,
            right: ORCH_STAGE_MIN_PADDING_X,
        };
    }
    let mirror = |side: f32, other: f32| {
        side.max(other.min((canvas_width - card_max_width - other).floor()))
    };
    let left_clearance = dock_clearance(left_dock_width);
    let right = mirror(dock_clearance(right_dock_width), left_clearance);
    CardDeckStagePadding {
        left: mirror(left_clearance, right),
        right,
    }
}

/// True when a side pane fits beside the launcher: the same room that keeps Threads un-lifted.
pub fn has_side_pane_room(canvas_width: f32) -> bool {
    is_real_size(canvas_width)
        && !compute_threads_dock_layout(canvas_width).lift_dock_above_launcher
}

pub const SLACK_PANEL_WIDTH: f32 = 320.0;
pub const SLACK_PANEL_GAP: f32 = 12.0;
/// Clears the top bar.
pub const SLACK_PANEL_TOP: f32 = 52.0;
pub const SLACK_PANEL_MIN_HEIGHT: f32 = 280.0;
pub const SLACK_PILL_HEIGHT: f32 = 28.0;
pub const SLACK_PANEL_MIN_CANVAS_WIDTH: f32 = THREADS_DOCK_LAUNCHER_MAX_WIDTH
    + SLACK_PANEL_WIDTH
    + THREADS_DOCK_MAX_WIDTH
    + 2.0 * (THREADS_DOCK_EDGE_INSET + THREADS_DOCK_LAUNCHER_GAP);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlackPanelLayout {
    /// True when the panel sits beside the card; otherwise it opens as an overlay.
    pub inline: bool,
    /// Distance from the canvas bottom to the panel bottom.
    pub bottom: f32,
}

/// Place the Slack panel above the Threads dock. `dock_reach` and `launcher_reach` are the
/// distances from the canvas bottom to the top of the dock (or its pill) and of the launcher.
pub fn compute_slack_panel_layout(
    canvas_width: f32,
    canvas_height: f32,
    dock_reach: f32,
    launcher_reach: f32,
) -> SlackPanelLayout {
    let side_room = (canvas_width - THREADS_DOCK_LAUNCHER_MAX_WIDTH) / 2.0
        - THREADS_DOCK_EDGE_INSET
        - THREADS_DOCK_LAUNCHER_GAP;
    let launcher_reach = if side_room < SLACK_PANEL_WIDTH {
        launcher_reach
    } else {
        0.0
    };
    let bottom = dock_reach.max(launcher_reach).ceil() + SLACK_PANEL_GAP;
    SlackPanelLayout {
        inline: canvas_width >= SLACK_PANEL_MIN_CANVAS_WIDTH
            && canvas_height - SLACK_PANEL_TOP - bottom >= SLACK_PANEL_MIN_HEIGHT,
        bottom,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlackDockState {
    None,
    Pill,
    Panel,
}

/// why: the dock only gives up height for an open Slack panel while it stays a usable size itself.
pub fn compute_threads_dock_max_height(
    canvas_height: f32,
    lifted: bool,
    slack: SlackDockState,
) -> f32 {
    let bottom = if lifted {
        THREADS_DOCK_LIFTED_BOTTOM
    } else {
        THREADS_DOCK_EDGE_INSET
    };
    let available = (canvas_height - bottom - THREADS_DOCK_TOP_CLEARANCE)
        .floor()
        .max(0.0);
    let below = |slack_height: f32| {
        (canvas_height - SLACK_PANEL_TOP - slack_height - SLACK_PANEL_GAP - bottom).floor()
    };
    let below_panel = below(SLACK_PANEL_MIN_HEIGHT);
    let beside_slack = match slack {
        SlackDockState::None => return available,
        SlackDockState::Panel if below_panel >= THREADS_DOCK_MIN_HEIGHT_BESIDE_SLACK_PANEL => {
            below_panel
        }
        _ => below(SLACK_PILL_HEIGHT),
    };
    available.min(beside_slack).max(0.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockViewportLayout {
    /// True when the viewport is too narrow to keep the dock expanded by default.
    pub narrow: bool,
    /// True when the compact dock must sit above the centered launcher pill to avoid collision.
    pub lift_dock_above_launcher: bool,
    pub lift_expanded_dock_above_launcher: bool,
    /// True when even the collapsed status pill must sit above the launcher pill.
    pub lift_pill_above_launcher: bool,
    pub dock_width: f32,
    pub expanded_dock_width: f32,
}

/// Placement and width of the bottom-right dock, so it never overlaps the centered launcher pill.
pub fn compute_threads_dock_layout(canvas_width: f32) -> DockViewportLayout {
    if !is_real_size(canvas_width) {
        return DockViewportLayout {
            narrow: false,
            lift_dock_above_launcher: false,
            lift_expanded_dock_above_launcher: false,
            lift_pill_above_launcher: false,
            dock_width: THREADS_DOCK_MAX_WIDTH,
            expanded_dock_width: THREADS_DOCK_EXPANDED_MAX_WIDTH,
        };
    }
    let side_room = ((canvas_width - THREADS_DOCK_LAUNCHER_MAX_WIDTH) / 2.0).floor()
        - THREADS_DOCK_EDGE_INSET
        - THREADS_DOCK_LAUNCHER_GAP;
    let max_overlay_width = (canvas_width - THREADS_DOCK_EDGE_INSET * 2.0)
        .floor()
        .max(264.0);
    let lift_dock_above_launcher = side_room < THREADS_DOCK_MIN_SIDE_WIDTH;
    let lift_expanded_dock_above_launcher = side_room < THREADS_DOCK_EXPANDED_MIN_SIDE_WIDTH;
    let room = |lifted: bool| if lifted { max_overlay_width } else { side_room };
    DockViewportLayout {
        narrow: canvas_width < 940.0,
        lift_dock_above_launcher,
        lift_expanded_dock_above_launcher,
        lift_pill_above_launcher: canvas_width < 1104.0,
        dock_width: THREADS_DOCK_MAX_WIDTH.min(room(lift_dock_above_launcher)),
        expanded_dock_width: THREADS_DOCK_EXPANDED_MAX_WIDTH
            .min(room(lift_expanded_dock_above_launcher)),
    }
}

/// Toasts sit above the launcher pill unless an inspector or a shell modal covers it.
pub fn should_anchor_orchestrator_toast(
    inspector_modal_open: bool,
    shell_modal_open: bool,
) -> bool {
    !inspector_modal_open && !shell_modal_open
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopBadgeTone {
    Accent,
    Success,
    Warning,
    Danger,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopBadge {
    pub label: String,
    pub detail: String,
    pub tone: LoopBadgeTone,
    pub active: bool,
}

pub fn describe_task_loop_badge(task: &OrchTask) -> Option<LoopBadge> {
    let config = task
        .loop_config
        .as_ref()
        .filter(|config| config.mode != LoopMode::Off)?;
    let max = match config.max_iterations {
        0 => 5,
        max => max,
    };
    let state = task.loop_state.as_ref();
    let iter = state.map_or(1, |state| state.iteration.max(1));
    let count = format!("Loop {iter}/{max}");
    let phase = state.map(|state| state.phase);

    let (label, detail, tone) = match phase {
        Some(LoopPhase::Stopped) => match state.and_then(|state| state.stop_reason) {
            Some(LoopStopReason::Passed) => (
                format!("{count} · Passed"),
                format!("Loop passed on iteration {iter} of {max}"),
                LoopBadgeTone::Success,
            ),
            Some(LoopStopReason::MaxIterations) => (
                format!("{count} · Cap"),
                format!("Stopped at max iterations ({iter}/{max})"),
                LoopBadgeTone::Warning,
            ),
            Some(LoopStopReason::RepeatedFailure) => (
                format!("{count} · Repeat"),
                "Stopped after repeated identical failure".into(),
                LoopBadgeTone::Warning,
            ),
            Some(LoopStopReason::CheckTimeout) => (
                format!("{count} · Timeout"),
                "Verification command timed out".into(),
                LoopBadgeTone::Warning,
            ),
            Some(LoopStopReason::UserStopped) => (
                format!("{count} · Stopped"),
                "Loop stopped by user".into(),
                LoopBadgeTone::Neutral,
            ),
            Some(LoopStopReason::Cancelled) => (
                "Loop · Cancelled".into(),
                "Loop cancelled".into(),
                LoopBadgeTone::Neutral,
            ),
            Some(LoopStopReason::TurnError) => (
                "Loop · Error".into(),
                "Loop stopped on turn error".into(),
                LoopBadgeTone::Danger,
            ),
            _ => (
                format!("{count} · Stopped"),
                "Loop stopped".into(),
                LoopBadgeTone::Neutral,
            ),
        },
        Some(LoopPhase::Checking) => (
            format!("Check {iter}/{max}"),
            format!("Verifying iteration {iter} of {max}"),
            LoopBadgeTone::Accent,
        ),
        Some(LoopPhase::WaitingRetry) => (
            format!("Retry {iter}/{max}"),
            format!("Queued for iteration {iter} of {max}"),
            LoopBadgeTone::Warning,
        ),
        _ if state.is_some_and(|state| state.stop_after_current) => (
            format!("{count} · Stopping"),
            format!("Stopping after iteration {iter} of {max}"),
            LoopBadgeTone::Accent,
        ),
        _ => (
            count,
            format!("Loop iteration {iter} of {max}"),
            LoopBadgeTone::Accent,
        ),
    };
    Some(LoopBadge {
        label,
        detail,
        tone,
        active: phase != Some(LoopPhase::Stopped),
    })
}

#[cfg(test)]
mod tests {
    use super::super::assignments::thread_label;
    use super::super::testing::{ids, merge, task};
    use super::super::time::to_iso;
    use super::*;
    use serde_json::{json, Value};
    use ThreadHudGroup::*;

    fn now() -> i64 {
        parse_ms("2026-12-19T22:40:00.000Z").unwrap()
    }

    fn make(id: &str, status: &str, updated_offset_ms: i64, patch: Value) -> OrchTask {
        let at = to_iso(now() + updated_offset_ms);
        let mut value = json!({ "created_at": at, "updated_at": at });
        merge(&mut value, patch);
        task(id, status, value)
    }

    fn plain(id: &str, status: &str) -> OrchTask {
        make(id, status, 0, json!({}))
    }

    fn keys<V: Clone>(pairs: &[(&str, V)]) -> HashMap<String, V> {
        pairs
            .iter()
            .map(|(id, value)| (id.to_string(), value.clone()))
            .collect()
    }

    fn card_keys(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(id, key)| (id.to_string(), key.to_string()))
            .collect()
    }

    fn select(tasks: &[OrchTask]) -> ThreadsHudSelection<'_> {
        select_threads_hud_state(tasks, &ThreadsHudOptions::at(now()))
    }

    #[test]
    fn routes_cards_and_waiting_statuses_to_attention() {
        let completed = plain("t1", "completed");
        assert_eq!(
            classify_thread_group(&completed, Some("review:t1")),
            Attention
        );
        assert_eq!(classify_thread_group(&completed, Some("")), Attention);
        assert_eq!(
            classify_thread_group(&plain("t2", "needs_decision"), None),
            Attention
        );
        assert_eq!(
            classify_thread_group(&plain("t3", "needs_approval"), None),
            Attention
        );
    }

    #[test]
    fn routes_other_statuses_to_their_group() {
        let merging = |field: &str| make("m", "completed", 0, json!({ field: true }));
        for (task, group) in [
            (plain("r", "running"), Working),
            (plain("p", "paused"), Paused),
            (plain("q", "queued"), Paused),
            (merging("merge_queued"), Working),
            (merging("merge_in_progress"), Working),
            (plain("c", "completed"), Completed),
            (plain("f", "failed"), Ended),
            (plain("x", "cancelled"), Ended),
        ] {
            assert_eq!(classify_thread_group(&task, None), group);
        }
    }

    #[test]
    fn identifies_and_classifies_compute_paused_queued_tasks() {
        let at = "2026-12-24T10:00:00Z";
        let ram = "RAM 89% >= 85% cap";
        for (task, compute_paused, group) in [
            (
                make(
                    "cp1",
                    "queued",
                    0,
                    json!({ "compute_paused_at": at, "queue_reason": ram }),
                ),
                true,
                Queued,
            ),
            (
                make("cp2", "queued", 0, json!({ "compute_paused_at": at })),
                true,
                Queued,
            ),
            (
                make("cq", "queued", 0, json!({ "queue_reason": ram })),
                false,
                Queued,
            ),
            (plain("iq", "queued"), false, Paused),
            (
                make("mp", "paused", 0, json!({ "compute_paused_at": at })),
                false,
                Paused,
            ),
        ] {
            assert_eq!(is_compute_paused_task(&task), compute_paused, "{}", task.id);
            assert_eq!(classify_thread_group(&task, None), group, "{}", task.id);
        }
    }

    #[test]
    fn keeps_live_threads_in_working_unless_a_live_gate_blocks_them() {
        for (status, card, group) in [
            ("testing", None, Working),
            ("testing", Some("review:t"), Working),
            ("shipping", None, Working),
            ("testing", Some("permission:p1"), Attention),
            ("running", Some("decision:d1"), Working),
            ("running", Some("review:r"), Working),
            ("running", Some("permission:p1"), Attention),
            ("running", Some("approval:a1"), Attention),
            ("testing", Some("decision:d2"), Working),
            ("shipping", Some("decision:d3"), Working),
        ] {
            assert_eq!(
                classify_thread_group(&plain("t", status), card),
                group,
                "{status} {card:?}"
            );
        }
    }

    #[test]
    fn keeps_ready_to_ship_in_attention_and_never_in_history() {
        let old = -COMPLETED_THREAD_TTL_MS * 2;
        let ready = [make("r", "ready_to_ship", old, json!({}))];
        assert_eq!(classify_thread_group(&ready[0], None), Attention);
        assert_eq!(
            classify_thread_group(&ready[0], Some("review:r")),
            Attention
        );
        let queued = make("r", "ready_to_ship", old, json!({ "merge_queued": true }));
        assert_eq!(classify_thread_group(&queued, None), Working);

        let state = select_threads_hud_state(
            &ready,
            &ThreadsHudOptions {
                max_visible_rows: 0,
                ..ThreadsHudOptions::at(now())
            },
        );
        assert_eq!(ids(&state.visible.attention), ["r"]);
        assert_eq!(state.total_history_count, 0);
    }

    fn pill(status: &str, patch: Value) -> Option<&'static str> {
        describe_merge_pill(&make("m", status, 0, patch)).map(|pill| pill.label)
    }

    #[test]
    fn words_the_merge_pill_for_how_far_the_thread_has_got() {
        let queued = || json!({ "merge_queued": true });
        assert_eq!(pill("testing", json!({})), None);
        assert_eq!(pill("testing", queued()), Some("Ships after testing"));
        assert_eq!(pill("shipping", json!({})), Some("Shipping"));
        assert_eq!(pill("shipping", queued()), Some("Shipping"));
        assert_eq!(
            pill("shipping", json!({ "merge_in_progress": true })),
            Some("Merging…")
        );
        assert_eq!(pill("running", queued()), Some("Merge queued"));
        assert_eq!(pill("completed", json!({})), None);
        let onto_dev = make("m", "shipping", 0, json!({ "base_branch": " dev " }));
        assert_eq!(
            describe_merge_pill(&onto_dev).unwrap().title,
            "Waiting to merge into dev…"
        );
    }

    #[test]
    fn a_merge_after_resolving_conflicts_shows_and_can_be_called_off_until_it_starts() {
        let resolving = |mode: &str, merging: bool| {
            let resolution = json!({ "mode": mode, "base_branch": "main", "attempts": 1 });
            let patch = json!({ "conflict_resolution": resolution, "merge_in_progress": merging });
            make("m", "running", 0, patch)
        };
        let label = |task: &OrchTask| describe_merge_pill(task).map(|pill| pill.label);
        assert_eq!(label(&resolving("merge", false)), Some("Merges after"));
        assert_eq!(label(&resolving("review", false)), None);
        assert!(can_cancel_merge(&resolving("merge", false)));
        assert!(!can_cancel_merge(&resolving("review", false)));
        assert!(!can_cancel_merge(&resolving("merge", true)));
        assert!(can_cancel_merge(&make(
            "q",
            "running",
            0,
            json!({ "merge_queued": true })
        )));
    }

    fn waiting(outcome: Option<&str>) -> Value {
        json!({ "blocked_by": [{ "task_id": "mock", "title": "Mock", "outcome": outcome }] })
    }

    #[test]
    fn blocked_threads_wait_in_their_own_group_unless_a_card_still_needs_you() {
        for status in [
            "needs_decision",
            "running",
            "queued",
            "paused",
            "ready_to_ship",
        ] {
            let task = make("t", status, 0, waiting(None));
            assert_eq!(classify_thread_group(&task, None), Blocked, "{status}");
        }
        let approval = make("t", "needs_approval", 0, waiting(None));
        assert_eq!(
            classify_thread_group(&approval, Some("approval:t")),
            Attention
        );
    }

    #[test]
    fn blocked_threads_return_to_their_usual_group_once_every_blocker_has_ended() {
        let done = make("t", "needs_decision", 0, waiting(Some("merged")));
        assert_eq!(classify_thread_group(&done, None), Attention);
    }

    #[test]
    fn blocked_threads_stay_in_the_compact_dock() {
        let tasks = [make("t", "needs_decision", -900_000_000, waiting(None))];
        assert_eq!(ids(&select(&tasks).visible.blocked), ["t"]);
    }

    #[test]
    fn completed_threads_age_out_into_history_after_the_ttl() {
        let done = |id: &str, offset: i64| make(id, "completed", offset, json!({}));
        let tasks = [
            done("c-old", -30 * 60_000),
            done("c-expired", -(COMPLETED_THREAD_TTL_MS + 1)),
            done("c-fresh", -60_000),
            done("c-exact", -COMPLETED_THREAD_TTL_MS),
        ];
        let res = select(&tasks);
        assert_eq!(ids(&res.visible.completed), ["c-fresh", "c-exact"]);
        assert_eq!(ids(&res.hidden_history), ["c-expired", "c-old"]);
        assert_eq!(
            ids(&res.all.completed),
            ["c-fresh", "c-exact", "c-expired", "c-old"]
        );
        assert_eq!(res.next_expiry_ms, Some(0));
    }

    #[test]
    fn active_threads_always_take_priority_and_never_get_culled() {
        let tasks = [
            plain("a1", "needs_decision"),
            plain("a2", "needs_approval"),
            plain("a3", "completed"),
            plain("w1", "running"),
            plain("w2", "running"),
            plain("p1", "paused"),
            plain("q1", "queued"),
            plain("w4", "running"),
            make("c1", "completed", -10_000, json!({})),
            make("c2", "completed", -20_000, json!({})),
        ];
        let cards = card_keys(&[("a3", "review:a3")]);
        let res = select_threads_hud_state(
            &tasks,
            &ThreadsHudOptions {
                card_keys: Some(&cards),
                ..ThreadsHudOptions::at(now())
            },
        );
        assert_eq!(ids(&res.visible.attention), ["a1", "a2", "a3"]);
        assert_eq!(ids(&res.visible.working), ["w1", "w2", "w4"]);
        assert_eq!(ids(&res.visible.paused), ["p1", "q1"]);
        assert!(res.visible.completed.is_empty());
        assert_eq!((res.active_count, res.visible_count), (8, 8));
        assert_eq!(ids(&res.hidden_history), ["c1", "c2"]);
        assert_eq!(res.next_expiry_ms, None);
    }

    #[test]
    fn completed_threads_yield_newest_first_as_active_threads_use_the_row_budget() {
        let done = |id: &str, offset: i64| make(id, "completed", offset, json!({}));
        let tasks = [
            plain("a1", "needs_decision"),
            plain("w1", "running"),
            plain("w2", "running"),
            done("c1", -10_000),
            done("c2", -30_000),
            done("c3", -60_000),
            done("c4", -90_000),
            done("c5", -120_000),
        ];
        let res = select_threads_hud_state(
            &tasks,
            &ThreadsHudOptions {
                max_visible_rows: 6,
                ..ThreadsHudOptions::at(now())
            },
        );
        assert_eq!(ids(&res.visible.completed), ["c1", "c2", "c3"]);
        assert_eq!(ids(&res.hidden_history), ["c4", "c5"]);
        assert_eq!(res.visible_count, 6);
        assert_eq!(res.next_expiry_ms, Some(COMPLETED_THREAD_TTL_MS - 60_000));
    }

    #[test]
    fn completed_threads_drop_as_time_advances() {
        let tasks = [
            plain("w1", "running"),
            make("c1", "completed", -4 * 60_000, json!({})),
            make("c2", "completed", -2 * 60_000, json!({})),
        ];
        let after = |ms: i64| select_threads_hud_state(&tasks, &ThreadsHudOptions::at(now() + ms));

        let at_now = after(0);
        assert_eq!(ids(&at_now.visible.completed), ["c2", "c1"]);
        assert!(at_now.hidden_history.is_empty());

        let at_90s = after(90_000);
        assert_eq!(ids(&at_90s.visible.completed), ["c2"]);
        assert_eq!(ids(&at_90s.hidden_history), ["c1"]);

        let at_4m = after(4 * 60_000);
        assert!(at_4m.visible.completed.is_empty());
        assert_eq!(ids(&at_4m.visible.working), ["w1"]);
        assert_eq!(at_4m.hidden_history.len(), 2);
    }

    #[test]
    fn handles_clock_skew_and_sends_invalid_timestamps_to_history() {
        let broken = json!({ "updated_at": "not-a-date", "created_at": "" });
        let tasks = [
            make("future", "completed", 5_000, json!({})),
            make("broken", "completed", 0, broken),
        ];
        let res = select(&tasks);
        assert_eq!(ids(&res.visible.completed), ["future"]);
        assert_eq!(ids(&res.hidden_history), ["broken"]);
    }

    #[test]
    fn shares_recency_and_row_budget_with_failed_and_cancelled_threads() {
        let tasks = [
            plain("w1", "running"),
            make("f-recent", "failed", -15_000, json!({})),
            make("c-mid", "completed", -60_000, json!({})),
            make("c-older", "completed", -180_000, json!({})),
            make("x-expired", "cancelled", -10 * 60_000, json!({})),
        ];
        let res = select_threads_hud_state(
            &tasks,
            &ThreadsHudOptions {
                max_visible_rows: 3,
                ..ThreadsHudOptions::at(now())
            },
        );
        assert_eq!(ids(&res.visible.ended), ["f-recent"]);
        assert_eq!(ids(&res.visible.completed), ["c-mid"]);
        assert_eq!(ids(&res.hidden_history), ["c-older", "x-expired"]);
        assert_eq!(res.total_history_count, 4);
    }

    fn listed(
        tasks: &[OrchTask],
        dismissals: &[(&str, i64)],
        cards: &[(&str, &str)],
    ) -> Vec<String> {
        let cards = card_keys(cards);
        let options = ThreadsHudOptions {
            card_keys: Some(&cards),
            ..ThreadsHudOptions::at(now())
        };
        let all = select_threads_hud_state(tasks, &options).all;
        select_recent_ended_threads(&all.ended, now(), &keys(dismissals))
            .iter()
            .map(|task| task.id.clone())
            .collect()
    }

    #[test]
    fn recent_ended_threads_reach_back_exactly_seven_days() {
        assert_eq!(FAILED_THREADS_WINDOW_MS, 7 * 86_400_000);
        let tasks = [
            make(
                "expired",
                "failed",
                -(FAILED_THREADS_WINDOW_MS + 1),
                json!({}),
            ),
            make(
                "boundary",
                "cancelled",
                -FAILED_THREADS_WINDOW_MS,
                json!({}),
            ),
            make("done", "completed", -1_000, json!({})),
            plain("live", "running"),
        ];
        assert_eq!(listed(&tasks, &[], &[]), ["boundary"]);
    }

    #[test]
    fn recent_ended_threads_are_newest_first_across_both_statuses() {
        let tasks = [
            make("old", "failed", -3 * 86_400_000, json!({})),
            make("fresh", "failed", -10_000, json!({})),
            make("mid", "cancelled", -3_600_000, json!({})),
        ];
        assert_eq!(listed(&tasks, &[], &[]), ["fresh", "mid", "old"]);
    }

    #[test]
    fn recent_ended_threads_leave_out_cards_and_broken_timestamps() {
        let tasks = [plain("carded", "failed"), plain("plain", "failed")];
        assert_eq!(listed(&tasks, &[], &[("carded", "decision:d1")]), ["plain"]);
        let broken = json!({ "updated_at": "not-a-date", "created_at": "" });
        assert!(listed(&[make("broken", "failed", 0, broken)], &[], &[]).is_empty());
    }

    #[test]
    fn a_dismissed_thread_is_hidden_from_the_list_but_not_from_history() {
        let tasks = [
            make("a", "failed", -60_000, json!({})),
            make("b", "cancelled", -120_000, json!({})),
        ];
        assert_eq!(listed(&tasks, &[("a", now())], &[]), ["b"]);
        assert_eq!(listed(&tasks, &[("a", now() - 60_000)], &[]), ["b"]);
        assert_eq!(ids(&select(&tasks).all.ended), ["a", "b"]);
    }

    #[test]
    fn a_dismissed_thread_is_listed_again_once_it_fails_after_the_dismissal() {
        let tasks = [make("a", "failed", -10_000, json!({}))];
        assert_eq!(listed(&tasks, &[("a", now() - 60_000)], &[]), ["a"]);
    }

    #[test]
    fn formats_relative_thread_ages_concisely() {
        let age =
            |offset: i64| format_thread_age(&make("a", "completed", offset, json!({})), now());
        assert_eq!(age(-10_000), "now");
        assert_eq!(age(-3 * 60_000), "3m");
        assert_eq!(age(-2 * 3_600_000), "2h");
        assert_eq!(age(-3 * 86_400_000), "3d");
        assert_eq!(age(60_000), "now");
        let undated = make(
            "e",
            "completed",
            0,
            json!({ "updated_at": "", "created_at": "" }),
        );
        assert_eq!(format_thread_age(&undated, now()), "");
    }

    #[test]
    fn dock_height_follows_the_canvas_and_the_slack_panel() {
        use SlackDockState::{None, Panel, Pill};
        for (canvas, lifted, slack, expected) in [
            (900.0, false, None, 804.0),
            (1400.0, false, None, 1304.0),
            (900.0, true, None, 732.0),
            (420.0, false, None, 324.0),
            (420.0, true, None, 252.0),
            (80.0, true, None, 0.0),
            (900.0, false, Pill, 792.0),
            (900.0, false, Panel, 540.0),
            (400.0, false, Panel, 292.0),
            (80.0, true, Panel, 0.0),
        ] {
            let height = compute_threads_dock_max_height(canvas, lifted, slack);
            assert_eq!(height, expected, "{canvas} {lifted} {slack:?}");
        }
        assert_eq!(
            compute_threads_dock_max_height(700.0, false, Panel),
            compute_threads_dock_max_height(700.0, false, Pill)
        );
    }

    #[test]
    fn dock_layout_avoids_the_launcher_as_the_width_shrinks() {
        let layout = |narrow, dock, expanded, pill, expanded_width| DockViewportLayout {
            narrow,
            lift_dock_above_launcher: dock,
            lift_expanded_dock_above_launcher: expanded,
            lift_pill_above_launcher: pill,
            dock_width: 264.0,
            expanded_dock_width: expanded_width,
        };
        for (width, expected) in [
            (1920.0, layout(false, false, false, false, 308.0)),
            (1728.0, layout(false, false, false, false, 308.0)),
            (1440.0, layout(false, false, false, false, 308.0)),
            (1360.0, layout(false, false, false, false, 308.0)),
            (1320.0, layout(false, false, true, false, 308.0)),
            (1272.0, layout(false, false, true, false, 308.0)),
            (1180.0, layout(false, true, true, false, 308.0)),
            (1000.0, layout(false, true, true, true, 308.0)),
            (820.0, layout(true, true, true, true, 308.0)),
            (280.0, layout(true, true, true, true, 264.0)),
            (0.0, layout(false, false, false, false, 308.0)),
            (f32::NAN, layout(false, false, false, false, 308.0)),
        ] {
            assert_eq!(compute_threads_dock_layout(width), expected, "{width}");
        }
    }

    #[test]
    fn dock_never_collides_with_the_centered_launcher() {
        for width in (360..=2560).step_by(8).map(|width| width as f32) {
            let layout = compute_threads_dock_layout(width);
            let half_margin = (width - THREADS_DOCK_LAUNCHER_MAX_WIDTH) / 2.0;
            if !layout.lift_dock_above_launcher {
                assert!(layout.dock_width + 32.0 <= half_margin);
            }
            if !layout.lift_expanded_dock_above_launcher {
                assert!(layout.expanded_dock_width + 32.0 <= half_margin);
            }
        }
    }

    #[test]
    fn slack_panel_sits_above_the_dock_or_becomes_an_overlay() {
        let layout = |width, height| compute_slack_panel_layout(width, height, 150.0, 100.0);
        let beside = SlackPanelLayout {
            inline: true,
            bottom: 162.0,
        };
        assert_eq!(layout(1440.0, 850.0), beside);
        assert_eq!(layout(1328.0, 850.0), beside);
        assert!(!layout(1327.0, 850.0).inline);
        assert!(!layout(1440.0, 493.0).inline);
        assert!(layout(1440.0, 494.0).inline);
        assert!(!layout(0.0, 850.0).inline);

        let over_low_dock = |width| compute_slack_panel_layout(width, 850.0, 44.0, 100.0).bottom;
        assert_eq!(over_low_dock(1300.0), 112.0);
        assert_eq!(over_low_dock(1440.0), 56.0);
    }

    #[test]
    fn stage_padding_clears_the_docks() {
        for (canvas, right_dock, left_dock, left, right) in [
            (1440.0, 0.0, 0.0, 20.0, 20.0),
            (0.0, 264.0, 0.0, 20.0, 20.0),
            (1440.0, 264.0, 0.0, 296.0, 296.0),
            (1440.0, 308.0, 0.0, 340.0, 340.0),
            (1280.0, 264.0, 0.0, 296.0, 296.0),
            (1180.0, 264.0, 0.0, 204.0, 296.0),
            (940.0, 264.0, 0.0, 20.0, 296.0),
            (1440.0, 0.0, 264.0, 296.0, 296.0),
            (1272.0, 0.0, 264.0, 296.0, 296.0),
            (1272.0, 308.0, 264.0, 296.0, 340.0),
            (1440.0, 308.0, 264.0, 340.0, 340.0),
        ] {
            assert_eq!(
                compute_card_deck_stage_padding(canvas, right_dock, left_dock, 680.0),
                CardDeckStagePadding { left, right },
                "{canvas} {right_dock} {left_dock}"
            );
        }
        for width in [1272.0, 1440.0] {
            assert_eq!(
                compute_card_deck_stage_padding(width, 264.0, 264.0, 680.0),
                compute_card_deck_stage_padding(width, 264.0, 0.0, 680.0)
            );
        }
    }

    #[test]
    fn no_card_width_overlaps_an_open_dock() {
        for width in (940..=2560).step_by(8).map(|width| width as f32) {
            let layout = compute_threads_dock_layout(width);
            for dock_width in [layout.dock_width, layout.expanded_dock_width] {
                let pad = compute_card_deck_stage_padding(width, dock_width, 0.0, 680.0);
                let dock_left_edge = width - THREADS_DOCK_EDGE_INSET - dock_width;
                assert!(dock_left_edge - (width - pad.right) >= THREADS_DOCK_LAUNCHER_GAP);
                let readable = THREADS_DOCK_LAUNCHER_MAX_WIDTH
                    .min(width - ORCH_STAGE_MIN_PADDING_X - pad.right);
                assert!(width - pad.left - pad.right >= readable);
            }
        }
    }

    #[test]
    fn side_pane_room_matches_the_width_at_which_the_dock_stops_lifting() {
        assert!(has_side_pane_room(1272.0));
        assert!(!has_side_pane_room(1271.0));
        assert!(!has_side_pane_room(0.0));
        assert!(!has_side_pane_room(f32::NAN));
    }

    #[test]
    fn toasts_anchor_above_the_launcher_unless_a_modal_covers_it() {
        assert!(should_anchor_orchestrator_toast(false, false));
        assert!(!should_anchor_orchestrator_toast(true, false));
        assert!(!should_anchor_orchestrator_toast(false, true));
    }

    #[test]
    fn a_thread_takes_its_first_cards_step_and_blocked_cards_give_none() {
        let asked = ["s1".to_owned(), "s2".to_owned()];
        let card = |kind, task_id| DeckCardRef {
            key: "",
            kind,
            task_id: Some(task_id),
            ask_task_ids: &[],
        };
        let steps = thread_steps_by_task_id(&[
            card(DeckCardType::Blocked, "blocked"),
            card(DeckCardType::Plan, "plan"),
            card(DeckCardType::Review, "plan"),
            card(DeckCardType::Decision, "decision"),
            card(DeckCardType::Approval, "approval"),
            card(DeckCardType::Permission, "permission"),
            card(DeckCardType::Review, "review"),
            card(DeckCardType::Results, "results"),
            DeckCardRef {
                ask_task_ids: &asked,
                ..card(DeckCardType::Permission, "s1")
            },
            DeckCardRef {
                task_id: None,
                ..card(DeckCardType::Reply, "")
            },
        ]);
        let expected = HashMap::from([
            ("plan", ThreadStep::Plan),
            ("decision", ThreadStep::Decision),
            ("approval", ThreadStep::Approval),
            ("permission", ThreadStep::Approval),
            ("review", ThreadStep::Review),
            ("results", ThreadStep::Review),
            ("s1", ThreadStep::Approval),
            ("s2", ThreadStep::Approval),
        ]);
        assert_eq!(steps, expected);
    }

    fn section_ids(
        tasks: &[OrchTask],
        cards: &[(&str, &str)],
        steps: &[(&'static str, ThreadStep)],
    ) -> Vec<(&'static str, Vec<String>)> {
        let cards = card_keys(cards);
        let options = ThreadsHudOptions {
            card_keys: Some(&cards),
            ..ThreadsHudOptions::at(now())
        };
        let all = select_threads_hud_state(tasks, &options).all;
        split_dock_sections(&all, &steps.iter().copied().collect())
            .into_iter()
            .filter(|(_, tasks)| !tasks.is_empty())
            .map(|(section, tasks)| {
                let ids = tasks.iter().map(|task| task.id.clone()).collect();
                (section.label(), ids)
            })
            .collect()
    }

    fn row(label: &'static str, ids: &[&str]) -> (&'static str, Vec<String>) {
        (label, ids.iter().map(|id| id.to_string()).collect())
    }

    #[test]
    fn splits_attention_by_card_then_status_keeping_order_and_the_other_groups() {
        let tasks = [
            plain("carded", "completed"),
            plain("asks", "needs_decision"),
            plain("allows", "needs_approval"),
            plain("ready", "ready_to_ship"),
            plain("planned", "needs_decision"),
            plain("also-asks", "needs_decision"),
            plain("run", "running"),
        ];
        let sections = section_ids(
            &tasks,
            &[("carded", "review:carded"), ("planned", "decision:d")],
            &[
                ("carded", ThreadStep::Review),
                ("planned", ThreadStep::Plan),
            ],
        );
        assert_eq!(
            sections,
            [
                row("Plan", &["planned"]),
                row("Decision", &["asks", "also-asks"]),
                row("Approval", &["allows"]),
                row("Review", &["carded", "ready"]),
                row("Working", &["run"]),
            ]
        );
    }

    #[test]
    fn a_testing_thread_with_an_early_review_card_stays_under_working() {
        let sections = section_ids(
            &[plain("t", "testing")],
            &[("t", "review:t")],
            &[("t", ThreadStep::Review)],
        );
        assert_eq!(sections, [row("Working", &["t"])]);
    }

    #[test]
    fn a_running_thread_stays_in_working_beside_a_stale_plan_or_decision() {
        let tasks = [
            plain("split_plan", "running"),
            plain("split_dec", "running"),
            plain("real_plan", "needs_decision"),
        ];
        let sections = section_ids(
            &tasks,
            &[
                ("split_plan", "decision:d_stale_plan"),
                ("split_dec", "decision:d_stale_dec"),
                ("real_plan", "decision:d_real_plan"),
            ],
            &[
                ("split_plan", ThreadStep::Plan),
                ("split_dec", ThreadStep::Decision),
                ("real_plan", ThreadStep::Plan),
            ],
        );
        assert_eq!(
            sections,
            [
                row("Plan", &["real_plan"]),
                row("Working", &["split_plan", "split_dec"])
            ]
        );
    }

    #[test]
    fn dock_rows_are_labelled_by_ticket_id_and_follow_the_project_prefix() {
        let labelled = |patch: Value, prefixes: &[(&str, &str)]| {
            thread_label(&task("t", "running", patch), &card_keys(prefixes))
        };
        let linear = json!({ "title": "Plan CA-964: Tighten TLS", "work_key": "CA-964", "ticket_number": 158 });
        assert_eq!(labelled(linear, &[]), "CA-964: Tighten TLS");
        let internal = json!({ "title": "Pick a font", "ticket_number": 4 });
        assert_eq!(labelled(internal, &[]), "R-4: Pick a font");
        let prefixed =
            json!({ "title": "AOES-12: Update charts", "project_id": "p", "ticket_number": 12 });
        assert_eq!(
            labelled(prefixed.clone(), &[("p", "AOES")]),
            "AOES-12: Update charts"
        );
        assert_eq!(
            labelled(prefixed, &[("p", "STATS")]),
            "STATS-12: AOES-12: Update charts"
        );
    }

    #[test]
    fn only_step_sections_have_a_tone() {
        let tones: Vec<_> = ThreadDockSection::ORDER
            .into_iter()
            .filter_map(ThreadDockSection::step)
            .map(ThreadStep::tone)
            .collect();
        use ThreadStepTone::*;
        assert_eq!(tones, [Plan, Warn, Danger, Accent]);
    }

    #[test]
    fn collapsed_sections_survive_missing_or_corrupt_storage() {
        use ThreadDockSection::{Plan, Working};
        assert!(parse_collapsed_thread_sections(None).is_empty());
        assert!(parse_collapsed_thread_sections(Some("{nope")).is_empty());
        assert!(parse_collapsed_thread_sections(Some(r#"{"plan":true}"#)).is_empty());
        let saved = parse_collapsed_thread_sections(Some(r#"["working","nope",3,"plan"]"#));
        assert_eq!(saved, [Plan, Working]);
        assert_eq!(
            serde_json::to_string(&saved).unwrap(),
            r#"["plan","working"]"#
        );
    }

    #[test]
    fn describes_the_loop_badge_for_each_phase() {
        let badge = |config: Value, state: Value| {
            let looping = make(
                "l",
                "running",
                0,
                json!({ "loop_config": config, "loop_state": state }),
            );
            describe_task_loop_badge(&looping).map(|badge| (badge.label, badge.tone, badge.active))
        };
        let config = || json!({ "mode": "shell_check", "max_iterations": 3 });
        let shown = |label: &str, tone, active| Some((label.to_owned(), tone, active));
        assert_eq!(badge(Value::Null, Value::Null), None);
        assert_eq!(badge(json!({ "mode": "off" }), Value::Null), None);
        assert_eq!(
            badge(json!({ "mode": "self_check" }), Value::Null),
            shown("Loop 1/5", LoopBadgeTone::Accent, true)
        );
        for (state, label, tone, active) in [
            (
                json!({ "iteration": 2, "phase": "running" }),
                "Loop 2/3",
                LoopBadgeTone::Accent,
                true,
            ),
            (
                json!({ "iteration": 2, "phase": "running", "stop_after_current": true }),
                "Loop 2/3 · Stopping",
                LoopBadgeTone::Accent,
                true,
            ),
            (
                json!({ "iteration": 2, "phase": "checking" }),
                "Check 2/3",
                LoopBadgeTone::Accent,
                true,
            ),
            (
                json!({ "iteration": 2, "phase": "waiting_retry" }),
                "Retry 2/3",
                LoopBadgeTone::Warning,
                true,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped", "stop_reason": "passed" }),
                "Loop 2/3 · Passed",
                LoopBadgeTone::Success,
                false,
            ),
            (
                json!({ "iteration": 3, "phase": "stopped", "stop_reason": "max_iterations" }),
                "Loop 3/3 · Cap",
                LoopBadgeTone::Warning,
                false,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped", "stop_reason": "repeated_failure" }),
                "Loop 2/3 · Repeat",
                LoopBadgeTone::Warning,
                false,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped", "stop_reason": "check_timeout" }),
                "Loop 2/3 · Timeout",
                LoopBadgeTone::Warning,
                false,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped", "stop_reason": "user_stopped" }),
                "Loop 2/3 · Stopped",
                LoopBadgeTone::Neutral,
                false,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped", "stop_reason": "cancelled" }),
                "Loop · Cancelled",
                LoopBadgeTone::Neutral,
                false,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped", "stop_reason": "turn_error" }),
                "Loop · Error",
                LoopBadgeTone::Danger,
                false,
            ),
            (
                json!({ "iteration": 2, "phase": "stopped" }),
                "Loop 2/3 · Stopped",
                LoopBadgeTone::Neutral,
                false,
            ),
        ] {
            assert_eq!(badge(config(), state), shown(label, tone, active));
        }
    }
}
