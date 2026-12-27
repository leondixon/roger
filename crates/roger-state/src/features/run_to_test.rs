use crate::features::review::ReviewFacts;
use crate::logic::threads::task_run_helpers::{
    is_task_run_eligible, needs_run_confirmation, pick_primary_run_target, TaskRunEligibility,
};
use crate::{ApiError, AppState, BackendEffect};
use roger_core::RunToTestAction;
use roger_protocol::{
    ApiCommand, OrchTask, ResolvedRunTarget, RunCommand, StartTaskTestRunBody,
    TaskTestRun,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;

const START_FAILED: &str = "Failed to start run command";
const RESTART_FAILED: &str = "Failed to restart run command";

pub fn run_command_field(task_id: &str) -> String {
    format!("run-command:{task_id}")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunCard {
    pub confirming: Option<ResolvedRunTarget>,
    pub remember: bool,
    pub error: Option<String>,
    starting: Option<String>,
    dismissed: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunToTestState {
    pub cards: HashMap<String, RunCard>,
    loaded: HashMap<String, String>,
}

impl AppState {
    pub fn run_card(&self, task_id: &str) -> Option<&RunCard> {
        self.features.run_to_test.cards.get(task_id)
    }

    pub fn run_targets(&self, task_id: &str) -> &[ResolvedRunTarget] {
        let known = self.features.inspector.run_targets.get(task_id);
        known.map_or(&[], |known| &known.targets)
    }

    pub fn run_eligible(&self, task: &OrchTask, facts: &ReviewFacts) -> bool {
        is_task_run_eligible(TaskRunEligibility {
            has_repo: facts.has_repo,
            is_push_failed_card: facts.push_failed,
            is_untracked_card: facts.untracked,
            is_read_only_card: facts.read_only,
            run_target_count: self.run_targets(&task.id).len().max(task.run_targets.len()),
        })
    }

    pub fn run_starting(&self, task_id: &str) -> bool {
        self.is_loading(RunCommand::Start {
            task_id: task_id.to_string(),
            body: StartTaskTestRunBody::default(),
        })
    }

    /// why: a command that exits is only reported by its terminal, not by the run record.
    pub fn card_run(&self, task_id: &str) -> Option<Cow<'_, TaskTestRun>> {
        let run = self.features.inspector.runs.get(task_id)?;
        let session = self.features.terminal.sessions.get(&run.terminal_id);
        Some(match session.filter(|session| session.exited) {
            Some(session) => {
                let mut run = run.clone();
                run.status = "exited".to_string();
                run.exit_code = session.exit_code.or(run.exit_code);
                Cow::Owned(run)
            }
            None => Cow::Borrowed(run),
        })
    }

    pub(crate) fn load_run_targets(&mut self, task_id: &str, version: &str) {
        let loaded = &mut self.features.run_to_test.loaded;
        if loaded.get(task_id).is_some_and(|known| known == version) {
            return;
        }
        loaded.insert(task_id.to_string(), version.to_string());
        self.enqueue(RunCommand::Targets {
            task_id: task_id.to_string(),
        });
    }

    fn run_card_mut(&mut self, task_id: &str) -> &mut RunCard {
        let cards = &mut self.features.run_to_test.cards;
        cards.entry(task_id.to_string()).or_default()
    }

    pub(crate) fn apply_run_to_test(&mut self, action: RunToTestAction) -> Option<BackendEffect> {
        match action {
            RunToTestAction::Choose { task_id, target_id } => {
                self.choose_run_target(&task_id, &target_id)
            }
            RunToTestAction::Confirm(task_id) => self.confirm_run(&task_id),
            RunToTestAction::Cancel(task_id) => {
                self.run_card_mut(&task_id).confirming = None;
                None
            }
            RunToTestAction::ToggleRemember(task_id) => {
                self.run_card_mut(&task_id).remember ^= true;
                None
            }
            RunToTestAction::DismissError(task_id) => {
                self.run_card_mut(&task_id).error = None;
                None
            }
            RunToTestAction::Restart(task_id) => self.restart_run(&task_id),
            RunToTestAction::Stop(task_id) => {
                let run_id = self.features.inspector.runs.get(&task_id)?.id.clone();
                let command = RunCommand::Stop {
                    task_id,
                    run_id: Some(run_id),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            RunToTestAction::Dismiss(task_id) => {
                if self.connection.is_demo() {
                    self.features.inspector.runs.remove(&task_id);
                    return None;
                }
                let run_id = self.features.inspector.runs.get(&task_id)?.id.clone();
                let effect = self.request(RunCommand::Stop {
                    task_id: task_id.clone(),
                    run_id: Some(run_id.clone()),
                })?;
                self.run_card_mut(&task_id).dismissed = Some(run_id);
                self.features.inspector.runs.remove(&task_id);
                Some(effect)
            }
        }
    }

    fn choose_run_target(&mut self, task_id: &str, target_id: &str) -> Option<BackendEffect> {
        if self.run_starting(task_id) {
            return None;
        }
        let target = self
            .run_targets(task_id)
            .iter()
            .find(|target| target.id == target_id)?
            .clone();
        let card = self.run_card_mut(task_id);
        card.error = None;
        if needs_run_confirmation(&target) {
            card.remember = false;
            let command = target.command.clone();
            card.confirming = Some(target);
            let fields = &mut self.features.shell.fields;
            fields.insert(run_command_field(task_id), command);
            return None;
        }
        let command = target.command.clone();
        self.start_run(task_id, target_body(&target, command, false), START_FAILED)
    }

    fn confirm_run(&mut self, task_id: &str) -> Option<BackendEffect> {
        if self.run_starting(task_id) {
            return None;
        }
        let card = self.run_card(task_id)?;
        let target = card.confirming.clone()?;
        let in_project = self.task_by_id(task_id)?.project_id.is_some();
        let remember = in_project && card.remember;
        let command = self.field_text(&run_command_field(task_id)).trim();
        if command.is_empty() {
            return None;
        }
        let body = target_body(&target, command.to_string(), remember);
        self.run_card_mut(task_id).error = None;
        self.start_run(task_id, body, START_FAILED)
    }

    fn restart_run(&mut self, task_id: &str) -> Option<BackendEffect> {
        if self.run_starting(task_id) {
            return None;
        }
        let run = self.features.inspector.runs.get(task_id)?;
        let body = StartTaskTestRunBody {
            target_id: Some(run.target_id.clone()),
            command: Some(run.command.clone()),
            label: Some(run.label.clone()),
            cwd_rel: run.cwd_rel.clone(),
            url: run.detected_url.clone(),
            source: Some(run.source),
            ..StartTaskTestRunBody::default()
        };
        self.run_card_mut(task_id).error = None;
        self.start_run(task_id, body, RESTART_FAILED)
    }

    fn start_run(
        &mut self,
        task_id: &str,
        body: StartTaskTestRunBody,
        fallback: &str,
    ) -> Option<BackendEffect> {
        let effect = self.request(RunCommand::Start {
            task_id: task_id.to_string(),
            body,
        })?;
        self.run_card_mut(task_id).starting = Some(fallback.to_string());
        Some(effect)
    }

    pub(crate) fn run_started(&mut self, task_id: &str) {
        if let Some(card) = self.features.run_to_test.cards.get_mut(task_id) {
            card.confirming = None;
            card.error = None;
            card.starting = None;
        }
    }

    pub(crate) fn run_failed(&mut self, command: &ApiCommand, error: &ApiError) -> bool {
        match command {
            ApiCommand::Run(RunCommand::Targets { .. }) => true,
            ApiCommand::Run(RunCommand::Start { task_id, .. }) => {
                let Some(card) = self.features.run_to_test.cards.get_mut(task_id) else {
                    return false;
                };
                let Some(fallback) = card.starting.take() else {
                    return false;
                };
                let message = error.message.trim();
                card.error = Some(if message.is_empty() {
                    fallback
                } else {
                    message.to_string()
                });
                true
            }
            ApiCommand::Run(RunCommand::Stop { task_id, run_id }) => {
                let card = self.features.run_to_test.cards.get_mut(task_id);
                card.is_some_and(|card| {
                    let dismissed = card.dismissed.is_some() && card.dismissed == *run_id;
                    if dismissed {
                        card.dismissed = None;
                    }
                    dismissed
                })
            }
            _ => false,
        }
    }

    pub fn primary_run_target(&self, task_id: &str) -> Option<&ResolvedRunTarget> {
        pick_primary_run_target(self.run_targets(task_id))
    }
}

fn target_body(
    target: &ResolvedRunTarget,
    command: String,
    remember_for_project: bool,
) -> StartTaskTestRunBody {
    StartTaskTestRunBody {
        target_id: Some(target.id.clone()),
        command: Some(command),
        label: Some(target.label.clone()),
        cwd_rel: target.cwd_rel.clone(),
        url: target.url.clone(),
        source: Some(target.source),
        remember_for_project,
        ..StartTaskTestRunBody::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_protocol::{
        ApiResponse, OrchTaskMergeResult, ReviewCommand, RunReply, SlackCommand,
        StartTaskTestRunResponse, StoppedResponse, TaskCommand, TaskReply, TaskResponse,
    };

    #[test]
    fn start_and_stop_run_match_original_toasts_and_request_count() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        let start = ApiCommand::Run(RunCommand::Start {
            task_id: "t1".into(),
            body: StartTaskTestRunBody::default(),
        });
        state.apply_response(
            &start,
            ApiResponse::Run(RunReply::Start(Box::new(StartTaskTestRunResponse {
                run: TaskTestRun {
                    id: "r1".into(),
                    task_id: "t1".into(),
                    label: "Dev server".into(),
                    status: "running".into(),
                    ..Default::default()
                },
                ..Default::default()
            }))),
        );
        assert_eq!(state.status_toast, None);
        assert!(state.features.inspector.runs.contains_key("t1"));

        let stop = ApiCommand::Run(RunCommand::Stop {
            task_id: "t1".into(),
            run_id: Some("r1".into()),
        });
        state.apply_response(
            &stop,
            ApiResponse::Run(RunReply::Stop(Box::new(StoppedResponse { stopped: true }))),
        );
        assert!(!state.features.inspector.runs.contains_key("t1"));
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn merge_toasts_dedup_and_stale_merge_check_is_ignored() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "t1".into(),
            title: "Ship fix".into(),
            updated_at: "2026-12-27T01:00:00Z".into(),
            ..Default::default()
        }];
        state.review_merge_reported(
            "t1",
            "Ship fix",
            OrchTaskMergeResult {
                merged: true,
                base_branch: "main".into(),
                ..Default::default()
            },
        );
        let first_count = state.features.shell.toasts.len();
        state.review_merge_reported(
            "t1",
            "Ship fix",
            OrchTaskMergeResult {
                merged: true,
                base_branch: "main".into(),
                ..Default::default()
            },
        );
        assert_eq!(state.features.shell.toasts.len(), first_count);

        let check = ApiCommand::Task(TaskCommand::CheckMerge {
            task_id: "t1".into(),
            recheck: false,
        });
        state.apply_response(
            &check,
            ApiResponse::Task(TaskReply::CheckMerge(Box::new(TaskResponse {
                task: OrchTask {
                    id: "t1".into(),
                    title: "Stale title".into(),
                    updated_at: "2026-12-27T00:00:00Z".into(),
                    ..Default::default()
                },
            }))),
        );
        assert_eq!(state.tasks[0].title, "Ship fix");
    }

    #[test]
    fn inspector_diff_guide_and_slack_channel_errors_stay_inline() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.inspector_task_id = Some("t1".into());
        let err = ApiError::local("boom");
        state.apply_failure(&ReviewCommand::Diff { task_id: "t1".into() }.into(), &err);
        state.apply_failure(&ReviewCommand::Guide { task_id: "t1".into() }.into(), &err);
        state.apply_failure(&SlackCommand::Channels {}.into(), &err);
        assert!(state.features.shell.toasts.is_empty());
    }
}
