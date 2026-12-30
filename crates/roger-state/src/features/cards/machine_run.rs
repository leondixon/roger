use super::OnSuccess;
use crate::logic::threads::subthreads::{subthread_state, SubthreadState};
use crate::{AppState, BackendEffect};
use roger_core::MachineRunAction;
use roger_protocol::{
    ApiCommand, MachineRun, MachineRunPhase, MachineRunTarget, OrchTask, StartMachineRunBody,
    TaskCommand,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub struct MachineRunCards {
    unticked: HashMap<String, HashSet<String>>,
    confirming_close: HashSet<String>,
}

pub fn machine_run_card_id(task_id: &str) -> String {
    format!("machines:{task_id}")
}

impl AppState {
    pub fn machine_run_thread(&self, target: &MachineRunTarget) -> Option<&OrchTask> {
        self.task_by_id(target.task_id.as_deref()?)
    }

    pub fn machines_working(&self, run: &MachineRun) -> usize {
        run.machines
            .iter()
            .filter_map(|target| self.machine_run_thread(target))
            .filter(|task| {
                matches!(
                    subthread_state(task),
                    SubthreadState::Updating | SubthreadState::Asking
                )
            })
            .count()
    }

    pub fn machine_run_ticked(&self, task_id: &str, target: &MachineRunTarget) -> bool {
        target.ready
            && !self
                .features
                .cards
                .machine_runs
                .unticked
                .get(task_id)
                .is_some_and(|unticked| unticked.contains(&target.node_id))
    }

    pub fn machine_run_picks(&self, task_id: &str) -> Vec<String> {
        let run = self
            .task_by_id(task_id)
            .and_then(|task| task.machine_run.as_ref());
        run.into_iter()
            .flat_map(|run| &run.machines)
            .filter(|target| self.machine_run_ticked(task_id, target))
            .map(|target| target.node_id.clone())
            .collect()
    }

    pub fn machine_run_confirming_close(&self, task_id: &str) -> bool {
        self.features
            .cards
            .machine_runs
            .confirming_close
            .contains(task_id)
    }

    fn start_machine_run(&self, task_id: &str) -> TaskCommand {
        TaskCommand::StartMachineRun {
            task_id: task_id.to_string(),
            body: StartMachineRunBody {
                node_ids: self.machine_run_picks(task_id),
            },
        }
    }

    pub fn machine_run_starting(&self, task_id: &str) -> bool {
        self.is_loading(self.start_machine_run(task_id))
    }

    pub fn machine_run_busy_on(&self, task_id: &str, node_id: &str) -> bool {
        self.is_loading(TaskCommand::RunOnMachine {
            task_id: task_id.to_string(),
            node_id: node_id.to_string(),
        })
    }

    pub fn machine_run_leaving(&self, task_id: &str) -> bool {
        self.is_loading(cancel(task_id)) || self.is_loading(close(task_id))
    }

    pub(crate) fn dismiss_machine_run(&mut self, task_id: &str) -> Option<BackendEffect> {
        let run = self.task_by_id(task_id)?.machine_run.as_ref()?;
        let action = match run.phase {
            MachineRunPhase::Confirming => MachineRunAction::Cancel,
            MachineRunPhase::Started if self.machines_working(run) > 0 => {
                MachineRunAction::ConfirmClose(true)
            }
            MachineRunPhase::Started => MachineRunAction::Close,
        };
        self.apply_machine_run(task_id, action)
    }

    pub(crate) fn apply_machine_run(
        &mut self,
        task_id: &str,
        action: MachineRunAction,
    ) -> Option<BackendEffect> {
        let task = self.task_by_id(task_id)?;
        let run = task.machine_run.clone()?;
        let title = task.title.clone();
        match action {
            MachineRunAction::Toggle(node_id) => {
                if self.machine_run_starting(task_id) {
                    return None;
                }
                let unticked = self
                    .features
                    .cards
                    .machine_runs
                    .unticked
                    .entry(task_id.to_string())
                    .or_default();
                if !unticked.remove(&node_id) {
                    unticked.insert(node_id);
                }
                None
            }
            MachineRunAction::Start => {
                let picks = self.machine_run_picks(task_id).len();
                if picks == 0 || run.phase != MachineRunPhase::Confirming {
                    return None;
                }
                self.request_then(
                    self.start_machine_run(task_id),
                    OnSuccess::notice(format!("Running on {}", count_machines(picks))),
                )
            }
            MachineRunAction::Cancel => {
                if run.phase != MachineRunPhase::Confirming || self.machine_run_starting(task_id) {
                    return None;
                }
                self.request_then(
                    cancel(task_id),
                    OnSuccess::notice(format!("Cancelled “{title}”. Nothing ran.")),
                )
            }
            MachineRunAction::RunOn(node_id) => {
                let name = run.machines.iter().find(|m| m.node_id == node_id)?;
                let notice = format!("Running on {}", name.name);
                self.request_then(
                    TaskCommand::RunOnMachine {
                        task_id: task_id.to_string(),
                        node_id,
                    },
                    OnSuccess::notice(notice),
                )
            }
            MachineRunAction::ConfirmClose(confirming) => {
                let asked = &mut self.features.cards.machine_runs.confirming_close;
                if confirming {
                    asked.insert(task_id.to_string());
                } else {
                    asked.remove(task_id);
                }
                None
            }
            MachineRunAction::Close => {
                if self.machines_working(&run) > 0 && !self.machine_run_confirming_close(task_id) {
                    return self.apply_machine_run(task_id, MachineRunAction::ConfirmClose(true));
                }
                self.features
                    .cards
                    .machine_runs
                    .confirming_close
                    .remove(task_id);
                self.request_then(
                    close(task_id),
                    OnSuccess::notice(format!("Closed “{title}”")),
                )
            }
        }
    }
}

fn cancel(task_id: &str) -> ApiCommand {
    TaskCommand::Delete {
        task_id: task_id.to_string(),
    }
    .into()
}

fn close(task_id: &str) -> ApiCommand {
    TaskCommand::Accept {
        task_id: task_id.to_string(),
        body: None,
    }
    .into()
}

pub fn count_machines(count: usize) -> String {
    match count {
        1 => "1 machine".to_string(),
        _ => format!("{count} machines"),
    }
}
