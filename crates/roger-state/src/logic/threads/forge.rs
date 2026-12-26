use super::crew::CrewIdentity;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgePhase {
    #[default]
    Idle,
    Forging,
    Deploying,
    Retracting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForgeDeployItem {
    pub task_id: String,
    pub identity: CrewIdentity,
    pub target_radius: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForgeEvent {
    SetForging {
        forging: bool,
        reduced_motion: bool,
    },
    DispatchStarted,
    TasksSpawned {
        items: Vec<ForgeDeployItem>,
        reduced_motion: bool,
    },
    TasksRemoved {
        task_ids: Vec<String>,
    },
    DeployReleased {
        deploy_seq: u64,
        task_id: String,
    },
    DeployFinished {
        deploy_seq: u64,
    },
    RetractFinished {
        gantry_seq: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeEffect {
    ScheduleDeploy {
        deploy_seq: u64,
        task_id: String,
        from_idle: bool,
    },
    ScheduleRetract {
        gantry_seq: u64,
    },
    EmitReleasePop {
        task_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeployTimings {
    pub release_ms: i64,
    pub stage_ms: i64,
}

/// Timing when the gantry is already engaged, by forging or by an earlier deploy.
pub const FORGE_DEPLOY_TIMINGS: DeployTimings = DeployTimings {
    release_ms: 400,
    stage_ms: 580,
};
/// Timing when a thread spawns straight from idle, which includes the gantry entry.
pub const FORGE_IDLE_DEPLOY_TIMINGS: DeployTimings = DeployTimings {
    release_ms: 540,
    stage_ms: 720,
};
pub const FORGE_RETRACT_MS: i64 = 260;

pub fn deploy_timings(from_idle: bool) -> DeployTimings {
    if from_idle {
        FORGE_IDLE_DEPLOY_TIMINGS
    } else {
        FORGE_DEPLOY_TIMINGS
    }
}

/// The gantry that builds new robots while a prompt is dispatched, then releases them onto orbit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ForgeState {
    pub phase: ForgePhase,
    /// Goes up only when rising from idle, so one gantry stays mounted for a whole session.
    pub gantry_seq: u64,
    /// Goes up for each deployed robot, so each stamp plays from its start.
    pub deploy_seq: u64,
    pub current_deploy: Option<ForgeDeployItem>,
    pub deploy_from_idle: bool,
    pub deploy_queue: VecDeque<ForgeDeployItem>,
    /// Threads not yet released, which are hidden on the orbit.
    pub held_task_ids: Vec<String>,
    /// why: stops the gantry from forging again while Roger only finishes its closing message.
    pub spawned_in_current_wave: bool,
    pub is_forging_input: bool,
}

impl ForgeState {
    pub fn apply(&mut self, event: ForgeEvent) -> Option<ForgeEffect> {
        match event {
            ForgeEvent::SetForging { forging, .. } if forging == self.is_forging_input => None,
            ForgeEvent::SetForging { forging: true, .. } | ForgeEvent::DispatchStarted => {
                self.enter_forging_wave();
                None
            }
            ForgeEvent::SetForging { reduced_motion, .. } => self.stop_forging(reduced_motion),
            ForgeEvent::TasksSpawned {
                items,
                reduced_motion,
            } => self.spawn(items, reduced_motion),
            ForgeEvent::TasksRemoved { task_ids } => self.remove(&task_ids),
            ForgeEvent::DeployReleased {
                deploy_seq,
                task_id,
            } => self.release(deploy_seq, task_id),
            ForgeEvent::DeployFinished { deploy_seq } => {
                if self.phase != ForgePhase::Deploying || self.deploy_seq != deploy_seq {
                    return None;
                }
                if let Some(done) = self.current_deploy.take() {
                    self.held_task_ids.retain(|id| *id != done.task_id);
                }
                self.deploy_next_or_leave()
            }
            ForgeEvent::RetractFinished { gantry_seq } => {
                if self.phase == ForgePhase::Retracting && self.gantry_seq == gantry_seq {
                    self.rest(ForgePhase::Idle);
                }
                None
            }
        }
    }

    fn rest(&mut self, phase: ForgePhase) {
        self.phase = phase;
        self.current_deploy = None;
        self.deploy_from_idle = false;
    }

    fn enter_forging_wave(&mut self) {
        if self.phase == ForgePhase::Idle {
            self.gantry_seq += 1;
        }
        if self.phase != ForgePhase::Deploying {
            self.rest(ForgePhase::Forging);
        }
        self.spawned_in_current_wave = false;
        self.is_forging_input = true;
    }

    fn stop_forging(&mut self, reduced_motion: bool) -> Option<ForgeEffect> {
        self.spawned_in_current_wave = false;
        self.is_forging_input = false;
        if self.phase != ForgePhase::Forging {
            return None;
        }
        if reduced_motion {
            self.rest(ForgePhase::Idle);
            return None;
        }
        Some(self.retract())
    }

    fn retract(&mut self) -> ForgeEffect {
        self.rest(ForgePhase::Retracting);
        ForgeEffect::ScheduleRetract {
            gantry_seq: self.gantry_seq,
        }
    }

    fn deploy(&mut self, item: ForgeDeployItem, from_idle: bool) -> ForgeEffect {
        self.phase = ForgePhase::Deploying;
        self.deploy_seq += 1;
        self.deploy_from_idle = from_idle;
        let task_id = item.task_id.clone();
        self.current_deploy = Some(item);
        ForgeEffect::ScheduleDeploy {
            deploy_seq: self.deploy_seq,
            task_id,
            from_idle,
        }
    }

    fn deploy_next_or_leave(&mut self) -> Option<ForgeEffect> {
        if let Some(next) = self.deploy_queue.pop_front() {
            return Some(self.deploy(next, false));
        }
        if self.is_forging_input && !self.spawned_in_current_wave {
            self.rest(ForgePhase::Forging);
            return None;
        }
        Some(self.retract())
    }

    fn is_known(&self, task_id: &str) -> bool {
        self.held_task_ids.iter().any(|id| id == task_id)
            || self
                .current_deploy
                .iter()
                .chain(&self.deploy_queue)
                .any(|item| item.task_id == task_id)
    }

    fn spawn(&mut self, items: Vec<ForgeDeployItem>, reduced_motion: bool) -> Option<ForgeEffect> {
        let mut fresh: VecDeque<ForgeDeployItem> = VecDeque::new();
        for item in items {
            let is_repeated = fresh.iter().any(|other| other.task_id == item.task_id);
            if !is_repeated && !self.is_known(&item.task_id) {
                fresh.push_back(item);
            }
        }
        if fresh.is_empty() {
            return None;
        }
        self.spawned_in_current_wave |= self.is_forging_input;

        if reduced_motion {
            let phase = match self.phase {
                ForgePhase::Deploying => ForgePhase::Deploying,
                _ => ForgePhase::Idle,
            };
            self.rest(phase);
            self.deploy_queue.clear();
            self.held_task_ids.clear();
            return None;
        }

        self.held_task_ids
            .extend(fresh.iter().map(|item| item.task_id.clone()));
        if self.phase == ForgePhase::Deploying {
            self.deploy_queue.extend(fresh);
            return None;
        }
        let first = fresh.pop_front()?;
        self.deploy_queue.extend(fresh);
        let from_idle = self.phase == ForgePhase::Idle;
        if from_idle {
            self.gantry_seq += 1;
        }
        Some(self.deploy(first, from_idle))
    }

    fn release(&mut self, deploy_seq: u64, task_id: String) -> Option<ForgeEffect> {
        let is_current = self.phase == ForgePhase::Deploying
            && self.deploy_seq == deploy_seq
            && self
                .current_deploy
                .as_ref()
                .is_some_and(|item| item.task_id == task_id);
        if !is_current || !self.held_task_ids.contains(&task_id) {
            return None;
        }
        self.held_task_ids.retain(|id| *id != task_id);
        Some(ForgeEffect::EmitReleasePop { task_id })
    }

    fn remove(&mut self, task_ids: &[String]) -> Option<ForgeEffect> {
        self.held_task_ids.retain(|id| !task_ids.contains(id));
        self.deploy_queue
            .retain(|item| !task_ids.contains(&item.task_id));
        let is_deploying_removed = self.phase == ForgePhase::Deploying
            && self
                .current_deploy
                .as_ref()
                .is_some_and(|item| task_ids.contains(&item.task_id));
        if is_deploying_removed {
            self.deploy_next_or_leave()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::crew::{
        resolve_crew_identities, CrewIdentities, INNER_RADIUS_SINGLE, OUTER_RADIUS_DUAL,
    };
    use super::*;

    fn item(task_id: &str) -> ForgeDeployItem {
        ForgeDeployItem {
            task_id: task_id.into(),
            identity: resolve_crew_identities(&[task_id], &CrewIdentities::new())[task_id],
            target_radius: INNER_RADIUS_SINGLE,
        }
    }

    fn set_forging(forging: bool) -> ForgeEvent {
        ForgeEvent::SetForging {
            forging,
            reduced_motion: false,
        }
    }

    fn spawned(items: Vec<ForgeDeployItem>) -> ForgeEvent {
        ForgeEvent::TasksSpawned {
            items,
            reduced_motion: false,
        }
    }

    fn released(deploy_seq: u64, task_id: &str) -> ForgeEvent {
        ForgeEvent::DeployReleased {
            deploy_seq,
            task_id: task_id.into(),
        }
    }

    fn removed(task_id: &str) -> ForgeEvent {
        ForgeEvent::TasksRemoved {
            task_ids: vec![task_id.into()],
        }
    }

    fn schedule_deploy(deploy_seq: u64, task_id: &str, from_idle: bool) -> Option<ForgeEffect> {
        Some(ForgeEffect::ScheduleDeploy {
            deploy_seq,
            task_id: task_id.into(),
            from_idle,
        })
    }

    fn schedule_retract(gantry_seq: u64) -> Option<ForgeEffect> {
        Some(ForgeEffect::ScheduleRetract { gantry_seq })
    }

    fn forging() -> ForgeState {
        let mut state = ForgeState::default();
        assert_eq!(state.apply(set_forging(true)), None);
        state
    }

    fn current(state: &ForgeState) -> Option<&str> {
        state
            .current_deploy
            .as_ref()
            .map(|item| item.task_id.as_str())
    }

    fn queued(state: &ForgeState) -> Vec<&str> {
        state
            .deploy_queue
            .iter()
            .map(|item| item.task_id.as_str())
            .collect()
    }

    #[test]
    fn one_gantry_stays_mounted_from_forging_to_idle() {
        let mut state = forging();
        assert_eq!(state.phase, ForgePhase::Forging);
        assert_eq!(state.gantry_seq, 1);
        assert!(state.held_task_ids.is_empty());

        assert_eq!(
            state.apply(spawned(vec![item("task-1")])),
            schedule_deploy(1, "task-1", false)
        );
        assert_eq!(state.phase, ForgePhase::Deploying);
        assert_eq!((state.gantry_seq, state.deploy_seq), (1, 1));
        assert!(!state.deploy_from_idle);
        assert_eq!(current(&state), Some("task-1"));
        assert_eq!(state.held_task_ids, ["task-1"]);
        assert!(state.spawned_in_current_wave);

        assert_eq!(
            state.apply(released(1, "task-1")),
            Some(ForgeEffect::EmitReleasePop {
                task_id: "task-1".into()
            })
        );
        assert_eq!(state.phase, ForgePhase::Deploying);
        assert!(state.held_task_ids.is_empty());

        // why: Roger still streams its closing message here, which must not start the forge again.
        let finished = ForgeEvent::DeployFinished { deploy_seq: 1 };
        assert_eq!(state.apply(finished), schedule_retract(1));
        assert_eq!(state.phase, ForgePhase::Retracting);
        assert_eq!(state.current_deploy, None);

        assert_eq!(
            state.apply(ForgeEvent::RetractFinished { gantry_seq: 1 }),
            None
        );
        assert_eq!(state.phase, ForgePhase::Idle);

        assert_eq!(state.apply(set_forging(false)), None);
        assert_eq!(state.phase, ForgePhase::Idle);
        assert!(!state.spawned_in_current_wave);
    }

    #[test]
    fn retracts_when_the_prompt_finishes_without_spawning_a_thread() {
        let mut state = forging();
        assert_eq!(state.apply(set_forging(false)), schedule_retract(1));
        assert_eq!(state.phase, ForgePhase::Retracting);
        assert!(state.held_task_ids.is_empty());
        assert_eq!(state.current_deploy, None);
        assert_eq!(
            state.apply(ForgeEvent::RetractFinished { gantry_seq: 1 }),
            None
        );
        assert_eq!(state.phase, ForgePhase::Idle);
    }

    #[test]
    fn several_threads_deploy_one_after_another_from_the_same_gantry() {
        let mut state = forging();
        state.apply(spawned(vec![item("task-1"), item("task-2")]));
        assert_eq!((state.gantry_seq, state.deploy_seq), (1, 1));
        assert_eq!(current(&state), Some("task-1"));
        assert_eq!(queued(&state), ["task-2"]);
        assert_eq!(state.held_task_ids, ["task-1", "task-2"]);

        let outer = ForgeDeployItem {
            target_radius: OUTER_RADIUS_DUAL,
            ..item("task-3")
        };
        assert_eq!(state.apply(spawned(vec![outer])), None);
        assert_eq!(queued(&state), ["task-2", "task-3"]);
        assert_eq!(state.held_task_ids, ["task-1", "task-2", "task-3"]);

        state.apply(released(1, "task-1"));
        assert_eq!(state.held_task_ids, ["task-2", "task-3"]);
        let finished = |deploy_seq| ForgeEvent::DeployFinished { deploy_seq };
        assert_eq!(
            state.apply(finished(1)),
            schedule_deploy(2, "task-2", false)
        );
        assert_eq!(state.phase, ForgePhase::Deploying);
        assert_eq!((state.gantry_seq, state.deploy_seq), (1, 2));
        assert_eq!(current(&state), Some("task-2"));
        assert_eq!(queued(&state), ["task-3"]);

        state.apply(released(2, "task-2"));
        assert_eq!(
            state.apply(finished(2)),
            schedule_deploy(3, "task-3", false)
        );
        assert_eq!(current(&state), Some("task-3"));
        assert!(state.deploy_queue.is_empty());

        state.apply(released(3, "task-3"));
        assert!(state.held_task_ids.is_empty());
        assert_eq!(state.apply(finished(3)), schedule_retract(1));
        assert_eq!(state.phase, ForgePhase::Retracting);
    }

    #[test]
    fn spawning_a_known_thread_again_changes_nothing() {
        let mut state = forging();
        state.apply(spawned(vec![item("task-1"), item("task-1")]));
        assert!(state.deploy_queue.is_empty());
        let before = state.clone();
        assert_eq!(state.apply(spawned(vec![item("task-1")])), None);
        assert_eq!(state, before);
    }

    #[test]
    fn a_new_prompt_forges_again_and_ignores_the_stale_retract_timer() {
        let mut state = forging();
        state.apply(spawned(vec![item("task-1")]));
        state.apply(released(1, "task-1"));
        state.apply(ForgeEvent::DeployFinished { deploy_seq: 1 });
        assert_eq!(state.phase, ForgePhase::Retracting);

        assert_eq!(state.apply(ForgeEvent::DispatchStarted), None);
        assert_eq!(state.phase, ForgePhase::Forging);
        assert_eq!(state.gantry_seq, 1);
        assert!(!state.spawned_in_current_wave);

        state.apply(ForgeEvent::RetractFinished { gantry_seq: 1 });
        assert_eq!(state.phase, ForgePhase::Forging);
    }

    #[test]
    fn a_new_prompt_during_a_deploy_forges_after_the_release() {
        let mut state = forging();
        state.apply(spawned(vec![item("task-1")]));
        state.apply(ForgeEvent::DispatchStarted);
        assert_eq!(state.phase, ForgePhase::Deploying);
        assert!(!state.spawned_in_current_wave);

        state.apply(released(1, "task-1"));
        assert_eq!(
            state.apply(ForgeEvent::DeployFinished { deploy_seq: 1 }),
            None
        );
        assert_eq!(state.phase, ForgePhase::Forging);
        assert_eq!(state.gantry_seq, 1);
    }

    #[test]
    fn spawning_from_idle_uses_the_longer_timings() {
        let mut state = ForgeState::default();
        assert_eq!(
            state.apply(spawned(vec![item("task-x")])),
            schedule_deploy(1, "task-x", true)
        );
        assert_eq!(state.phase, ForgePhase::Deploying);
        assert!(state.deploy_from_idle);
        assert_eq!(state.gantry_seq, 1);
        assert_eq!(
            deploy_timings(false),
            DeployTimings {
                release_ms: 400,
                stage_ms: 580
            }
        );
        assert_eq!(
            deploy_timings(true),
            DeployTimings {
                release_ms: 540,
                stage_ms: 720
            }
        );
    }

    #[test]
    fn removing_a_deploying_thread_deploys_the_next_one_or_retracts() {
        let mut state = forging();
        state.apply(spawned(vec![item("task-1"), item("task-2")]));

        assert_eq!(
            state.apply(removed("task-1")),
            schedule_deploy(2, "task-2", false)
        );
        assert_eq!(state.phase, ForgePhase::Deploying);
        assert_eq!(current(&state), Some("task-2"));
        assert_eq!(state.held_task_ids, ["task-2"]);

        assert_eq!(state.apply(removed("task-2")), schedule_retract(1));
        assert_eq!(state.phase, ForgePhase::Retracting);
        assert_eq!(state.current_deploy, None);
        assert!(state.held_task_ids.is_empty());
    }

    #[test]
    fn reduced_motion_holds_no_robots_and_goes_straight_to_idle() {
        let mut state = forging();
        let spawn = ForgeEvent::TasksSpawned {
            items: vec![item("task-rm")],
            reduced_motion: true,
        };
        assert_eq!(state.apply(spawn), None);
        assert_eq!(state.phase, ForgePhase::Idle);
        assert!(state.held_task_ids.is_empty());

        let mut state = forging();
        let stop = ForgeEvent::SetForging {
            forging: false,
            reduced_motion: true,
        };
        assert_eq!(state.apply(stop), None);
        assert_eq!(state.phase, ForgePhase::Idle);
    }
}
