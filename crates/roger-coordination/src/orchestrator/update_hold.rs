use crate::runtime::compute_monitor::ComputeMonitor;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;

pub const HUB_UPDATE_WAIT_REASON: &str = "Waiting for this hub to update";
const WORKER_UPDATE_WAIT_SUFFIX: &str = " is waiting to update";
pub(crate) const HELD_MERGE_WAIT: Duration = Duration::from_secs(20);
pub(crate) const HELD_MERGE_ERROR: &str = "This hub is waiting to update. Try again in a moment.";

pub(crate) fn worker_update_wait_reason(worker_name: &str) -> String {
    format!("{worker_name}{WORKER_UPDATE_WAIT_SUFFIX}")
}

pub(crate) fn is_update_wait(reason: &str) -> bool {
    reason == HUB_UPDATE_WAIT_REASON || reason.ends_with(WORKER_UPDATE_WAIT_SUFFIX)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UpdateHold {
    #[default]
    None,
    LocalStarts,
    Everything,
}

impl UpdateHold {
    pub fn holds(self, local: bool) -> bool {
        match self {
            Self::None => false,
            Self::LocalStarts => local,
            Self::Everything => true,
        }
    }
}

pub struct LocalTurn(Arc<AtomicUsize>);

impl Drop for LocalTurn {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

type MergeRuns = Arc<Mutex<HashMap<String, bool>>>;

fn lock(runs: &MergeRuns) -> MutexGuard<'_, HashMap<String, bool>> {
    runs.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct MergeRun {
    runs: MergeRuns,
    task_id: String,
}

impl Drop for MergeRun {
    fn drop(&mut self) {
        lock(&self.runs).remove(&self.task_id);
    }
}

#[derive(Clone)]
pub(super) struct UpdateGate {
    hold: Arc<watch::Sender<UpdateHold>>,
    chat_turns: Arc<AtomicUsize>,
    merge_runs: MergeRuns,
    queue: Option<Arc<ComputeMonitor>>,
}

impl UpdateGate {
    pub(super) fn new() -> Self {
        Self {
            hold: Arc::new(watch::channel(UpdateHold::None).0),
            chat_turns: Default::default(),
            merge_runs: Default::default(),
            queue: None,
        }
    }

    pub(super) fn wake_on_lift(&mut self, queue: Arc<ComputeMonitor>) {
        self.queue = Some(queue);
    }

    pub(super) fn set(&self, hold: UpdateHold) {
        if self.hold.send_replace(hold) != hold {
            if let Some(queue) = &self.queue {
                queue.notify_change();
            }
        }
    }

    pub(super) fn get(&self) -> UpdateHold {
        *self.hold.borrow()
    }

    pub(super) async fn released(&self, local: bool) {
        let mut hold = self.hold.subscribe();
        while hold.borrow_and_update().holds(local) {
            if hold.changed().await.is_err() {
                return;
            }
        }
    }

    pub(super) async fn begin_local_turn(&self) -> LocalTurn {
        loop {
            self.released(true).await;
            self.chat_turns.fetch_add(1, Ordering::SeqCst);
            let turn = LocalTurn(self.chat_turns.clone());
            // why: the hold may have been set between the wait and the count.
            if !self.get().holds(true) {
                return turn;
            }
        }
    }

    pub(super) fn chat_turns(&self) -> usize {
        self.chat_turns.load(Ordering::SeqCst)
    }

    pub(super) async fn begin_merge_run(&self, task_id: &str) -> MergeRun {
        loop {
            self.released(false).await;
            lock(&self.merge_runs).insert(task_id.to_string(), false);
            let run = MergeRun {
                runs: self.merge_runs.clone(),
                task_id: task_id.to_string(),
            };
            if !self.get().holds(false) {
                return run;
            }
        }
    }

    pub(super) fn set_merge_run_waiting(&self, task_id: &str, waiting: bool) {
        if let Some(entry) = lock(&self.merge_runs).get_mut(task_id) {
            *entry = waiting;
        }
    }

    // why: a gate waiting for a worker can wait for hours, and is run again after a restart.
    pub(super) fn has_merge_run(&self) -> bool {
        lock(&self.merge_runs).values().any(|waiting| !waiting)
    }
}
