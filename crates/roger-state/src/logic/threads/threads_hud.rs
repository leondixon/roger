use super::deck_card::{DeckCardRef, DeckCardType};
use super::subthreads::is_waiting_on_subthreads;
use super::text::non_empty;
use super::thread_blocking::is_thread_blocked;
use super::time::parse_ms;
use roger_protocol::{AfterResolve, LoopMode, LoopPhase, LoopStopReason, MergeCheckState, OrchTask, OrchTaskStatus};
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

pub const COMPLETED_THREAD_TTL_MS: i64 = 5 * 60 * 1000;
pub const DEFAULT_HUD_MAX_ROWS: usize = 7;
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
    pub card_keys: Option<&'a HashMap<String, String>>,
    pub completed_ttl_ms: i64,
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
    pub visible: ThreadsHudGroups<'a>,
    pub all: ThreadsHudGroups<'a>,
    pub visible_count: usize,
    pub active_count: usize,
    pub hidden_history: Vec<&'a OrchTask>,
    pub total_history_count: usize,
    pub next_expiry_ms: Option<i64>,
}

pub fn thread_timestamp_ms(task: &OrchTask) -> Option<i64> {
    parse_ms(&task.updated_at).or_else(|| parse_ms(&task.created_at))
}

fn is_merging_after_resolve(task: &OrchTask) -> bool {
    task.conflict_resolution
        .as_ref()
        .is_some_and(|resolution| resolution.mode == AfterResolve::Merge)
}

/// why: a merge that will happen without the user can still be called off until it starts.
pub fn can_cancel_merge(task: &OrchTask) -> bool {
    !task.merge_in_progress && (task.merge_queued || is_merging_after_resolve(task))
}

pub fn testing_before_merge(task: &OrchTask) -> Option<String> {
    if !task.merge_queued || task.merge_in_progress {
        return None;
    }
    let check = task.merge_check.as_ref();
    let check = check.filter(|check| check.state == MergeCheckState::Running)?;
    if let Some(reason) = non_empty(check.reason.as_deref()) {
        return Some(reason.to_owned());
    }
    let base = non_empty(task.base_branch.as_deref()).unwrap_or("main");
    Some(match check.crates.len() {
        0 => format!("Preparing tests before merging into {base}"),
        1 => format!("Testing 1 crate before merging into {base}"),
        count => format!("Testing {count} crates before merging into {base}"),
    })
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
    } else if let Some(testing) = testing_before_merge(task) {
        ("Testing", testing)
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

pub fn classify_thread_group(task: &OrchTask, card_key: Option<&str>) -> ThreadHudGroup {
    // why: a stale decision or early review card must not pull a live thread out of Working.
    let has_card = card_key.is_some_and(|key| {
        !(task.status.is_live() && (key.starts_with("decision:") || key.starts_with("review:")))
            && !(task.machine_run.is_some() && is_waiting_on_subthreads(task))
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
    all.paused
        .sort_by_cached_key(|task| Reverse(thread_timestamp_ms(task)));
    let mut completed_ts: Vec<(Option<i64>, &OrchTask)> = all
        .completed
        .iter()
        .map(|task| (thread_timestamp_ms(task), *task))
        .collect();
    completed_ts.sort_by_key(|(ts, _)| Reverse(*ts));
    all.completed = completed_ts.iter().map(|(_, task)| *task).collect();
    let mut ended_ts: Vec<(Option<i64>, &OrchTask)> = all
        .ended
        .iter()
        .map(|task| (thread_timestamp_ms(task), *task))
        .collect();
    ended_ts.sort_by_key(|(ts, _)| Reverse(*ts));
    all.ended = ended_ts.iter().map(|(_, task)| *task).collect();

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

    let mut terminal: Vec<_> = completed_ts
        .into_iter()
        .map(|(ts, task)| (ts, ThreadHudGroup::Completed, task))
        .chain(
            ended_ts
                .into_iter()
                .map(|(ts, task)| (ts, ThreadHudGroup::Ended, task)),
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

/// why: a thread resumed and failed again after its dismissal has to be listed again.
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

/// why: the same room that keeps Threads un-lifted.
pub fn has_side_pane_room(canvas_width: f32) -> bool {
    is_real_size(canvas_width)
        && !compute_threads_dock_layout(canvas_width).lift_dock_above_launcher
}

pub const SLACK_PANEL_WIDTH: f32 = 320.0;
pub const SLACK_PANEL_GAP: f32 = 12.0;
/// why: clears the top bar.
pub const SLACK_PANEL_TOP: f32 = 52.0;
pub const SLACK_PANEL_MIN_HEIGHT: f32 = 280.0;
pub const SLACK_PILL_HEIGHT: f32 = 28.0;
pub const SLACK_PANEL_MIN_CANVAS_WIDTH: f32 = THREADS_DOCK_LAUNCHER_MAX_WIDTH
    + SLACK_PANEL_WIDTH
    + THREADS_DOCK_MAX_WIDTH
    + 2.0 * (THREADS_DOCK_EDGE_INSET + THREADS_DOCK_LAUNCHER_GAP);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlackPanelLayout {
    pub inline: bool,
    pub bottom: f32,
}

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
    pub narrow: bool,
    pub lift_dock_above_launcher: bool,
    pub lift_expanded_dock_above_launcher: bool,
    pub lift_pill_above_launcher: bool,
    pub dock_width: f32,
    pub expanded_dock_width: f32,
}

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
