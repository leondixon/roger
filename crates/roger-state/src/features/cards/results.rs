use super::OnSuccess;
use crate::features::cards::decision_draft_key;
use crate::logic::threads::subthreads::{
    continue_label, is_open_subthread, short_subthread_names, subthread_state, SubthreadState,
};
use crate::{AppState, BackendEffect};
use roger_core::ResultsAction;
use roger_protocol::{
    ContinueResultsBody, DecisionCommand, OrchDecision, OrchTask, OrchTaskStatus, ReviewCommand,
    SendTaskMessageBody, SpawnFollowupTaskBody, TaskCommand,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultsState {
    pub picks: HashMap<String, Vec<String>>,
    pub comparing: HashSet<String>,
    pub confirming: HashSet<String>,
}

impl AppState {
    pub fn result_subthreads(&self, parent_id: &str) -> Vec<&OrchTask> {
        let mut subs: Vec<&OrchTask> = self
            .tasks
            .iter()
            .chain(&self.failed_tasks)
            .chain(&self.history_tasks)
            .filter(|task| task.parent_task_id.as_deref() == Some(parent_id))
            .filter(|task| is_open_subthread(task))
            .collect();
        subs.sort_by(|a, b| (&a.created_at, &a.title).cmp(&(&b.created_at, &b.title)));
        subs
    }

    pub fn picked_results(&self, decision: &OrchDecision) -> Vec<&OrchTask> {
        let picks = self.features.cards.results.picks.get(&decision.id);
        self.result_subthreads(&decision.task_id)
            .into_iter()
            .filter(|sub| subthread_state(sub) == SubthreadState::Ready)
            .filter(|sub| match picks {
                Some(picks) => picks.contains(&sub.id),
                None => decision
                    .options
                    .iter()
                    .any(|option| option.id == sub.id && option.recommended),
            })
            .collect()
    }

    pub fn compared_results(&self, decision: &OrchDecision) -> Option<[&OrchTask; 2]> {
        if !self.features.cards.results.comparing.contains(&decision.id) {
            return None;
        }
        self.picked_results(decision).try_into().ok()
    }

    pub fn results_busy(&self, decision: &OrchDecision) -> bool {
        let decision_id = decision.id.clone();
        let task_id = decision.task_id.clone();
        self.is_loading(DecisionCommand::Continue {
            decision_id: decision_id.clone(),
            body: ContinueResultsBody::default(),
        }) || self.is_loading(DecisionCommand::Dismiss { decision_id })
            || self.is_loading(TaskCommand::Delete { task_id })
    }

    pub fn results_locked(&self, decision: &OrchDecision) -> bool {
        self.results_busy(decision)
            || self
                .task_by_id(&decision.task_id)
                .is_some_and(|task| task.status == OrchTaskStatus::Running)
    }

    pub(crate) fn supersede_results(&mut self, task_id: &str, by: &str) {
        let now = self.now_iso();
        let viewed = &mut self.features.cards.viewed_card;
        for results in self.decisions.iter_mut().filter(|decision| {
            decision.task_id == task_id
                && decision.kind == "results"
                && decision.status == "pending"
        }) {
            results.status = "resolved".to_string();
            results.outcome = Some("revise".to_string());
            results.resolved_at.get_or_insert_with(|| now.clone());
            if let Some((id, _)) = viewed.as_mut().filter(|(id, _)| *id == results.id) {
                *id = by.to_string();
            }
        }
    }

    pub(crate) fn apply_results(&mut self, action: ResultsAction) -> Option<BackendEffect> {
        match action {
            ResultsAction::Toggle {
                decision_id,
                task_id,
            } => {
                let decision = self.decision_by_id(&decision_id)?;
                let mut picks: Vec<String> = self
                    .picked_results(decision)
                    .iter()
                    .map(|sub| sub.id.clone())
                    .collect();
                match picks.iter().position(|id| *id == task_id) {
                    Some(at) => {
                        picks.remove(at);
                    }
                    None => picks.push(task_id),
                }
                self.features.cards.results.picks.insert(decision_id, picks);
            }
            ResultsAction::Compare {
                decision_id,
                comparing,
            } => {
                set_flag(
                    &mut self.features.cards.results.comparing,
                    decision_id.clone(),
                    comparing,
                );
                if comparing {
                    let missing: Vec<String> = self
                        .decision_by_id(&decision_id)
                        .and_then(|decision| self.compared_results(decision))
                        .into_iter()
                        .flatten()
                        .filter(|sub| {
                            sub.has_git_context() && !self.task_diffs.contains_key(&sub.id)
                        })
                        .map(|sub| sub.id.clone())
                        .collect();
                    for task_id in missing {
                        self.enqueue(ReviewCommand::Diff { task_id });
                    }
                }
            }
            ResultsAction::ConfirmClose {
                decision_id,
                confirming,
            } => set_flag(
                &mut self.features.cards.results.confirming,
                decision_id,
                confirming,
            ),
            ResultsAction::Continue {
                decision_id,
                picked_ids,
            } => {
                if picked_ids.is_empty() {
                    return None;
                }
                return self.continue_results(decision_id, picked_ids, None);
            }
            ResultsAction::Plan {
                decision_id,
                picked_ids,
            } => return self.continue_results(decision_id, picked_ids, Some("plan")),
            ResultsAction::PlanInRepo {
                decision_id,
                project_id,
            } => return self.plan_results_in_repo(&decision_id, project_id),
            ResultsAction::SendNote { decision_id } => return self.send_results_note(&decision_id),
            ResultsAction::CloseKeep { decision_id } => {
                let title = self.results_title(&decision_id)?;
                if let Some(task_id) = self.decision_by_id(&decision_id).map(|d| d.task_id.clone()) {
                    self.fold_catch_up(&task_id);
                }
                return self.request_then(
                    DecisionCommand::Dismiss { decision_id },
                    OnSuccess::notice(format!("Closed “{title}”. Everything is kept in History.")),
                );
            }
            ResultsAction::DeleteEverything { decision_id } => {
                if !self.features.cards.results.confirming.contains(&decision_id) {
                    return None;
                }
                let decision = self.decision_by_id(&decision_id)?;
                let task_id = decision.task_id.clone();
                let subs = self.result_subthreads(&task_id).len();
                let title = self.task_by_id(&task_id)?.title.clone();
                self.features.cards.results.confirming.remove(&decision_id);
                return self.request_then(
                    TaskCommand::Delete { task_id },
                    OnSuccess::notice(format!("Deleted “{title}” and its {subs} sub-threads")),
                );
            }
            ResultsAction::Resume { task_id } => {
                return self.request(TaskCommand::Resume {
                    task_id,
                    prompt: None,
                });
            }
            ResultsAction::Remove { task_id } => {
                return self.request(TaskCommand::Delete { task_id });
            }
        }
        None
    }

    fn results_title(&self, decision_id: &str) -> Option<String> {
        let decision = self.decision_by_id(decision_id)?;
        Some(self.task_by_id(&decision.task_id)?.title.clone())
    }

    fn continue_results(
        &mut self,
        decision_id: String,
        picked_ids: Vec<String>,
        mode: Option<&str>,
    ) -> Option<BackendEffect> {
        let decision = self.decision_by_id(&decision_id)?;
        if self.results_locked(decision) {
            return None;
        }
        let subs = self.result_subthreads(&decision.task_id);
        let names: Vec<&str> = subs
            .iter()
            .zip(short_subthread_names(&subs))
            .filter(|(sub, _)| picked_ids.contains(&sub.id))
            .map(|(_, name)| name)
            .collect();
        let notice = match mode {
            None => format!(
                "{}. All results are in History.",
                continue_label(&names).replacen("Continue", "Continuing", 1)
            ),
            Some(_) if names.is_empty() => {
                "Drafting a plan from these results. All results are in History.".to_string()
            }
            Some(_) => format!(
                "{}. All results are in History.",
                crate::logic::threads::subthreads::plan_label(&names)
                    .replacen("Plan", "Planning", 1)
            ),
        };
        let draft = decision_draft_key(&decision_id);
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let task_id = decision.task_id.clone();
        let body = ContinueResultsBody {
            picked_ids,
            note: self.decision_note(&decision_id).trim().to_string(),
            attachments: self.ready_attachments(&draft),
            mode: mode.map(str::to_string),
        };
        let effect = self.request_then(
            DecisionCommand::Continue {
                decision_id: decision_id.clone(),
                body,
            },
            OnSuccess::notice(notice).clearing(decision_id),
        );
        if effect.is_some() {
            self.fold_catch_up(&task_id);
        }
        effect
    }

    fn plan_results_in_repo(
        &mut self,
        decision_id: &str,
        project_id: String,
    ) -> Option<BackendEffect> {
        let decision = self.decision_by_id(decision_id)?;
        let task = self.task_by_id(&decision.task_id)?;
        let task_id = task.id.clone();
        let title = format!("Plan: {}", task.title);
        let project = self.resolve_target_project_label(&project_id);
        let picked = self.picked_results(decision);
        let subs = self.result_subthreads(&task_id);
        let names: Vec<&str> = subs
            .iter()
            .zip(short_subthread_names(&subs))
            .filter(|(sub, _)| picked.iter().any(|picked| picked.id == sub.id))
            .map(|(_, name)| name)
            .collect();
        let mut prompt = if names.is_empty() {
            format!(
                "Create a Stage-1 Plan in {project} acting on the findings from \"{}\".",
                task.title
            )
        } else {
            format!(
                "Create a Stage-1 Plan in {project} acting on the selected results ({}) from \"{}\".",
                names.join(", "),
                task.title
            )
        };
        let note = self.decision_note(decision_id).trim();
        if !note.is_empty() {
            prompt = format!("{prompt}\n\nAdditional direction:\n{note}");
        }
        let mut source_task_ids = vec![task_id.clone()];
        source_task_ids.extend(picked.iter().map(|sub| sub.id.clone()));
        let draft = decision_draft_key(decision_id);
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let notice = format!("Started Plan thread in {project}: “{title}”");
        let body = SpawnFollowupTaskBody {
            title: Some(title),
            prompt,
            project_id: Some(Some(project_id)),
            source_task_ids,
            start_in_plan_mode: true,
            attachments: self.ready_attachments(&draft),
            ..Default::default()
        };
        self.request_then(
            TaskCommand::SpawnFollowup { task_id, body },
            OnSuccess::notice(notice),
        )
    }

    fn send_results_note(&mut self, decision_id: &str) -> Option<BackendEffect> {
        let decision = self.decision_by_id(decision_id)?;
        if self.results_locked(decision) {
            return None;
        }
        let task_id = decision.task_id.clone();
        let title = self.task_by_id(&task_id)?.title.clone();
        let draft = decision_draft_key(decision_id);
        let content = self.decision_note(decision_id).trim().to_string();
        let attachments = self.ready_attachments(&draft);
        if content.is_empty() && attachments.is_empty() {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        self.request_then(
            TaskCommand::Send {
                task_id,
                body: SendTaskMessageBody {
                    content,
                    attachments,
                    requested_node_id: None,
                },
            },
            OnSuccess::notice(format!("Sent feedback to “{title}” — working on changes"))
                .clearing(decision_id.to_string()),
        )
    }
}

fn set_flag(flags: &mut HashSet<String>, id: String, on: bool) {
    if on {
        flags.insert(id);
    } else {
        flags.remove(&id);
    }
}
