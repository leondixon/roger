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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};
    use roger_core::{CardsAction, UiAction};
    use roger_protocol::{
        ApiCommand, ApiResponse, DecisionReply, OrchDecisionOption, OrchEvent, ServerEvent,
    };

    fn task(id: &str, title: &str, status: OrchTaskStatus) -> OrchTask {
        OrchTask {
            id: id.into(),
            title: title.into(),
            status,
            ..Default::default()
        }
    }

    fn sub(id: &str, title: &str, status: OrchTaskStatus) -> OrchTask {
        OrchTask {
            parent_task_id: Some("parent".into()),
            latest_summary: format!("Built {title}"),
            ..task(id, title, status)
        }
    }

    fn results_decision() -> OrchDecision {
        OrchDecision {
            id: "d1".into(),
            task_id: "parent".into(),
            kind: "results".into(),
            title: "Which layout?".into(),
            status: "pending".into(),
            options: vec![OrchDecisionOption {
                id: "a".into(),
                recommended: true,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn live() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![
            task("parent", "Layouts", OrchTaskStatus::NeedsDecision),
            sub("a", "Layout Grid", OrchTaskStatus::Completed),
            sub("b", "Layout List", OrchTaskStatus::Completed),
            sub("c", "Layout Table", OrchTaskStatus::Running),
        ];
        state.decisions = vec![results_decision()];
        state
    }

    fn act(state: &mut AppState, action: ResultsAction) -> Option<BackendEffect> {
        state.apply_action(CardsAction::Results(action).into())
    }

    fn sent(effect: Option<BackendEffect>) -> ApiCommand {
        match effect {
            Some(BackendEffect::Api(command)) => *command,
            other => panic!("unexpected effect {other:?}"),
        }
    }

    fn primary(state: &mut AppState) -> Option<BackendEffect> {
        let action = state.card_primary_action()?;
        state.apply_action(action)
    }

    fn note(state: &mut AppState, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: crate::fields::note_field("d1"),
            text: text.into(),
        });
    }

    fn picked(state: &AppState) -> Vec<&str> {
        state
            .picked_results(&state.decisions[0])
            .iter()
            .map(|sub| sub.id.as_str())
            .collect()
    }

    #[test]
    fn the_parent_gets_one_results_card_and_its_sub_threads_none() {
        let state = live();
        let cards = state.deck_cards();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].kind, DeckCardKind::Results);
    }

    #[test]
    fn the_recommendation_is_ticked_until_the_user_ticks_something() {
        let mut state = live();
        assert_eq!(picked(&state), ["a"]);
        act(
            &mut state,
            ResultsAction::Toggle {
                decision_id: "d1".into(),
                task_id: "b".into(),
            },
        );
        assert_eq!(picked(&state), ["a", "b"]);
        act(
            &mut state,
            ResultsAction::Toggle {
                decision_id: "d1".into(),
                task_id: "a".into(),
            },
        );
        assert_eq!(picked(&state), ["b"]);
    }

    #[test]
    fn command_one_continues_with_exactly_the_ticked_results() {
        let mut state = live();
        note(&mut state, "  keep it small ");
        assert_eq!(
            sent(primary(&mut state)),
            ApiCommand::Decision(DecisionCommand::Continue {
                decision_id: "d1".into(),
                body: ContinueResultsBody {
                    picked_ids: vec!["a".into()],
                    note: "keep it small".into(),
                    attachments: Vec::new(),
                    mode: None,
                },
            })
        );
        assert_eq!(state.decision_note("d1"), "  keep it small ");
    }

    #[test]
    fn the_note_is_cleared_once_the_server_takes_it() {
        let mut state = live();
        note(&mut state, "keep it small");
        let command = sent(primary(&mut state));
        let mut done = results_decision();
        done.status = "resolved".into();
        state.apply_response(
            &command,
            ApiResponse::Decision(DecisionReply::Continue(Box::new(done))),
        );
        assert_eq!(state.decision_note("d1"), "");
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Continuing with Grid. All results are in History.")
        );
    }

    #[test]
    fn planning_sends_the_plan_mode() {
        let mut state = live();
        let effect = act(
            &mut state,
            ResultsAction::Plan {
                decision_id: "d1".into(),
                picked_ids: vec!["a".into(), "b".into()],
            },
        );
        let ApiCommand::Decision(DecisionCommand::Continue { body, .. }) = sent(effect) else {
            panic!("not a continue");
        };
        assert_eq!(body.picked_ids, ["a", "b"]);
        assert_eq!(body.mode.as_deref(), Some("plan"));
    }

    #[test]
    fn nothing_continues_while_the_parent_is_working() {
        let mut state = live();
        state.tasks[0].status = OrchTaskStatus::Running;
        state.decisions[0].status = "pending".into();
        let effect = act(
            &mut state,
            ResultsAction::Continue {
                decision_id: "d1".into(),
                picked_ids: vec!["a".into()],
            },
        );
        assert!(effect.is_none());
    }

    #[test]
    fn command_two_asks_before_closing() {
        let mut state = live();
        let action = state.card_secondary_action().expect("an action");
        assert!(state.apply_action(action).is_none());
        assert!(state.features.cards.results.confirming.contains("d1"));
    }

    #[test]
    fn closing_keeps_or_deletes_as_the_button_says() {
        let mut state = live();
        let keep = act(
            &mut state,
            ResultsAction::CloseKeep {
                decision_id: "d1".into(),
            },
        );
        assert_eq!(
            sent(keep),
            ApiCommand::Decision(DecisionCommand::Dismiss {
                decision_id: "d1".into()
            })
        );
        let mut state = live();
        let delete_everything = || ResultsAction::DeleteEverything {
            decision_id: "d1".into(),
        };
        assert!(act(&mut state, delete_everything()).is_none(), "not confirmed");
        act(
            &mut state,
            ResultsAction::ConfirmClose {
                decision_id: "d1".into(),
                confirming: true,
            },
        );
        let delete = act(&mut state, delete_everything());
        assert_eq!(
            sent(delete),
            ApiCommand::Task(TaskCommand::Delete {
                task_id: "parent".into()
            })
        );
    }

    #[test]
    fn a_stopped_result_can_be_resumed_or_removed() {
        let mut state = live();
        let resume = act(
            &mut state,
            ResultsAction::Resume {
                task_id: "c".into(),
            },
        );
        assert_eq!(
            sent(resume),
            ApiCommand::Task(TaskCommand::Resume {
                task_id: "c".into(),
                prompt: None
            })
        );
        let remove = act(
            &mut state,
            ResultsAction::Remove {
                task_id: "b".into(),
            },
        );
        assert_eq!(
            sent(remove),
            ApiCommand::Task(TaskCommand::Delete {
                task_id: "b".into()
            })
        );
    }

    #[test]
    fn a_note_goes_to_the_parent_thread() {
        let mut state = live();
        note(&mut state, "try a sidebar");
        let effect = act(
            &mut state,
            ResultsAction::SendNote {
                decision_id: "d1".into(),
            },
        );
        assert_eq!(
            sent(effect),
            ApiCommand::Task(TaskCommand::Send {
                task_id: "parent".into(),
                body: SendTaskMessageBody {
                    content: "try a sidebar".into(),
                    attachments: Vec::new(),
                    requested_node_id: None,
                },
            })
        );
    }

    #[test]
    fn a_plan_in_another_repository_names_the_ticked_results() {
        let mut state = live();
        let plan = || ResultsAction::PlanInRepo {
            decision_id: "d1".into(),
            project_id: "web".into(),
        };
        let effect = act(&mut state, plan());
        assert!(act(&mut state, plan()).is_none(), "pressed twice");
        let ApiCommand::Task(TaskCommand::SpawnFollowup { task_id, body }) = sent(effect) else {
            panic!("not a follow-up");
        };
        assert_eq!(task_id, "parent");
        assert_eq!(body.title.as_deref(), Some("Plan: Layouts"));
        assert!(body
            .prompt
            .contains("the selected results (Grid) from \"Layouts\""));
        assert_eq!(body.project_id, Some(Some("web".into())));
        assert_eq!(body.source_task_ids, ["parent", "a"]);
        assert!(body.start_in_plan_mode);
    }

    #[test]
    fn a_new_question_replaces_the_results() {
        let mut state = live();
        let question = OrchDecision {
            id: "d2".into(),
            kind: "decision".into(),
            ..results_decision()
        };
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::DecisionRequested {
                task_title: String::new(),
                decision: question,
                artifacts: Vec::new(),
            },
        ));
        assert_eq!(state.decisions[0].status, "resolved");
        let cards = state.deck_cards();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].kind, DeckCardKind::Decision);
    }
}
