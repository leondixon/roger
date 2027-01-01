use super::review_jobs::ReviewJob;
use super::store::{self, UpdateOrchTaskParams};
use super::update_hold::{LocalTurn, MergeRun, UpdateGate, UpdateHold};
use super::subthreads;
use super::types::{compact_single_line, OrchEvent, OrchTask, OrchTaskStatus, RoutingSlot};
use crate::db::Database;
use crate::events::ServerEvent;
use crate::state::AppState;
use crate::models::{AttachedContextItem, Chat, ToolCallRecord};
use crate::runtime::build_team::{agent_for_model, lead_model};
use super::domain_context::{self, DomainContextDetail};
use super::fallback;
#[cfg(feature = "desktop")]
use super::plan_explainer;
use super::wakeups;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot, Mutex, Notify};
use uuid::Uuid;

const STALE_TASK_WATCHDOG_INTERVAL: Duration = Duration::from_secs(30);
const STALE_TASK_MIN_AGE: Duration = Duration::from_secs(15);
/// Longer than the ACP cancel grace period, after which the agent process is killed.
pub(crate) const SUPERSEDE_RELEASE_TIMEOUT: Duration = Duration::from_secs(15);

pub const DEFAULT_ORCHESTRATOR_DISPATCH_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_DISPATCH_MODEL: &str = "haiku";
pub const DEFAULT_ORCHESTRATOR_EASY_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_EASY_MODEL: &str = "sonnet-low";
pub const DEFAULT_ORCHESTRATOR_MEDIUM_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_MEDIUM_MODEL: &str = "sonnet-medium";
pub const DEFAULT_ORCHESTRATOR_HARD_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_HARD_MODEL: &str = "opus-medium";
pub const DEFAULT_ORCHESTRATOR_HARDEST_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_HARDEST_MODEL: &str = "opus-high";
pub const DEFAULT_ORCHESTRATOR_3D_BUILD_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_3D_BUILD_MODEL: &str = "opus-medium";
pub const DEFAULT_ORCHESTRATOR_3D_DESIGN_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_3D_DESIGN_MODEL: &str = "opus-high";
pub const DEFAULT_ORCHESTRATOR_CHAT_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_CHAT_MODEL: &str = "sonnet-medium";
pub const DEFAULT_ORCHESTRATOR_CHAT_FAST_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_CHAT_FAST_MODEL: &str = "sonnet-low";
pub const DEFAULT_ORCHESTRATOR_DEFINE_AGENT: &str = "claude";
pub const DEFAULT_ORCHESTRATOR_DEFINE_MODEL: &str = "sonnet-medium";
pub(super) const DISPATCH_RETRY_INTERVAL: Duration = Duration::from_secs(2);
pub(crate) const MAX_PENDING_WAKEUPS: usize = 50;
const BUS_CAPACITY: usize = 256;

#[derive(Default)]
pub struct WakeupQueue {
    pub events: Vec<OrchEvent>,
    pub(crate) first_enqueued_at: Option<Instant>,
    pub(crate) last_enqueued_at: Option<Instant>,
    pub(crate) consecutive_failures: u32,
    pub(crate) retry_after: Option<Instant>,
}

impl WakeupQueue {
    pub(crate) fn push_bounded(&mut self, event: OrchEvent) {
        let now = Instant::now();
        if self.first_enqueued_at.is_none() {
            self.first_enqueued_at = Some(now);
        }
        self.last_enqueued_at = Some(now);
        if let Some(tid) = event.task_id() {
            if let Some(existing) = self
                .events
                .iter_mut()
                .find(|existing| existing.task_id() == Some(tid))
            {
                *existing = event;
                return;
            }
        }
        self.events.push(event);
        if self.events.len() > MAX_PENDING_WAKEUPS {
            let overflow = self.events.len() - MAX_PENDING_WAKEUPS;
            self.events.drain(0..overflow);
        }
    }

    pub(crate) fn requeue_failed_batch(&mut self, batch: Vec<OrchEvent>) {
        let newer = std::mem::take(&mut self.events);
        for event in batch {
            self.push_bounded(event);
        }
        for event in newer {
            self.push_bounded(event);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LiveTaskTranscript {
    pub activity: String,
    pub accumulated: String,
    pub thoughts: Vec<String>,
    pub tool_calls: Vec<ToolCallRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskCancelReason {
    DevReload,
    Superseded,
    ComputePause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishTaskOutcome {
    NotActive,
    Normal,
    DevReload,
    Superseded,
    ComputePaused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopCheckAbortReason {
    UserStopped,
    Cancelled,
    ComputePaused,
    DevReload,
}

struct ActiveTaskEntry {
    run_id: String,
    cancel_tx: Option<oneshot::Sender<()>>,
    cancel_reason: Option<TaskCancelReason>,
    /// The worker already handed back (`task_complete` / `task_request_decision`), but its turn can
    /// stay open for minutes afterwards, e.g. while a Stop hook runs or sends it back to work.
    handed_back: bool,
    /// Dropped with the entry, which wakes the follow-up waiting to take over.
    released_tx: Option<oneshot::Sender<()>>,
    started_at: Instant,
    compute_pinned: bool,
    compute_pause_reason: Option<String>,
    elsewhere: bool,
}

impl ActiveTaskEntry {
    fn new(run_id: String, cancel_tx: oneshot::Sender<()>) -> Self {
        Self {
            run_id,
            cancel_tx: Some(cancel_tx),
            cancel_reason: None,
            handed_back: false,
            released_tx: None,
            started_at: Instant::now(),
            compute_pinned: false,
            compute_pause_reason: None,
            elsewhere: false,
        }
    }
}

struct LoopCheckEntry {
    cancel_tx: oneshot::Sender<LoopCheckAbortReason>,
    counted: bool,
}

struct PlanReplyTurn {
    run_id: String,
    cancel_tx: oneshot::Sender<()>,
    counted: bool,
}

#[derive(Clone)]
pub struct OrchestratorCoordinator {
    bus_tx: broadcast::Sender<OrchEvent>,
    pub(crate) wakeup_notify: Arc<Notify>,
    pub wakeup_queue: Arc<Mutex<WakeupQueue>>,
    wakeup_staging: Arc<std::sync::Mutex<Vec<OrchEvent>>>,
    pub wakeup_turn_limit: Duration,
    pub(crate) orch_chat_lock: Arc<Mutex<()>>,
    start_lock: Arc<Mutex<()>>,
    active_tasks: Arc<Mutex<HashMap<String, ActiveTaskEntry>>>,
    active_loop_checks: Arc<Mutex<HashMap<String, LoopCheckEntry>>>,
    active_task_counter: Arc<AtomicUsize>,
    live_transcripts: Arc<Mutex<HashMap<String, LiveTaskTranscript>>>,
    repo_merge_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    queued_merge_wip_messages: Arc<Mutex<HashMap<String, Option<String>>>>,
    queued_merge_runners: Arc<std::sync::Mutex<HashSet<String>>>,
    active_merges: Arc<std::sync::Mutex<HashSet<String>>>,
    clank_advance_locks: Arc<std::sync::Mutex<HashMap<String, bool>>>,
    plan_reply_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    plan_reply_turns: Arc<Mutex<HashMap<String, PlanReplyTurn>>>,
    plan_change_summary_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    catch_up_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    catch_up_cache: Arc<std::sync::Mutex<HashMap<String, (u64, super::thread_catch_up::ThreadCatchUp)>>>,
    catch_up_cache_seq: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) plan_change_summary_test_hook:
        Arc<std::sync::Mutex<Option<PlanChangeSummaryTestHook>>>,
    pub(crate) catch_up_test_hook:
        Arc<std::sync::Mutex<Option<PlanChangeSummaryTestHook>>>,
    pub(crate) plan_split_test_hook: Arc<std::sync::Mutex<Option<PlanSplitTestHook>>>,
    pub(crate) review_jobs: Arc<std::sync::Mutex<HashMap<String, ReviewJob>>>,
    pub(crate) review_test_hook: Arc<std::sync::Mutex<Option<ReviewTestHook>>>,
    startup_recovery: Arc<AtomicBool>,
    uses_real_engines: Arc<AtomicBool>,
    update_gate: UpdateGate,
}

pub struct MergeClaimGuard {
    task_id: String,
    active_merges: Arc<std::sync::Mutex<HashSet<String>>>,
}

impl Drop for MergeClaimGuard {
    fn drop(&mut self) {
        self.active_merges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.task_id);
    }
}

pub struct QueuedMergeRunnerGuard {
    task_id: String,
    runners: Arc<std::sync::Mutex<HashSet<String>>>,
}

impl Drop for QueuedMergeRunnerGuard {
    fn drop(&mut self) {
        self.runners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.task_id);
    }
}

pub struct ClankAdvanceGuard {
    lead_id: String,
    locks: Arc<std::sync::Mutex<HashMap<String, bool>>>,
}

impl ClankAdvanceGuard {
    pub fn take_dirty_or_release(&self) -> bool {
        let mut guard = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dirty) = guard.get_mut(&self.lead_id) {
            if *dirty {
                *dirty = false;
                return true;
            }
        }
        false
    }
}

impl Drop for ClankAdvanceGuard {
    fn drop(&mut self) {
        self.locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.lead_id);
    }
}

/// Keeps the stale-thread watchdog off threads that are still in line to resume.
pub struct StartupRecoveryGuard(Arc<AtomicBool>);

impl Drop for StartupRecoveryGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub(crate) type PlanSplitTestHook = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub(crate) type PlanChangeSummaryTestHook =
    Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

pub(crate) type ReviewTestHook = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

impl Default for OrchestratorCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl OrchestratorCoordinator {
    pub fn new() -> Self {
        let (bus_tx, _) = broadcast::channel(BUS_CAPACITY);
        Self {
            bus_tx,
            wakeup_notify: Arc::new(Notify::new()),
            wakeup_queue: Arc::new(Mutex::new(WakeupQueue::default())),
            wakeup_staging: Arc::new(std::sync::Mutex::new(Vec::new())),
            wakeup_turn_limit: wakeups::WAKEUP_TURN_LIMIT,
            orch_chat_lock: Arc::new(Mutex::new(())),
            start_lock: Arc::new(Mutex::new(())),
            active_tasks: Arc::new(Mutex::new(HashMap::new())),
            active_loop_checks: Arc::new(Mutex::new(HashMap::new())),
            active_task_counter: Arc::new(AtomicUsize::new(0)),
            live_transcripts: Arc::new(Mutex::new(HashMap::new())),
            repo_merge_locks: Arc::new(Mutex::new(HashMap::new())),
            queued_merge_wip_messages: Arc::new(Mutex::new(HashMap::new())),
            queued_merge_runners: Arc::new(std::sync::Mutex::new(HashSet::new())),
            active_merges: Arc::new(std::sync::Mutex::new(HashSet::new())),
            clank_advance_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            plan_reply_locks: Arc::new(Mutex::new(HashMap::new())),
            plan_reply_turns: Arc::new(Mutex::new(HashMap::new())),
            plan_change_summary_locks: Arc::new(Mutex::new(HashMap::new())),
            catch_up_locks: Arc::new(Mutex::new(HashMap::new())),
            catch_up_cache: Arc::new(std::sync::Mutex::new(HashMap::new())),
            catch_up_cache_seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            plan_change_summary_test_hook: Arc::new(std::sync::Mutex::new(None)),
            catch_up_test_hook: Arc::new(std::sync::Mutex::new(None)),
            plan_split_test_hook: Arc::new(std::sync::Mutex::new(None)),
            review_jobs: Arc::new(std::sync::Mutex::new(HashMap::new())),
            review_test_hook: Arc::new(std::sync::Mutex::new(None)),
            startup_recovery: Arc::new(AtomicBool::new(false)),
            uses_real_engines: Arc::new(AtomicBool::new(false)),
            update_gate: UpdateGate::new(),
        }
    }

    pub(crate) fn waking_queue(
        mut self,
        queue: Arc<crate::runtime::compute_monitor::ComputeMonitor>,
    ) -> Self {
        self.update_gate.wake_on_lift(queue);
        self
    }

    pub fn set_update_hold(&self, hold: UpdateHold) {
        self.update_gate.set(hold);
    }

    pub fn update_hold(&self) -> UpdateHold {
        self.update_gate.get()
    }

    pub(crate) async fn update_hold_released(&self, local: bool) {
        self.update_gate.released(local).await;
    }

    pub(crate) async fn begin_local_turn(&self) -> LocalTurn {
        self.update_gate.begin_local_turn().await
    }

    pub(crate) async fn begin_merge_run(&self, task_id: &str) -> MergeRun {
        self.update_gate.begin_merge_run(task_id).await
    }

    pub(crate) fn set_merge_run_waiting(&self, task_id: &str, waiting: bool) {
        self.update_gate.set_merge_run_waiting(task_id, waiting);
    }

    pub async fn local_turns_running(&self) -> usize {
        let mut threads: HashSet<String> = self
            .active_tasks
            .lock()
            .await
            .iter()
            .filter(|(_, entry)| !entry.elsewhere)
            .map(|(task_id, _)| task_id.clone())
            .collect();
        threads.extend(
            self.active_loop_checks
                .lock()
                .await
                .iter()
                .filter(|(_, check)| check.counted)
                .map(|(task_id, _)| task_id.clone()),
        );
        let replies = self
            .plan_reply_turns
            .lock()
            .await
            .values()
            .filter(|turn| turn.counted)
            .count();
        threads.len() + replies + self.update_gate.chat_turns()
    }

    pub(crate) async fn mark_turn_elsewhere(&self, task_id: &str) {
        if let Some(entry) = self.active_tasks.lock().await.get_mut(task_id) {
            entry.elsewhere = true;
        }
    }


    async fn set_loop_check_counted(&self, task_id: &str, counted: bool) {
        if let Some(check) = self.active_loop_checks.lock().await.get_mut(task_id) {
            check.counted = counted;
        }
    }

    pub(crate) async fn hold_loop_check(
        &self,
        task_id: &str,
        local: bool,
        cancel_rx: &mut oneshot::Receiver<LoopCheckAbortReason>,
    ) -> Option<LoopCheckAbortReason> {
        self.set_loop_check_counted(task_id, false).await;
        loop {
            tokio::select! {
                biased;
                abort = &mut *cancel_rx => {
                    return Some(abort.unwrap_or(LoopCheckAbortReason::UserStopped));
                }
                () = self.update_gate.released(local) => {}
            }
            self.set_loop_check_counted(task_id, local).await;
            if !self.update_hold().holds(local) {
                return None;
            }
            self.set_loop_check_counted(task_id, false).await;
        }
    }

    async fn set_reply_turn_counted(&self, reply_id: &str, counted: bool) {
        if let Some(turn) = self.plan_reply_turns.lock().await.get_mut(reply_id) {
            turn.counted = counted;
        }
    }

    pub(crate) async fn wait_for_reply_turn(
        &self,
        reply_id: &str,
        cancel_rx: &mut oneshot::Receiver<()>,
    ) -> bool {
        loop {
            self.set_reply_turn_counted(reply_id, false).await;
            tokio::select! {
                biased;
                _ = &mut *cancel_rx => return false,
                () = self.update_gate.released(true) => {}
            }
            self.set_reply_turn_counted(reply_id, true).await;
            if !self.update_hold().holds(true) {
                return true;
            }
        }
    }

    /// why: off unless the real server asks, so a test in any crate that forgets cannot run a real
    /// model or probe an installed engine.
    pub fn use_real_engines(&self) {
        self.uses_real_engines.store(true, Ordering::SeqCst);
    }

    pub fn uses_real_engines(&self) -> bool {
        self.uses_real_engines.load(Ordering::SeqCst)
    }

    pub fn begin_startup_recovery(&self) -> StartupRecoveryGuard {
        self.startup_recovery.store(true, Ordering::SeqCst);
        StartupRecoveryGuard(self.startup_recovery.clone())
    }

    pub fn in_startup_recovery(&self) -> bool {
        self.startup_recovery.load(Ordering::SeqCst)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OrchEvent> {
        self.bus_tx.subscribe()
    }

    pub(crate) fn drain_staged_wakeups(&self, guard: &mut WakeupQueue) {
        let mut staged = self
            .wakeup_staging
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for ev in staged.drain(..) {
            guard.push_bounded(ev);
        }
    }

    pub fn queue_wakeup(&self, event: OrchEvent) {
        {
            let mut staged = self
                .wakeup_staging
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            staged.push(event);
            if let Ok(mut guard) = self.wakeup_queue.try_lock() {
                for ev in staged.drain(..) {
                    guard.push_bounded(ev);
                }
            }
        }
        self.wakeup_notify.notify_one();
    }

    pub fn publish_event(&self, state: &AppState, event: OrchEvent) {
        if !event.is_ephemeral() {
            if let Err(e) = Self::record_event(state, &event) {
                eprintln!("[orchestrator] cannot record {}: {e}", event.event_type());
            }
        }
        self.fan_out(state, event);
    }

    pub fn publish_recorded_event(&self, state: &AppState, event: OrchEvent) -> Result<(), String> {
        Self::record_event(state, &event)?;
        self.fan_out(state, event);
        Ok(())
    }

    fn record_event(state: &AppState, event: &OrchEvent) -> Result<(), String> {
        let payload = serde_json::to_value(event).map_err(|e| e.to_string())?;
        store::record_event(&state.db, event.event_type(), event.task_id(), &payload).map(|_| ())
    }

    fn fan_out(&self, state: &AppState, event: OrchEvent) {
        let _ = self.bus_tx.send(event.clone());
        state
            .events
            .publish(ServerEvent::OrchestratorEvent(event.clone()));
        subthreads::on_event(state, &event);
        #[cfg(feature = "desktop")]
        plan_explainer::on_event(state, &event);
        if event.triggers_wakeup() && !subthreads::is_subthread_event(&state.db, &event) {
            self.queue_wakeup(event);
        }
    }

    pub async fn lock_starts(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.start_lock.lock().await
    }

    pub async fn register_active_task(&self, task_id: &str) -> (String, oneshot::Receiver<()>) {
        let run_id = Uuid::new_v4().to_string();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let mut guard = self.active_tasks.lock().await;
        if let Some(prev) = guard.insert(
            task_id.to_string(),
            ActiveTaskEntry::new(run_id.clone(), cancel_tx),
        ) {
            if let Some(prev_cancel) = prev.cancel_tx {
                let _ = prev_cancel.send(());
            }
        }
        self.active_task_counter.store(guard.len(), Ordering::Relaxed);
        (run_id, cancel_rx)
    }

    pub async fn try_register_active_task(
        &self,
        task_id: &str,
    ) -> Option<(String, oneshot::Receiver<()>)> {
        let run_id = Uuid::new_v4().to_string();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let mut guard = self.active_tasks.lock().await;
        if guard.contains_key(task_id) {
            return None;
        }
        guard.insert(
            task_id.to_string(),
            ActiveTaskEntry::new(run_id.clone(), cancel_tx),
        );
        self.active_task_counter.store(guard.len(), Ordering::Relaxed);
        Some((run_id, cancel_rx))
    }

    pub async fn pause_active_tasks_for_reload(&self) -> Vec<String> {
        let mut guard = self.active_tasks.lock().await;
        let mut ids = Vec::with_capacity(guard.len());
        for (task_id, entry) in guard.iter_mut() {
            ids.push(task_id.clone());
            entry.cancel_reason = Some(TaskCancelReason::DevReload);
            if let Some(cancel_tx) = entry.cancel_tx.take() {
                let _ = cancel_tx.send(());
            }
        }
        drop(guard);
        let mut checks = self.active_loop_checks.lock().await;
        for (task_id, check) in checks.drain() {
            if !ids.contains(&task_id) {
                ids.push(task_id);
            }
            let _ = check.cancel_tx.send(LoopCheckAbortReason::DevReload);
        }
        ids
    }

    pub async fn cancel_all_active_tasks(&self) -> Vec<String> {
        let mut guard = self.active_tasks.lock().await;
        let mut ids = Vec::with_capacity(guard.len());
        for (task_id, mut entry) in guard.drain() {
            ids.push(task_id);
            if let Some(cancel_tx) = entry.cancel_tx.take() {
                let _ = cancel_tx.send(());
            }
        }
        self.active_task_counter.store(0, Ordering::Relaxed);
        drop(guard);
        let mut checks = self.active_loop_checks.lock().await;
        for (task_id, check) in checks.drain() {
            if !ids.contains(&task_id) {
                ids.push(task_id);
            }
            let _ = check.cancel_tx.send(LoopCheckAbortReason::Cancelled);
        }
        ids
    }

    pub async fn active_compute_pause_candidates(&self) -> Vec<(String, Instant)> {
        let guard = self.active_tasks.lock().await;
        let mut candidates: Vec<(String, Instant)> = guard
            .iter()
            .filter(|(_, entry)| {
                !entry.handed_back && !entry.compute_pinned && entry.cancel_reason.is_none()
            })
            .map(|(task_id, entry)| (task_id.clone(), entry.started_at))
            .collect();
        candidates.sort_by_key(|a| std::cmp::Reverse(a.1));
        candidates
    }

    pub async fn mark_task_compute_pinned(&self, task_id: &str) {
        if let Some(entry) = self.active_tasks.lock().await.get_mut(task_id) {
            entry.compute_pinned = true;
        }
    }

    pub async fn is_task_compute_pinned(&self, task_id: &str) -> bool {
        self.active_tasks
            .lock()
            .await
            .get(task_id)
            .is_some_and(|e| e.compute_pinned)
    }

    pub async fn pause_active_task_for_compute(&self, task_id: &str, reason: String) -> bool {
        let mut guard = self.active_tasks.lock().await;
        if let Some(entry) = guard
            .get_mut(task_id)
            .filter(|e| !e.handed_back && !e.compute_pinned && e.cancel_reason.is_none())
        {
            entry.cancel_reason = Some(TaskCancelReason::ComputePause);
            entry.compute_pause_reason = Some(reason);
            if let Some(cancel_tx) = entry.cancel_tx.take() {
                let _ = cancel_tx.send(());
            }
            return true;
        }
        drop(guard);
        self.abort_loop_check(task_id, LoopCheckAbortReason::ComputePaused)
            .await
    }

    pub async fn compute_pause_reason(&self, task_id: &str, run_id: &str) -> Option<String> {
        self.active_tasks
            .lock()
            .await
            .get(task_id)
            .filter(|e| e.run_id == run_id)
            .and_then(|e| e.compute_pause_reason.clone())
    }

    pub async fn has_active_tasks(&self) -> bool {
        !self.active_tasks.lock().await.is_empty()
    }

    pub fn active_task_count(&self) -> usize {
        self.active_task_counter.load(Ordering::Relaxed)
    }

    pub async fn stop_active_task(&self, task_id: &str) -> bool {
        let mut guard = self.active_tasks.lock().await;
        let stopped = if let Some(entry) = guard.remove(task_id) {
            if let Some(cancel) = entry.cancel_tx {
                let _ = cancel.send(());
            }
            true
        } else {
            false
        };
        self.active_task_counter.store(guard.len(), Ordering::Relaxed);
        drop(guard);
        let aborted_check = self
            .abort_loop_check(task_id, LoopCheckAbortReason::UserStopped)
            .await;
        self.clear_live_transcript(task_id).await;
        stopped || aborted_check
    }

    pub async fn register_loop_check(&self, task_id: &str) -> oneshot::Receiver<LoopCheckAbortReason> {
        let (tx, rx) = oneshot::channel();
        let mut guard = self.active_loop_checks.lock().await;
        let check = LoopCheckEntry {
            cancel_tx: tx,
            counted: true,
        };
        if let Some(prev) = guard.insert(task_id.to_string(), check) {
            let _ = prev.cancel_tx.send(LoopCheckAbortReason::UserStopped);
        }
        rx
    }

    pub async fn unregister_loop_check(&self, task_id: &str) {
        self.active_loop_checks.lock().await.remove(task_id);
    }

    pub async fn abort_loop_check(&self, task_id: &str, reason: LoopCheckAbortReason) -> bool {
        if let Some(check) = self.active_loop_checks.lock().await.remove(task_id) {
            let _ = check.cancel_tx.send(reason);
            true
        } else {
            false
        }
    }

    pub async fn finish_active_task(&self, task_id: &str, run_id: &str) -> FinishTaskOutcome {
        let mut guard = self.active_tasks.lock().await;
        let outcome = if guard.get(task_id).is_some_and(|e| e.run_id == run_id) {
            let entry = guard.remove(task_id);
            match entry.and_then(|e| e.cancel_reason) {
                Some(TaskCancelReason::DevReload) => FinishTaskOutcome::DevReload,
                Some(TaskCancelReason::Superseded) => FinishTaskOutcome::Superseded,
                Some(TaskCancelReason::ComputePause) => FinishTaskOutcome::ComputePaused,
                None => FinishTaskOutcome::Normal,
            }
        } else {
            FinishTaskOutcome::NotActive
        };
        self.active_task_counter.store(guard.len(), Ordering::Relaxed);
        drop(guard);
        if outcome != FinishTaskOutcome::NotActive {
            self.clear_live_transcript(task_id).await;
        }
        outcome
    }

    pub async fn is_task_active(&self, task_id: &str) -> bool {
        if self.active_tasks.lock().await.contains_key(task_id) {
            return true;
        }
        self.active_loop_checks.lock().await.contains_key(task_id)
    }

    /// Runs `write` while no turn can register for the task; `None` when one is active.
    pub async fn while_task_idle<T>(&self, task_id: &str, write: impl FnOnce() -> T) -> Option<T> {
        let guard = self.active_tasks.lock().await;
        let checks = self.active_loop_checks.lock().await;
        (!guard.contains_key(task_id) && !checks.contains_key(task_id)).then(write)
    }

    pub async fn while_task_busy<T>(&self, task_id: &str, write: impl FnOnce() -> T) -> Option<T> {
        let guard = self.active_tasks.lock().await;
        let checks = self.active_loop_checks.lock().await;
        (guard.get(task_id).is_some_and(|e| !e.handed_back) || checks.contains_key(task_id))
            .then(write)
    }

    pub async fn is_current_run(&self, task_id: &str, run_id: &str) -> bool {
        self.active_tasks
            .lock()
            .await
            .get(task_id)
            .is_some_and(|e| e.run_id == run_id)
    }

    pub async fn mark_turn_handed_back(&self, task_id: &str) {
        if let Some(entry) = self.active_tasks.lock().await.get_mut(task_id) {
            entry.handed_back = true;
        }
    }

    pub async fn has_turn_handed_back(&self, task_id: &str) -> bool {
        self.active_tasks
            .lock()
            .await
            .get(task_id)
            .is_some_and(|e| e.handed_back)
    }

    /// True while a turn is doing work that a follow-up message must not interrupt.
    pub async fn is_task_busy(&self, task_id: &str) -> bool {
        if self
            .active_tasks
            .lock()
            .await
            .get(task_id)
            .is_some_and(|e| !e.handed_back)
        {
            return true;
        }
        self.active_loop_checks.lock().await.contains_key(task_id)
    }

    /// Interrupt a turn that already handed back and wait for it to release the task, so a
    /// follow-up can start without two turns overlapping. Busy turns are left alone.
    pub async fn supersede_handed_back_turn(&self, task_id: &str, release_timeout: Duration) {
        self.supersede_if(task_id, release_timeout, |entry| entry.handed_back)
            .await;
    }

    pub async fn supersede_turn(&self, task_id: &str, release_timeout: Duration) {
        self.supersede_if(task_id, release_timeout, |_| true).await;
        self.abort_loop_check(task_id, LoopCheckAbortReason::UserStopped)
            .await;
    }

    async fn supersede_if(
        &self,
        task_id: &str,
        release_timeout: Duration,
        applies: impl Fn(&ActiveTaskEntry) -> bool,
    ) {
        let (run_id, released_rx) = {
            let mut guard = self.active_tasks.lock().await;
            let Some(entry) = guard
                .get_mut(task_id)
                .filter(|e| applies(e) && e.cancel_reason.is_none())
            else {
                return;
            };
            let (released_tx, released_rx) = oneshot::channel();
            entry.released_tx = Some(released_tx);
            entry.cancel_reason = Some(TaskCancelReason::Superseded);
            if let Some(cancel_tx) = entry.cancel_tx.take() {
                let _ = cancel_tx.send(());
            }
            (entry.run_id.clone(), released_rx)
        };
        if tokio::time::timeout(release_timeout, released_rx)
            .await
            .is_err()
        {
            eprintln!("[orchestrator] turn of {task_id} ignored cancellation; releasing it");
            self.finish_active_task(task_id, &run_id).await;
        }
    }

    pub async fn update_live_transcript(
        &self,
        task_id: &str,
        activity: String,
        accumulated: String,
        thoughts: Vec<String>,
        tool_calls: Vec<ToolCallRecord>,
    ) {
        let mut guard = self.live_transcripts.lock().await;
        guard.insert(
            task_id.to_string(),
            LiveTaskTranscript {
                activity,
                accumulated,
                thoughts,
                tool_calls,
            },
        );
    }

    pub async fn get_live_transcript(&self, task_id: &str) -> Option<LiveTaskTranscript> {
        self.live_transcripts.lock().await.get(task_id).cloned()
    }

    pub async fn snapshot_live_transcripts(&self) -> HashMap<String, LiveTaskTranscript> {
        self.live_transcripts.lock().await.clone()
    }

    pub async fn clear_live_transcript(&self, task_id: &str) {
        self.live_transcripts.lock().await.remove(task_id);
    }

    pub async fn plan_change_summary_lock_for(&self, artifact_id: &str) -> Arc<Mutex<()>> {
        let mut guard = self.plan_change_summary_locks.lock().await;
        guard
            .entry(artifact_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub async fn catch_up_lock_for(&self, task_id: &str) -> Arc<Mutex<()>> {
        let mut guard = self.catch_up_locks.lock().await;
        guard
            .entry(task_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub fn get_cached_catch_up(&self, key: &str) -> Option<super::thread_catch_up::ThreadCatchUp> {
        self.catch_up_cache
            .lock()
            .ok()
            .and_then(|guard| guard.get(key).map(|(_, entry)| entry.clone()))
    }

    pub fn put_cached_catch_up(&self, key: String, value: super::thread_catch_up::ThreadCatchUp) {
        const MAX_ENTRIES: usize = 256;
        let Ok(mut guard) = self.catch_up_cache.lock() else {
            return;
        };
        let seq = self.catch_up_cache_seq.fetch_add(1, Ordering::Relaxed);
        guard.insert(key, (seq, value));
        if guard.len() > MAX_ENTRIES {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, (order, _))| *order)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
    }

    /// Serialises everything that changes a plan's replies, so a plan is resolved at most once
    /// and no agreed change slips in while it is being sent.
    pub async fn plan_reply_lock_for(&self, decision_id: &str) -> Arc<Mutex<()>> {
        let mut guard = self.plan_reply_locks.lock().await;
        guard
            .entry(decision_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub async fn register_plan_reply_turn(&self, reply_id: &str) -> (String, oneshot::Receiver<()>) {
        let run_id = Uuid::new_v4().to_string();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        self.plan_reply_turns.lock().await.insert(
            reply_id.to_string(),
            PlanReplyTurn {
                run_id: run_id.clone(),
                cancel_tx,
                counted: true,
            },
        );
        (run_id, cancel_rx)
    }

    pub async fn cancel_plan_reply_turn(&self, reply_id: &str) -> bool {
        if let Some(turn) = self.plan_reply_turns.lock().await.remove(reply_id) {
            let _ = turn.cancel_tx.send(());
            true
        } else {
            false
        }
    }

    pub(crate) async fn has_plan_reply_turn(&self, reply_id: &str) -> bool {
        self.plan_reply_turns.lock().await.contains_key(reply_id)
    }

    pub async fn is_current_plan_reply_turn(&self, reply_id: &str, run_id: &str) -> bool {
        self.plan_reply_turns
            .lock()
            .await
            .get(reply_id)
            .is_some_and(|turn| turn.run_id == run_id)
    }

    /// Removes the turn's registration; false when it was cancelled or replaced.
    pub async fn finish_plan_reply_turn(&self, reply_id: &str, run_id: &str) -> bool {
        let mut guard = self.plan_reply_turns.lock().await;
        let current = guard.get(reply_id).is_some_and(|turn| turn.run_id == run_id);
        if current {
            guard.remove(reply_id);
        }
        current
    }

    pub async fn repo_merge_lock_for(&self, repo_key: &str) -> Arc<Mutex<()>> {
        let mut guard = self.repo_merge_locks.lock().await;
        guard
            .entry(repo_key.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub async fn set_queued_merge_wip_message(&self, task_id: &str, msg: Option<String>) {
        self.queued_merge_wip_messages
            .lock()
            .await
            .insert(task_id.to_string(), msg);
    }

    pub async fn take_queued_merge_wip_message(&self, task_id: &str) -> Option<String> {
        self.queued_merge_wip_messages
            .lock()
            .await
            .remove(task_id)
            .flatten()
    }

    pub async fn clear_queued_merge_state(&self, task_id: &str) {
        self.queued_merge_wip_messages.lock().await.remove(task_id);
    }

    pub fn claim_queued_merge_runner(&self, task_id: &str) -> Option<QueuedMergeRunnerGuard> {
        let inserted = self
            .queued_merge_runners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.to_string());
        inserted.then(|| QueuedMergeRunnerGuard {
            task_id: task_id.to_string(),
            runners: self.queued_merge_runners.clone(),
        })
    }

    pub async fn try_claim_queued_merge_runner(&self, task_id: &str) -> bool {
        self.queued_merge_runners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.to_string())
    }

    pub async fn has_queued_merge_runner(&self, task_id: &str) -> bool {
        self.queued_merge_runners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(task_id)
    }

    pub async fn release_queued_merge_runner(&self, task_id: &str) {
        self.queued_merge_runners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
    }

    pub fn claim_active_merge(&self, task_id: &str) -> Option<MergeClaimGuard> {
        let inserted = self
            .active_merges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.to_string());
        inserted.then(|| MergeClaimGuard {
            task_id: task_id.to_string(),
            active_merges: self.active_merges.clone(),
        })
    }

    pub async fn try_claim_active_merge(&self, task_id: &str) -> bool {
        self.active_merges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.to_string())
    }

    pub async fn release_active_merge(&self, task_id: &str) {
        self.active_merges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
    }

    pub async fn is_merge_active(&self, task_id: &str) -> bool {
        self.active_merges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(task_id)
    }

    pub fn try_claim_clank_advance(&self, lead_id: &str) -> Option<ClankAdvanceGuard> {
        let mut guard = self
            .clank_advance_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(dirty) = guard.get_mut(lead_id) {
            *dirty = true;
            return None;
        }
        guard.insert(lead_id.to_string(), false);
        Some(ClankAdvanceGuard {
            lead_id: lead_id.to_string(),
            locks: self.clank_advance_locks.clone(),
        })
    }

    pub async fn has_active_merges(&self) -> bool {
        !self
            .active_merges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
            || self.update_gate.has_merge_run()
    }
}

pub fn resolve_model_for_slot(db: &Database, slot: RoutingSlot) -> (String, String) {
    let choice = fallback::effective_choices(db).get(slot).clone();
    (choice.agent, choice.model)
}

pub fn resolve_orchestrator_dispatcher_agent_and_model(db: &Database) -> (String, String) {
    resolve_model_for_slot(db, RoutingSlot::Dispatch)
}

/// Sync the active Orchestrator launcher chat row with the configured dispatcher agent/model.
/// Skips test chats running on the `"mock"` agent.
pub fn sync_active_orchestrator_chat_model(state: &AppState) -> Option<Chat> {
    let chat = state.db.get_active_orchestrator_chat().ok()??;
    if chat.agent_id == "mock" {
        return Some(chat);
    }
    let (agent_id, model) = resolve_orchestrator_dispatcher_agent_and_model(&state.db);
    if chat.agent_id == agent_id && chat.model == model {
        return Some(chat);
    }
    if let Ok(Some(updated)) = state.db.update_chat(
        &chat.id,
        crate::models::UpdateChatReq {
            agent_id: Some(agent_id),
            model: Some(model),
            ..Default::default()
        },
    ) {
        state
            .events
            .publish(ServerEvent::ChatUpdated(updated.clone()));
        return Some(updated);
    }
    Some(chat)
}

#[cfg(test)]
pub fn resolve_orchestrator_agent_and_model(db: &Database) -> (String, String) {
    resolve_model_for_slot(db, RoutingSlot::Hard)
}

#[cfg(test)]
pub fn resolve_orchestrator_sub_agent_and_model(db: &Database) -> (String, String) {
    resolve_model_for_slot(db, RoutingSlot::Easy)
}

pub fn infer_slot_for_task(
    db: &Database,
    model: &str,
    stored_slot: Option<RoutingSlot>,
) -> Option<RoutingSlot> {
    if let Some(slot) = stored_slot {
        return Some(slot);
    }
    let lower = model.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let settings = db.get_settings().unwrap_or_default();
    let saved = fallback::saved_choices(&settings);
    let stand_in = fallback::active_fallback(db).map(|(_, choices)| choices);
    for choices in std::iter::once(saved).chain(stand_in) {
        for slot in [
            RoutingSlot::Easy,
            RoutingSlot::Medium,
            RoutingSlot::Hard,
            RoutingSlot::Hardest,
            RoutingSlot::Build3d,
            RoutingSlot::Design3d,
        ] {
            if choices.get(slot).model.trim().eq_ignore_ascii_case(&lower) {
                return Some(slot);
            }
        }
    }
    if lower.contains("helium") || lower.contains("haiku") {
        return Some(RoutingSlot::Easy);
    }
    None
}

/// Infer the target agent when switching a thread's model mid-flight (e.g. switching between
/// Claude 5.6 models and Antigravity Gemini / Orchestrator (Neon) models).
pub fn resolve_agent_for_model_switch(
    current_agent_id: &str,
    explicit_agent_id: Option<&str>,
    target_model: &str,
) -> String {
    if let Some(explicit) = explicit_agent_id.map(str::trim).filter(|s| !s.is_empty()) {
        return explicit.to_string();
    }
    if let Some(agent) = agent_for_model(&lead_model(target_model)) {
        return agent.to_string();
    }
    let cur = current_agent_id.trim();
    if cur.is_empty() {
        DEFAULT_ORCHESTRATOR_HARD_AGENT.to_string()
    } else {
        cur.to_string()
    }
}

pub async fn ensure_active_orchestrator_chat(state: &AppState) -> Result<(Chat, bool), String> {
    let _guard = state.orchestrator.orch_chat_lock.lock().await;
    if let Some(chat) = state.db.get_active_orchestrator_chat()? {
        if chat.agent_id != "mock" {
            let (disp_agent, disp_model) =
                resolve_orchestrator_dispatcher_agent_and_model(&state.db);
            if chat.agent_id != disp_agent || chat.model != disp_model {
                if let Ok(Some(updated)) = state.db.update_chat(
                    &chat.id,
                    crate::models::UpdateChatReq {
                        agent_id: Some(disp_agent),
                        model: Some(disp_model),
                        ..Default::default()
                    },
                ) {
                    state
                        .events
                        .publish(ServerEvent::ChatUpdated(updated.clone()));
                    return Ok((updated, false));
                }
            }
        }
        return Ok((chat, false));
    }
    let (agent_id, model) = resolve_orchestrator_dispatcher_agent_and_model(&state.db);
    let chat = state.db.create_orchestrator_chat(&agent_id, &model)?;
    Ok((chat, true))
}

pub(crate) async fn has_remaining_pending_gates(state: &AppState, task_id: &str) -> bool {
    let has_perm = state
        .acp_manager
        .list_pending_permissions()
        .await
        .iter()
        .any(|p| p.chat_id == task_id);
    if has_perm {
        return true;
    }
    state
        .approval_gate
        .list_pending()
        .await
        .iter()
        .any(|a| a.chat_id.as_deref() == Some(task_id))
}

fn is_interrupted_by_gate(task: &OrchTask) -> bool {
    matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::Queued | OrchTaskStatus::Testing
    ) || (task.merge_queued
        && !matches!(
            task.status,
            OrchTaskStatus::Shipping | OrchTaskStatus::Completed | OrchTaskStatus::Cancelled
        ))
}

const GATE_INTERRUPTIBLE_STATUSES: &[OrchTaskStatus] = &[
    OrchTaskStatus::Running,
    OrchTaskStatus::Queued,
    OrchTaskStatus::Testing,
    OrchTaskStatus::ReadyToShip,
    OrchTaskStatus::Paused,
    OrchTaskStatus::NeedsDecision,
];

pub(crate) async fn reconcile_pending_gates(state: &AppState) {
    let pending_perms = state.acp_manager.list_pending_permissions().await;
    let pending_approvals = state.approval_gate.list_pending().await;
    let mut gated_tasks: HashSet<String> = HashSet::new();

    for perm in pending_perms {
        if !perm.chat_id.starts_with("otask_") {
            continue;
        }
        let task_id = perm.chat_id.clone();
        gated_tasks.insert(task_id.clone());
        let Some(task) = store::get_task(&state.db, &task_id).ok().flatten() else {
            continue;
        };
        if is_interrupted_by_gate(&task) {
            state.orchestrator.clear_queued_merge_state(&task_id).await;
            if let Ok(updated) = store::transition_task(
                &state.db,
                &task_id,
                GATE_INTERRUPTIBLE_STATUSES,
                OrchTaskStatus::NeedsApproval,
                UpdateOrchTaskParams {
                    current_activity: Some(Some(format!("Waiting for permission: {}", perm.title))),
                    merge_queued: Some(false),
                    merge_queued_strategy: Some(None),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                state.orchestrator.publish_event(
                    state,
                    OrchEvent::PermissionRequested {
                        task_id,
                        task_title: task.title,
                        permission: perm,
                    },
                );
            }
        }
    }

    for approval in pending_approvals {
        let Some(task_id) = approval
            .chat_id
            .clone()
            .filter(|id| id.starts_with("otask_"))
        else {
            continue;
        };
        gated_tasks.insert(task_id.clone());
        let Some(task) = store::get_task(&state.db, &task_id).ok().flatten() else {
            continue;
        };
        if is_interrupted_by_gate(&task) {
            state.orchestrator.clear_queued_merge_state(&task_id).await;
            if let Ok(updated) = store::transition_task(
                &state.db,
                &task_id,
                GATE_INTERRUPTIBLE_STATUSES,
                OrchTaskStatus::NeedsApproval,
                UpdateOrchTaskParams {
                    current_activity: Some(Some(format!(
                        "Waiting for approval: {}",
                        approval.summary
                    ))),
                    merge_queued: Some(false),
                    merge_queued_strategy: Some(None),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                state.orchestrator.publish_event(
                    state,
                    OrchEvent::ApprovalRequested {
                        task_id,
                        task_title: task.title,
                        approval,
                    },
                );
            }
        }
    }

    if let Ok(tasks) = store::list_tasks(&state.db, Some(OrchTaskStatus::NeedsApproval), None, None) {
        for task in tasks {
            if gated_tasks.contains(&task.id) {
                continue;
            }
            let next_status = status_after_gate(state, &task.id).await;
            if let Ok(updated) = store::transition_task(
                &state.db,
                &task.id,
                &[OrchTaskStatus::NeedsApproval],
                next_status,
                UpdateOrchTaskParams {
                    current_activity: Some(if next_status == OrchTaskStatus::Paused {
                        Some("Paused after gate resolved".to_string())
                    } else {
                        None
                    }),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
        }
    }
}

async fn status_after_gate(state: &AppState, task_id: &str) -> OrchTaskStatus {
    if !state.orchestrator.is_task_active(task_id).await {
        OrchTaskStatus::Paused
    } else if state.orchestrator.has_turn_handed_back(task_id).await {
        OrchTaskStatus::Testing
    } else {
        OrchTaskStatus::Running
    }
}

pub fn spawn_dispatcher(state: AppState) -> tokio::task::JoinHandle<()> {
    wakeups::delete_leftover_sessions(&state.db);
    let bridge_state = state.clone();
    let mut rx = bridge_state.events.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ServerEvent::PermissionRequested(perm)) => {
                    if !perm.chat_id.starts_with("otask_") {
                        continue;
                    }
                    let task_id = perm.chat_id.clone();
                    let Some(task) = store::get_task(&bridge_state.db, &task_id).ok().flatten()
                    else {
                        continue;
                    };
                    if is_interrupted_by_gate(&task) {
                        bridge_state
                            .orchestrator
                            .clear_queued_merge_state(&task_id)
                            .await;
                        if let Ok(updated) = store::transition_task(
                            &bridge_state.db,
                            &task_id,
                            GATE_INTERRUPTIBLE_STATUSES,
                            OrchTaskStatus::NeedsApproval,
                            UpdateOrchTaskParams {
                                current_activity: Some(Some(format!(
                                    "Waiting for permission: {}",
                                    perm.title
                                ))),
                                merge_queued: Some(false),
                                merge_queued_strategy: Some(None),
                                ..Default::default()
                            },
                        ) {
                            bridge_state
                                .orchestrator
                                .publish_event(&bridge_state, OrchEvent::TaskUpdated { task: updated });
                        }
                    }
                    bridge_state.orchestrator.publish_event(
                        &bridge_state,
                        OrchEvent::PermissionRequested {
                            task_id,
                            task_title: task.title,
                            permission: perm,
                        },
                    );
                }
                Ok(ServerEvent::PermissionResolved {
                    id,
                    chat_id,
                    outcome,
                    ..
                }) => {
                    if !chat_id.starts_with("otask_") {
                        continue;
                    }
                    let Some(task) = store::get_task(&bridge_state.db, &chat_id).ok().flatten()
                    else {
                        continue;
                    };
                    bridge_state.orchestrator.publish_event(
                        &bridge_state,
                        OrchEvent::PermissionResolved {
                            task_id: chat_id.clone(),
                            permission_id: id,
                            outcome,
                        },
                    );
                    if task.status == OrchTaskStatus::NeedsApproval
                        && !has_remaining_pending_gates(&bridge_state, &chat_id).await
                    {
                        let next_status = status_after_gate(&bridge_state, &chat_id).await;
                        if let Ok(updated) = store::transition_task(
                            &bridge_state.db,
                            &chat_id,
                            &[OrchTaskStatus::NeedsApproval],
                            next_status,
                            UpdateOrchTaskParams {
                                current_activity: Some(if next_status == OrchTaskStatus::Paused {
                                    Some("Paused after permission resolved".to_string())
                                } else {
                                    None
                                }),
                                ..Default::default()
                            },
                        ) {
                            bridge_state
                                .orchestrator
                                .publish_event(&bridge_state, OrchEvent::TaskUpdated { task: updated });
                        }
                    }
                }
                Ok(ServerEvent::ApprovalRequested(approval)) => {
                    let Some(task_id) = approval
                        .chat_id
                        .clone()
                        .filter(|id| id.starts_with("otask_"))
                    else {
                        continue;
                    };
                    let Some(task) = store::get_task(&bridge_state.db, &task_id).ok().flatten()
                    else {
                        continue;
                    };
                    if is_interrupted_by_gate(&task) {
                        bridge_state
                            .orchestrator
                            .clear_queued_merge_state(&task_id)
                            .await;
                        if let Ok(updated) = store::transition_task(
                            &bridge_state.db,
                            &task_id,
                            GATE_INTERRUPTIBLE_STATUSES,
                            OrchTaskStatus::NeedsApproval,
                            UpdateOrchTaskParams {
                                current_activity: Some(Some(format!(
                                    "Waiting for approval: {}",
                                    approval.summary
                                ))),
                                merge_queued: Some(false),
                                merge_queued_strategy: Some(None),
                                ..Default::default()
                            },
                        ) {
                            bridge_state
                                .orchestrator
                                .publish_event(&bridge_state, OrchEvent::TaskUpdated { task: updated });
                        }
                    }
                    bridge_state.orchestrator.publish_event(
                        &bridge_state,
                        OrchEvent::ApprovalRequested {
                            task_id,
                            task_title: task.title,
                            approval,
                        },
                    );
                }
                Ok(ServerEvent::ApprovalResolved(approval)) => {
                    let Some(task_id) = approval
                        .chat_id
                        .clone()
                        .filter(|id| id.starts_with("otask_"))
                    else {
                        continue;
                    };
                    let Some(task) = store::get_task(&bridge_state.db, &task_id).ok().flatten()
                    else {
                        continue;
                    };
                    bridge_state.orchestrator.publish_event(
                        &bridge_state,
                        OrchEvent::ApprovalResolved {
                            task_id: task_id.clone(),
                            approval,
                        },
                    );
                    if task.status == OrchTaskStatus::NeedsApproval
                        && !has_remaining_pending_gates(&bridge_state, &task_id).await
                    {
                        let next_status = status_after_gate(&bridge_state, &task_id).await;
                        if let Ok(updated) = store::transition_task(
                            &bridge_state.db,
                            &task_id,
                            &[OrchTaskStatus::NeedsApproval],
                            next_status,
                            UpdateOrchTaskParams {
                                current_activity: Some(if next_status == OrchTaskStatus::Paused {
                                    Some("Paused after approval resolved".to_string())
                                } else {
                                    None
                                }),
                                ..Default::default()
                            },
                        ) {
                            bridge_state
                                .orchestrator
                                .publish_event(&bridge_state, OrchEvent::TaskUpdated { task: updated });
                        }
                    }
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    eprintln!(
                        "[orchestrator] EventHub bridge lagged by {skipped} events; reconciling pending gates"
                    );
                    reconcile_pending_gates(&bridge_state).await;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let watchdog_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(STALE_TASK_WATCHDOG_INTERVAL);
        interval.tick().await; // skip immediate first tick; boot reconciliation handles startup
        loop {
            interval.tick().await;
            let reconciled =
                super::routes::reconcile_stale_runtime_tasks(&watchdog_state, STALE_TASK_MIN_AGE)
                    .await;
            if reconciled > 0 {
                eprintln!("[orchestrator] watchdog reconciled {reconciled} stale task(s)");
            }
            super::blockers::sweep(&watchdog_state, false).await;
            subthreads::sweep(&watchdog_state).await;
        }
    });

    tokio::spawn(async move {
        let mut sleep_dur = DISPATCH_RETRY_INTERVAL;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(sleep_dur) => {}
                _ = state.orchestrator.wakeup_notify.notified() => {}
            }
            sleep_dur = wakeups::try_flush_wakeups(&state)
                .await
                .unwrap_or(DISPATCH_RETRY_INTERVAL);
        }
    })
}

pub async fn build_orchestrator_context_block(state: &AppState) -> String {
    let tasks = store::list_tasks(&state.db, None, None, Some(30)).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, None).unwrap_or_default();
    let pending_decisions: Vec<_> = decisions
        .iter()
        .filter(|d| d.status == "pending")
        .collect();
    let project_names: HashMap<String, String> = state
        .db
        .list_projects()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();

    let (_, dispatch_model) = resolve_model_for_slot(&state.db, RoutingSlot::Dispatch);
    let (_, easy_model) = resolve_model_for_slot(&state.db, RoutingSlot::Easy);
    let (_, medium_model) = resolve_model_for_slot(&state.db, RoutingSlot::Medium);
    let (_, hard_model) = resolve_model_for_slot(&state.db, RoutingSlot::Hard);
    let (_, hardest_model) = resolve_model_for_slot(&state.db, RoutingSlot::Hardest);
    let (_, build_3d_model) = resolve_model_for_slot(&state.db, RoutingSlot::Build3d);
    let (_, design_3d_model) = resolve_model_for_slot(&state.db, RoutingSlot::Design3d);
    let work_type_index = super::work_types::format_work_type_index_prompt(&state.db);

    let mut lines = vec![
        "## Roger Orchestrator Context".to_string(),
        format!(
            "You are **Roger**, the Orchestrator dispatcher (running on `{dispatch_model}`) behind a minimal single-line launcher pill. You spawn isolated background **Threads** (`otask_*`) that surface interactive **Cards** (Plans, Decisions, Reviews, Permissions, Replies, MCP setup, Pair worker) in the user's Card Deck. There is NO normal multi-chat flow here."
        ),
        "- **MCP servers & integrations:** When the user asks to add, connect, set up, change or remove an MCP server or integration, call `mcp_setup_open` and reply in 1 sentence. Do not spawn a thread or research it, and never ask for keys: the card handles all of that.".to_string(),
        "- **Remote workers & pairing:** When pairing or updating a remote worker node (or when given a worker URL / pairing token), call `worker_pair_open` to open a one-click Pair Worker card in the Card Deck and reply in 1 sentence. Never echo raw `rgw_...` pairing tokens back into replies.".to_string(),
        "- **Workspace repos:** When the user asks to add a GitHub repo to a workspace, create a workspace for one, or remove one from a workspace, call `workspace_repo_card` (`roger-integrations`) and reply in 1 sentence. The user confirms on the card.".to_string(),
        "- **Models & presets:** When the user asks about configured models or presets, or asks to switch models, update a slot, or create/update/delete a preset, answer or apply the change directly with `models_get`, `models_update`, or `models_preset_manage` instead of spawning a worker thread.".to_string(),
        "- **Do NOT edit repository files directly.** Delegate research, specs, mockups, and implementation using the `roger-orchestrator` MCP tools.".to_string(),
        "- **Reply in 1 short sentence max** for routine task dispatches, echoing the resolved route returned by `task_spawn` (e.g., `Started medium · bounded_feature -> sonnet-medium: Add discount codes.`). Avoid multi-paragraph narration for routine launches.".to_string(),
        "- **Direct answers & attached-thread questions (`<attached_thread_context>`):** When the user asks a direct question, asks for status/options, or attaches one or more threads for a read-only check, answer **directly and clearly** (2–5 crisp bullets or 1–3 concise sentences). Substantive or multi-line answers automatically surface as an interactive **Reply Card** in the user's Card Deck so the user can respond or turn your answer into action directly. Do **NOT** spawn a new thread or message a worker for a read-only question unless the user asks to act, steer, or follow up — and if they do ask to modify an attached thread, call `task_send` and confirm in 1 short sentence.".to_string(),
        domain_context::DISPATCHER_DOMAIN_GUIDANCE.to_string(),
        "- **3-Stage Plan → Decisions → Work Review workflow (default for non-trivial changes):** For any non-trivial feature, refactor, or ambiguous task, spawn the thread (it always runs in its own isolated git worktree) and instruct the worker to explore without editing yet, draft a concise Plan (`spec` artifact), and pause with `task_request_decision(kind: \"plan\", questions: [...], artifacts: [...])` — putting each open question as its own discrete entry in `questions[]` (NEVER cramming multiple open questions into one combined radio list). Clicking **Approve & Build** on a Plan Card resumes the same thread in its worktree to build.".to_string(),
        format!(
            "- **Active Model Routing Slots:**\n  - `dispatch`: `{dispatch_model}`\n  - `easy`: `{easy_model}`\n  - `medium`: `{medium_model}`\n  - `hard`: `{hard_model}`\n  - `hardest`: `{hardest_model}`\n  - `3d_build`: `{build_3d_model}`\n  - `3d_design`: `{design_3d_model}`"
        ),
        format!(
            "- **Two-Layer Work Type Index & Routing Rules:**\n  1. **Deterministic classification:** ALWAYS pass `work_type` on `task_spawn` and on each item in `task_spawn_subthreads` (NEVER legacy `task_class` or `model_tier`), and give each task a short descriptive title.\n  2. **One-way-door rule:** Pass `one_way_door: true` when borderline or touching public contracts, database schemas, wire protocols, or core architectural boundaries (automatically bumps +1 slot).\n  3. **Plan-high / execute-sliced:** `swarm_plan` and `hardest` tasks plan and review high while classifying each spawned slice individually (`medium` or `easy`).\n  4. **Unclassified auto-evolution:** If no `work_type` matches, pass `work_type: \"unclassified\"`, `fallback_slot` (bias upward on uncertainty), `suggested_slug`, and `unclassified_reason`. Roger starts the task immediately on `fallback_slot` and opens an async classification decision.\n  5. **Echo the resolved route:** Use `routing_display` returned by `task_spawn` in your 1-line status reply (`Started <slot> · <work_type> -> <model>: <title>`).\n\n  **Work Type Index:**\n{work_type_index}"
        ),
        "- Every `task_spawn` thread on a git repo runs in its own isolated git worktree (unless the repo has `default_use_worktree` off); `use_worktree: false` is ignored. Never edit the primary checkout.".to_string(),
        "- **Project-less / repo-less threads:** For general, web, cross-repo research, or computer, desktop, package, and system tasks that do not target a specific git repository (and whenever the user prompt starts with `[Repo-less research: omit project_id]`), omit `project_id` on `task_spawn` / `task_spawn_subthreads` using whichever `work_type` fits so the thread runs without a worktree (locally or on a paired worker). Only set `project_id` when inspecting or changing a specific repository.".to_string(),
        "- **Cross-repo action handoff (`source_task_ids`):** When spawning a thread in a target repository to act on findings from one or more existing research/audit threads, ALWAYS pass their thread IDs in `source_task_ids: [\"otask_...\"]` on `task_spawn` so the new thread inherits parent + sub-thread summaries/artifacts and scoped `task_get_source` read access.".to_string(),
        "- **Autonomous mode:** If the user's message starts with `[Autonomous mode: full]` (or explicitly asks to run autonomously), pass `autonomy_mode: \"full\"` to `task_spawn`.".to_string(),
        "- **Turbo:** If the user's message starts with `[Autonomous mode: turbo]`, pass `autonomy_mode: \"turbo\"` to a single `task_spawn` for the whole request. That thread splits the work itself, so do not split it or start sub-threads for it.".to_string(),
        super::clank::prompts::dispatcher_rule().to_string(),
        "- **Repeat-until-check loop:** If the user's message includes `[Loop config: {...}]`, parse the JSON and pass it as `loop_config` to `task_spawn` (and pass `autonomy_mode: \"full\"` if `[Autonomous mode: full]` is also present).".to_string(),
        "- **Keep one topic in one Thread:** Never spawn a duplicate thread for follow-ups, refinements, prototype iterations, or moving an existing prototype/spec thread into implementation — always reuse the existing thread via `task_send` (calling `task_promote_worktree` first if it needs to edit code).".to_string(),
        "- **Work pickers & assignments:** When the user asks to find work to pick up, tell the worker to finish with `task_complete` and one `suggested_actions` item per candidate, NOT a Decision Card; the user can then start several at once. When you spawn a thread for a specific Linear issue, pass its key as `work_key` on `task_spawn` so the issue is assigned to that thread. If it is refused as already assigned, point the user to the thread that holds it.".to_string(),
        "- **Threads that wait for other threads:** When the user wants work to happen once other threads are done (\"once the mocks are merged, write the README\"), call `task_spawn` right away with their ids in `blocked_by`; the app starts it with their results. To hold an existing thread use `task_block`, and `task_unblock` to bring it back early. A thread is settled once the user merges, closes, cancels or discards it; an agent saying it finished is not enough. Do not message, resume or decide for a blocked thread.".to_string(),
        "- **Ask before splitting scope creep:** If a user's follow-up introduces scope creep or a separate workstream that might warrant spinning off a new thread, **do NOT silently spawn a second thread** — publish a Decision Card on the active thread via `task_publish_decision` asking whether to keep it in the same thread or split into a new thread first.".to_string(),
        domain_context::DISPATCHER_DELEGATION_DOMAIN_GUIDANCE.to_string(),
        "- Reserve standalone `kind: \"decision\"` cards strictly for genuine mid-flight trade-offs, blockers, or scope splits; use `kind: \"plan\"` with `questions[]` and a `spec` artifact for plans needing review & sign-off.".to_string(),
        "- **Several versions of one thing → one parent thread with sub-threads:** When the user wants variations or options to choose from (e.g. six mockups), or one job split into independent parts they will judge together, call `task_spawn_subthreads` ONCE instead of `task_spawn` several times. Each sub-thread runs on its own, and the user gets one card with all results. If separate threads for one job already exist, put them under one parent with `task_group`. The user picks on the results card; you cannot answer it for them.".to_string(),
        "- **Every machine:** When the user wants one action done on every machine (\"on all my machines\", or the launcher pinned `every`), call `task_spawn` ONCE with `requested_node_id: \"every\"` and no `project_id`. Write the prompt for a single machine: each machine gets its own thread, and the user confirms and follows the run on one card. Do not spawn a thread per machine yourself.".to_string(),
        "- When visual plan review is requested or helpful, produce `mockup` (self-contained HTML/CSS/SVG), `mermaid`, or `image` artifacts via `task_publish_artifact` or attach them to decisions. Keep `mermaid` diagrams card-readable: prefer `flowchart TD`, <=2 subgraph levels, short labels (<=5 words), and <=16 nodes per diagram.".to_string(),
    ];

    if let Some(feedback_block) = super::work_types::format_routing_feedback_prompt(&state.db, 15) {
        lines.push(String::new());
        lines.push(feedback_block);
    }

    let settings = state.db.get_settings().unwrap_or_default();
    let workers = state.db.list_worker_nodes().unwrap_or_default();
    let routing_instructions = settings.node_routing_instructions.trim();
    let on_hub = state.server.is_hub();
    if on_hub || !workers.is_empty() || !routing_instructions.is_empty() {
        let hw = crate::runtime::compute_monitor::local_hardware_profile();
        let mut local_specs = vec![format!("{}/{}", hw.os, hw.arch)];
        if let Some(gpu) = hw
            .gpu_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(vram) = hw.gpu_vram_mb.filter(|&v| v > 0) {
                local_specs.push(format!(
                    "GPU: {gpu} ({})",
                    crate::runtime::compute_monitor::format_vram_mb(vram)
                ));
            } else {
                local_specs.push(format!("GPU: {gpu}"));
            }
        }
        if let Some(cpu) = hw
            .cpu_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            local_specs.push(format!("CPU: {cpu}"));
        }
        if hw.ram_total_gb > 0.0 {
            local_specs.push(format!("{:.0}GB RAM", hw.ram_total_gb));
        }
        if hw.cpu_cores > 0 {
            local_specs.push(format!("{} cores", hw.cpu_cores));
        }
        if settings
            .node_routing_excluded_nodes
            .iter()
            .any(|id| id.trim().eq_ignore_ascii_case("local"))
        {
            local_specs.push("excluded (no new threads)".to_string());
        }

        lines.push(String::new());
        lines.push("### Remote Machines & Node Routing".to_string());
        lines.push(format!(
            "- Auto routing mode: `{}`",
            settings.node_routing_mode.as_str()
        ));
        lines.push(
            "- Available execution nodes (pass `requested_node_id` on `task_spawn` / `task_spawn_subthreads`):"
                .to_string(),
        );
        let this_machine = if on_hub { "hub" } else { "local" };
        lines.push(format!(
            "  - `{this_machine}` — This machine ({})",
            local_specs.join(", ")
        ));

        for w in &workers {
            let status = if !w.enabled {
                "disabled"
            } else {
                w.status.as_str()
            };
            let mut parts = vec![status.to_string()];
            match (
                w.capabilities
                    .os
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
                w.capabilities
                    .arch
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                (Some(os), Some(arch)) => parts.push(format!("{os}/{arch}")),
                (Some(os), None) => parts.push(os.to_string()),
                (None, Some(arch)) => parts.push(arch.to_string()),
                (None, None) => {}
            }
            if let Some(gpu) = w
                .capabilities
                .gpu_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some(vram) = w.capabilities.gpu_vram_mb.filter(|&v| v > 0) {
                    parts.push(format!(
                        "GPU: {gpu} ({})",
                        crate::runtime::compute_monitor::format_vram_mb(vram)
                    ));
                } else {
                    parts.push(format!("GPU: {gpu}"));
                }
            }
            if let Some(cpu) = w
                .capabilities
                .cpu_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parts.push(format!("CPU: {cpu}"));
            }
            if w.telemetry.ram_total_gb > 0.0 {
                parts.push(format!("{:.0}GB RAM", w.telemetry.ram_total_gb));
            }
            let max_slots = super::nodes::effective_max_slots(w);
            parts.push(format!("slots: {}/{max_slots}", w.telemetry.active_slots));
            if let Some(gpu_pct) = w.telemetry.gpu_pct {
                parts.push(format!("gpu: {gpu_pct:.0}%"));
            }
            let avail_agents: Vec<&str> = w
                .capabilities
                .agents
                .iter()
                .filter(|a| a.available)
                .map(|a| a.id.as_str())
                .collect();
            if !avail_agents.is_empty() {
                parts.push(format!("agents: {}", avail_agents.join(", ")));
            }
            if settings
                .node_routing_excluded_nodes
                .iter()
                .any(|id| id.trim().eq_ignore_ascii_case(&w.id))
            {
                parts.push("excluded (no new threads)".to_string());
            }
            lines.push(format!(
                "  - `{}` — {} ({})",
                w.id,
                w.name,
                parts.join(", ")
            ));
        }

        let example = if on_hub { "`node_...`" } else { "`node_...` or `\"local\"`" };
        let named = if on_hub { "" } else { "`\"local\"`, " };
        if !routing_instructions.is_empty() {
            lines.push(format!(
                "- User machine routing instructions (pass the best-matching node's exact ID — e.g. {example} — even if it is currently offline; Roger will automatically evaluate the 2nd-best online machine and ask the user for approval before running elsewhere. Omit `requested_node_id` or pass `\"auto\"` when no rule prefers a specific machine):"
            ));
            lines.push(format!("\"\"\"\n{routing_instructions}\n\"\"\""));
        } else {
            lines.push(format!(
                "- Pass `requested_node_id` ({named}`\"auto\"`, or a `node_...` ID) when the user explicitly requests a specific machine; otherwise omit it or pass `\"auto\"`."
            ));
        }
    }

    let hub = if on_hub {
        state.server.machine_name()
    } else {
        state.server.hub_name()
    };
    if let Some(hub) = hub {
        let which = if on_hub {
            "this Roger, the always-on hub"
        } else {
            "the always-on Roger this one syncs with"
        };
        lines.push(format!(
            "- `hub` is {hub}, {which}. Auto never runs a thread on it. Pass `requested_node_id: \"hub\"` to `task_spawn` only when the user names the hub or {hub}, never because of a routing rule, and check the machine list for what is enabled."
        ));
        if on_hub && settings.local_no_project_work {
            lines.push("- The hub is set to no project work, so `hub` cannot be picked.".to_string());
        }
    }

    lines.extend([
        String::new(),
        "### Orchestrator MCP Tools (`roger-orchestrator`)".to_string(),
        "- Projects: `projects_list`".to_string(),
        "- Threads: `task_spawn`, `task_spawn_subthreads`, `task_group`, `task_promote_worktree`, `task_list`, `task_get`, `task_send`, `task_diff`, `task_read_file`, `task_stop`, `task_cancel`, `task_delete`, `task_block`, `task_unblock`".to_string(),
        "- Cards & Artifacts: `task_decide`, `task_publish_decision`, `task_publish_artifact`".to_string(),
        "- MCP servers: `mcp_setup_open`".to_string(),
        "- Remote workers: `worker_pair_open`".to_string(),
        "- Roger on the user's phone (the mobile site): `phone_app_open`, then give them the link and code it returns. Do not spawn a thread for it.".to_string(),
        "- Models & presets: `models_get`, `models_update`, `models_preset_manage`".to_string(),
        "- Status: `status_get` reads what any thread or Linear issue is doing right now, by id or part of a thread title. When text in a card mentions a thread or a Linear issue, write it as `[Name](status:<id>)` (`[ABC-123](status:ABC-123)` for an issue), which shows a live status; do not write its status in words beside it, because words go stale. Not in Slack or Linear posts, where it shows as a raw link.".to_string(),
        "- Artifact links: when your reply, a card or a document mentions a thread's artifact, link the words the first time they appear, using natural words, not the artifact's title, with the artifact's id, which `task_get` returns: `[the events board](artifact:oart_…)`. A `ref` set on an artifact (`[the events board](artifact:events-board)`) only works in that thread's own cards and documents; reuse it when you publish a newer version. For something not attached to a thread, use a normal web link. Never use an artifact link in Slack or Linear posts, where it shows as a raw link.".to_string(),
        String::new(),
        "### Live Threads".to_string(),
    ]);

    let active_or_recent: Vec<_> = tasks
        .iter()
        .filter(|t| t.status != OrchTaskStatus::Cancelled)
        .take(20)
        .collect();

    if active_or_recent.is_empty() {
        lines.push("No tasks yet. Call `task_spawn` to start one.".to_string());
    } else {
        for task in active_or_recent {
            let proj = task
                .project_id
                .as_deref()
                .and_then(|pid| project_names.get(pid).map(String::as_str))
                .unwrap_or("none");
            let branch = task.branch.as_deref().unwrap_or("none");
            let has_worktree = task
                .worktree_path
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            let slot_part = task
                .routing_slot
                .map(|s| format!(", slot: `{}`", s.as_str()))
                .unwrap_or_default();
            let work_type_part = task
                .work_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|wt| format!(", work_type: `{wt}`"))
                .unwrap_or_default();
            lines.push(format!(
                "- **[{}] {}** (id: `{}`, project: `{}`, branch: `{}`, worktree: `{}`, agent: `{}`, model: `{}`{slot_part}{work_type_part})",
                task.status.as_str(),
                task.title,
                task.id,
                proj,
                branch,
                if has_worktree { "yes" } else { "no" },
                task.agent_id,
                task.model
            ));
            if task.is_blocked() {
                let waiting: Vec<String> = task
                    .waiting_for()
                    .map(|b| format!("“{}” (`{}`)", b.title, b.task_id))
                    .collect();
                lines.push(format!("  Blocked, waiting for: {}", waiting.join(", ")));
            }
            if let Some(ref parent) = task.parent_task_id {
                lines.push(format!("  Sub-thread of: `{parent}`"));
            }
            if !task.latest_summary.trim().is_empty() {
                lines.push(format!(
                    "  Summary: {}",
                    compact_single_line(&task.latest_summary, 220)
                ));
            }
            if let Some(ref act) = task.current_activity {
                lines.push(format!("  Activity: {}", compact_single_line(act, 160)));
            }
            if let Some(ref err) = task.error {
                lines.push(format!("  Error: {}", compact_single_line(err, 180)));
            }
        }
    }

    if let Some(assignments) = super::runner::build_assignments_block(&state.db, None) {
        lines.push(String::new());
        lines.push(assignments);
    }

    if !pending_decisions.is_empty() {
        lines.push(String::new());
        lines.push("### Pending Decisions".to_string());
        for d in pending_decisions.iter().take(15) {
            lines.push(format!(
                "- **{}** (decision_id: `{}`, task_id: `{}`): {}",
                d.title,
                d.id,
                d.task_id,
                compact_single_line(&d.question, 220)
            ));
        }
    }

    let repo_indexes = state.db.list_repo_indexes().unwrap_or_default();
    if let Some(overview) = domain_context::format_indexed_repos_overview(&repo_indexes) {
        lines.push(String::new());
        lines.push(overview);
    }

    lines.join("\n")
}

/// Hydrate fresh SQLite + live in-memory telemetry for a single attached Orchestrator thread item.
pub fn build_thread_context_from_db(
    db: &Database,
    item: &AttachedContextItem,
    live_transcript: Option<&LiveTaskTranscript>,
) -> String {
    let task_id = item.ref_id.trim();
    let task = if !task_id.is_empty() {
        store::get_task(db, task_id).ok().flatten()
    } else {
        None
    };

    let Some(task) = task else {
        let mut fallback = vec![format!(
            "### Attached Thread: {} (task_id: `{}`)",
            item.title,
            if task_id.is_empty() { &item.id } else { task_id }
        )];
        fallback.push(
            "Status: not found in SQLite (the thread may have been deleted). Falling back to attached metadata:"
                .to_string(),
        );
        if !item.subtitle.trim().is_empty() {
            fallback.push(format!("Summary: {}", item.subtitle.trim()));
        }
        if !item.snippet.trim().is_empty() {
            fallback.push(item.snippet.trim().to_string());
        }
        return fallback.join("\n");
    };

    let project_name = task
        .project_id
        .as_deref()
        .and_then(|pid| db.get_project(pid).ok().flatten())
        .map(|p| p.name);
    let branch_label = match (&task.branch, &task.base_branch) {
        (Some(b), Some(base)) if b != base => format!("{b} (base: {base})"),
        (Some(b), _) => b.clone(),
        (None, _) => "none".to_string(),
    };
    let has_worktree = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());

    let mut lines = vec![format!(
        "### Attached Thread: {} (task_id: `{}`)",
        task.title, task.id
    )];

    let mut meta_parts = vec![
        format!("Status: {}", task.status.as_str()),
        format!("Project: {}", project_name.as_deref().unwrap_or("none")),
        format!("Branch: {branch_label}"),
        format!("Worktree: {}", if has_worktree { "yes" } else { "no" }),
        format!("Agent: {} ({})", task.agent_id, task.model),
        format!("Updated: {}", task.updated_at),
    ];
    if task.merge_queued {
        let strat = task.merge_queued_strategy.as_deref().unwrap_or("default");
        meta_parts.push(format!("Merge queued: yes ({strat})"));
    }
    lines.push(meta_parts.join(" | "));

    if !task.goal.trim().is_empty() {
        lines.push(format!("Goal: {}", compact_single_line(&task.goal, 600)));
    }

    let live_activity = live_transcript
        .map(|lt| lt.activity.trim())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            task.current_activity
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    if let Some(act) = live_activity {
        lines.push(format!("Live Activity: {}", compact_single_line(act, 240)));
    }

    if let Some(lt) = live_transcript {
        if !lt.tool_calls.is_empty() {
            let recent_tools: Vec<String> = lt
                .tool_calls
                .iter()
                .rev()
                .take(6)
                .rev()
                .map(|tc| {
                    let st = tc.status.trim();
                    if st.is_empty() {
                        compact_single_line(&tc.title, 80)
                    } else {
                        format!("{} [{}]", compact_single_line(&tc.title, 80), st)
                    }
                })
                .collect();
            lines.push(format!("Active Tool Calls: {}", recent_tools.join("; ")));
        }
        let preview = compact_single_line(&lt.accumulated, 320);
        if !preview.is_empty() {
            lines.push(format!("Live Draft Output: {preview}"));
        }
    }

    if !task.latest_summary.trim().is_empty() {
        lines.push(format!(
            "Latest Summary: {}",
            compact_single_line(&task.latest_summary, 500)
        ));
    }

    if let Some(ref err) = task.error {
        if !err.trim().is_empty() {
            lines.push(format!("Error: {}", compact_single_line(err, 400)));
        }
    }

    let decisions = store::list_decisions(db, Some(&task.id)).unwrap_or_default();
    let pending: Vec<_> = decisions.iter().filter(|d| d.status == "pending").collect();
    let resolved_count = decisions.iter().filter(|d| d.status == "resolved").count();
    if !pending.is_empty() {
        lines.push(format!(
            "\nPending Decisions ({}{}):",
            pending.len(),
            if resolved_count > 0 {
                format!(", {resolved_count} resolved")
            } else {
                String::new()
            }
        ));
        for d in pending.iter().take(5) {
            lines.push(format!(
                "- [{}] **{}** (decision_id: `{}`): {}",
                d.kind,
                d.title,
                d.id,
                compact_single_line(&d.question, 240)
            ));
            if !d.questions.is_empty() {
                for q in d.questions.iter().take(4) {
                    let opts: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
                    if opts.is_empty() {
                        lines.push(format!("  - Q: {}", compact_single_line(&q.prompt, 160)));
                    } else {
                        lines.push(format!(
                            "  - Q: {} (options: {})",
                            compact_single_line(&q.prompt, 140),
                            opts.join(" | ")
                        ));
                    }
                }
            } else if !d.options.is_empty() {
                let opts: Vec<&str> = d.options.iter().map(|o| o.label.as_str()).collect();
                lines.push(format!("  Options: {}", opts.join(" | ")));
            }
        }
    } else if resolved_count > 0 {
        lines.push(format!("Decisions: 0 pending ({resolved_count} resolved)"));
    }

    let artifacts = store::list_artifacts(db, Some(&task.id)).unwrap_or_default();
    if !artifacts.is_empty() {
        lines.push(format!("\nArtifacts ({}):", artifacts.len()));
        for art in artifacts.iter().take(10) {
            let path_part = art
                .path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|p| format!(" (`{p}`)"))
                .unwrap_or_default();
            lines.push(format!("- [{}] {}{}", art.kind, art.title, path_part));
        }
    }

    let messages = store::list_task_messages(db, &task.id).unwrap_or_default();
    if !messages.is_empty() {
        let total = messages.len();
        let start = total.saturating_sub(6);
        lines.push(format!(
            "\nRecent Messages (showing {} of {}):",
            total - start,
            total
        ));
        for msg in &messages[start..] {
            let role = if msg.role == "user" { "User" } else { "Worker" };
            let text = compact_single_line(&msg.content, 300);
            let tool_suffix = if msg.tool_calls.is_empty() {
                String::new()
            } else {
                let names: Vec<String> = msg
                    .tool_calls
                    .iter()
                    .take(4)
                    .map(|tc| compact_single_line(&tc.title, 48))
                    .collect();
                let extra = if msg.tool_calls.len() > 4 {
                    format!(" +{} more", msg.tool_calls.len() - 4)
                } else {
                    String::new()
                };
                format!(" [tools: {}{}]", names.join(", "), extra)
            };
            if !text.is_empty() || !tool_suffix.is_empty() {
                lines.push(format!("- **{role}**: {text}{tool_suffix}"));
            }
        }
    }

    lines.join("\n")
}

/// Build an `<attached_thread_context>` prompt block for any `kind == "thread"` attached context items.
pub async fn build_attached_threads_context_block(
    state: &AppState,
    items: &[AttachedContextItem],
) -> String {
    let thread_items: Vec<&AttachedContextItem> = items
        .iter()
        .filter(|i| i.kind.trim().eq_ignore_ascii_case("thread"))
        .collect();
    if thread_items.is_empty() {
        return String::new();
    }

    let mut sections: Vec<String> = Vec::with_capacity(thread_items.len());
    let mut seen_projects: HashSet<String> = HashSet::new();
    let mut project_ids: Vec<String> = Vec::new();
    for item in thread_items {
        let task_id = item.ref_id.trim();
        let live_transcript = if !task_id.is_empty() {
            if project_ids.len() < 3 {
                if let Some(pid) = store::get_task(&state.db, task_id)
                    .ok()
                    .flatten()
                    .and_then(|t| t.project_id)
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                {
                    if seen_projects.insert(pid.clone()) {
                        project_ids.push(pid);
                    }
                }
            }
            state.orchestrator.get_live_transcript(task_id).await
        } else {
            None
        };
        sections.push(build_thread_context_from_db(
            &state.db,
            item,
            live_transcript.as_ref(),
        ));
    }

    for pid in &project_ids {
        if let Some(domain_map) = domain_context::format_project_domain_context(
            &state.db,
            Some(pid.as_str()),
            DomainContextDetail::Compact,
        ) {
            sections.push(domain_map);
        }
    }

    format!(
        "<attached_thread_context>\n{}\n</attached_thread_context>",
        sections.join("\n\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::store::CreateOrchTaskParams;
    use crate::models::CreateProjectReq;
    use crate::runtime::agent_registry::AgentRegistry;
    use crate::workspace::repo_index::{ProjectRepoIndex, RepoDomainNode};
    use std::path::PathBuf;

    fn make_index(project_id: &str, repo_name: &str, contract: &str) -> ProjectRepoIndex {
        ProjectRepoIndex {
            project_id: project_id.to_string(),
            repo_name: repo_name.to_string(),
            repo_path: format!("/tmp/{repo_name}"),
            structural_hash: "hash".to_string(),
            architecture_summary: format!("{repo_name} architecture summary"),
            domains: vec![RepoDomainNode {
                id: format!("{repo_name}-core"),
                label: format!("{repo_name} Core"),
                layer: "core".to_string(),
                summary: "Owns core domain logic".to_string(),
                globs: vec!["src/**".to_string()],
                entry_points: vec![],
                submodules: vec![],
                contracts: vec![contract.to_string()],
                file_count: 5,
                personal_commits_30d: 3,
                total_commits_30d: 5,
                last_touched_at: None,
                app_id: None,
            }],
            edges: vec![],
            source: "inferred".to_string(),
            total_files: 5,
            indexed_at: "2026-01-01T00:00:00Z".to_string(),
            indexer_version: 3,
            is_monorepo: false,
            apps: vec![],
            app_edges: vec![],
        }
    }

    #[tokio::test]
    async fn orchestrator_and_attached_threads_include_domain_context() {
        let tmp = std::env::temp_dir().join(format!("roger-bus-domain-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);

        let mut projects = Vec::new();
        let mut tasks = Vec::new();
        for i in 1..=4 {
            let repo_dir = tmp.join(format!("repo-{i}"));
            std::fs::create_dir_all(&repo_dir).unwrap();
            let proj = state
                .db
                .create_project(CreateProjectReq {
                    name: format!("Repo{i}"),
                    description: String::new(),
                    path: Some(PathBuf::from(&repo_dir).to_string_lossy().to_string()),
                    github: None,
                    color: "#3b82f6".into(),
                    default_use_worktree: Some(true),
                    auto_push_on_merge: None,
                    linear_team_keys: None,
                    linear_project_ids: None,
                    ticket_prefix: None,
                    run_commands: None,
                    default_node_id: None,
                    ..Default::default()
                })
                .unwrap();
            state
                .db
                .upsert_repo_index(&make_index(&proj.id, &proj.name, &format!("type: Contract{i}")))
                .unwrap();
            let task = store::create_task(
                &state.db,
                CreateOrchTaskParams {
                    title: format!("Task {i}"),
                    goal: "Inspect domain".into(),
                    project_id: Some(proj.id.clone()),
                    agent_id: "agy".into(),
                    model: "gemini-4-neon-high".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            projects.push(proj);
            tasks.push(task);
        }

        let orch_ctx = build_orchestrator_context_block(&state).await;
        assert!(orch_ctx.contains(domain_context::DISPATCHER_DOMAIN_GUIDANCE));
        assert!(orch_ctx.contains(domain_context::DISPATCHER_DELEGATION_DOMAIN_GUIDANCE));
        assert!(orch_ctx.contains("### Indexed Repositories"));
        assert!(orch_ctx.contains("Key contracts: type: Contract1"));

        let items: Vec<AttachedContextItem> = [0, 0, 1, 2, 3]
            .into_iter()
            .map(|idx| AttachedContextItem {
                id: format!("thread:{}-{idx}", tasks[idx].id),
                kind: "thread".into(),
                ref_id: tasks[idx].id.clone(),
                title: tasks[idx].title.clone(),
                subtitle: String::new(),
                url: None,
                snippet: String::new(),
                metadata: None,
            })
            .collect();
        let attached = build_attached_threads_context_block(&state, &items).await;
        assert_eq!(attached.matches("### Repository Domain Map: Repo1").count(), 1);
        assert!(attached.contains("### Repository Domain Map: Repo2"));
        assert!(attached.contains("### Repository Domain Map: Repo3"));
        assert!(!attached.contains("### Repository Domain Map: Repo4"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn orchestrator_context_renders_remote_machines_and_routing_instructions() {
        use crate::models::{NodeRoutingMode, PatchSettingsReq};
        use crate::worker::protocol::{
            WorkerAgentCapability, WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus,
            WorkerTelemetry,
        };

        let tmp = std::env::temp_dir().join(format!("roger-bus-nodes-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);

        let empty_ctx = build_orchestrator_context_block(&state).await;
        assert!(!empty_ctx.contains("### Remote Machines & Node Routing"));

        state
            .db
            .insert_worker_node(&WorkerNodeRecord {
                id: "node_gpu_box".to_string(),
                name: "Omarchy GPU".to_string(),
                tailscale_url: "https://omarchy.ts.net".to_string(),
                token_secret_key: "worker/node_gpu_box/token".to_string(),
                enabled: true,
                auto_sync_configs: true,
                no_project_work: false,
                routing_priority: 10,
                max_slots_override: Some(4),
                status: WorkerNodeStatus::Online,
                capabilities: WorkerCapabilities {
                    agents: vec![
                        WorkerAgentCapability {
                            id: "claude".to_string(),
                            available: true,
                            version: None,
                            logged_in: true,
                            problem: None,
                        },
                        WorkerAgentCapability {
                            id: "codex".to_string(),
                            available: false,
                            version: None,
                            logged_in: false,
                            problem: None,
                        },
                    ],
                    max_concurrent_tasks: 2,
                    os: Some("linux".to_string()),
                    arch: Some("x86_64".to_string()),
                    cpu_model: Some("Ryzen 9 7950X".to_string()),
                    gpu_model: Some("RTX 4090".to_string()),
                    gpu_vram_mb: Some(24576),
                    ..Default::default()
                },
                telemetry: WorkerTelemetry {
                    gpu_pct: Some(37.4),
                    ram_total_gb: 64.0,
                    active_slots: 1,
                    ..Default::default()
                },
                synced_config_hash: None,
                synced_config_at: None,
                last_seen_at: None,
                last_error: None,
                created_at: "2026-01-01T00:00:00Z".to_string(),
                updated_at: "2026-01-01T00:00:00Z".to_string(),
            })
            .unwrap();

        let workers_only_ctx = build_orchestrator_context_block(&state).await;
        let routing_idx = workers_only_ctx
            .find("### Remote Machines & Node Routing")
            .expect("routing section should be present");
        let tools_idx = workers_only_ctx
            .find("### Orchestrator MCP Tools (`roger-orchestrator`)")
            .expect("tools section should be present");
        assert!(routing_idx < tools_idx);
        assert!(workers_only_ctx.contains("- Auto routing mode: `balanced`"));
        assert!(workers_only_ctx.contains("- `local` — This machine ("));
        assert!(workers_only_ctx.contains(
            "- `node_gpu_box` — Omarchy GPU (online, linux/x86_64, GPU: RTX 4090 (24GB), CPU: Ryzen 9 7950X, 64GB RAM, slots: 1/4, gpu: 37%, agents: claude)"
        ));
        assert!(workers_only_ctx.contains(
            "- Pass `requested_node_id` (`\"local\"`, `\"auto\"`, or a `node_...` ID) when the user explicitly requests a specific machine"
        ));

        state
            .db
            .patch_settings(PatchSettingsReq {
                node_routing_mode: Some(NodeRoutingMode::PreferWorkers),
                node_routing_instructions: Some(
                    "  Send 3D and Blender work to Omarchy GPU.  ".to_string(),
                ),
                ..Default::default()
            })
            .unwrap();

        let with_instructions_ctx = build_orchestrator_context_block(&state).await;
        assert!(with_instructions_ctx.contains("- Auto routing mode: `prefer_workers`"));
        assert!(with_instructions_ctx.contains("- User machine routing instructions (pass the best-matching node's exact ID"));
        assert!(with_instructions_ctx.contains("\"\"\"\nSend 3D and Blender work to Omarchy GPU.\n\"\"\""));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
