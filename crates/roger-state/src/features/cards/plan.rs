use crate::{AppState, DeckCardKind};
use roger_core::CanvasMode;
use roger_protocol::{ArtifactCommand, OrchArtifact, PlanCommand};

impl AppState {
    pub fn queued_plan_reply(&self, reply_id: &str) -> Option<&str> {
        self.features
            .cards
            .plan_reply_queue
            .get(reply_id)
            .map(|(text, _)| text.as_str())
    }

    pub fn plan_artifact(&self, decision_id: &str, task_id: &str) -> Option<&OrchArtifact> {
        let has_payload = |artifact: &&OrchArtifact| {
            artifact
                .content
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty())
                || artifact
                    .path
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty())
        };
        let find_kind = |kind: &str| {
            let matching = |artifact: &&OrchArtifact| artifact.kind == kind && has_payload(artifact);
            self.artifacts_for_decision(decision_id)
                .into_iter()
                .find(matching)
                .or_else(|| self.artifacts_for_task(task_id).into_iter().find(matching))
        };
        find_kind("spec").or_else(|| find_kind("doc"))
    }

    pub(crate) fn load_plan_document(&mut self) {
        if self.connection.is_demo() || self.canvas_mode != CanvasMode::Cards {
            return;
        }
        let Some(card) = self.selected_deck_card() else {
            return;
        };
        if card.kind != DeckCardKind::Plan {
            return;
        }
        let decision_id = card.decision_id.as_deref().unwrap_or_default();
        if self.connection.is_live() && !self.features.cards.listed_side_chats.contains(decision_id)
        {
            let listed = &mut self.features.cards.listed_side_chats;
            listed.insert(decision_id.to_string());
            self.enqueue(PlanCommand::ListSideChats {
                decision_id: decision_id.to_string(),
            });
        }
        self.load_ticket_context(&card.task_id);
        self.refresh_plan_view(decision_id, &card.task_id, &card.title);
        let Some(artifact) = self.plan_artifact(decision_id, &card.task_id) else {
            return;
        };
        let artifact_id = artifact.id.clone();
        if self.artifact_text(&artifact_id).is_some()
            || self.features.artifacts.contents.contains_key(&artifact_id)
        {
            return;
        }
        let command = ArtifactCommand::Content { artifact_id };
        if !self.is_loading(command.clone()) && self.load_error(command.clone()).is_none() {
            self.enqueue(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_core::{CanvasMode, UiAction};
    use roger_protocol::{
        ApiCommand, ArtifactCommand, OrchArtifact, OrchDecision, OrchTask, OrchTaskStatus,
    };

    #[test]
    fn a_plan_on_screen_reads_its_document_once() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        }];
        state.decisions = vec![OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_1".into(),
            kind: "plan".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        state.artifacts = vec![OrchArtifact {
            id: "art_1".into(),
            task_id: "otask_1".into(),
            kind: "spec".into(),
            path: Some("plan.md".into()),
            ..Default::default()
        }];

        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(0));
        state.apply_action(UiAction::SelectDeckIndex(0));

        let reads = state
            .pending_effects
            .iter()
            .filter(|effect| {
                matches!(effect, BackendEffect::Api(command) if matches!(
                    command.as_ref(),
                    ApiCommand::Artifact(ArtifactCommand::Content { artifact_id }) if artifact_id == "art_1"
                ))
            })
            .count();
        assert_eq!(reads, 1);
    }

    #[test]
    fn approving_a_plan_sends_default_build_model_and_routes_quoted_notes_to_replies() {
        use crate::logic::plan::plan_card::{DEFAULT_STAGE2_BUILD_AGENT, DEFAULT_STAGE2_BUILD_MODEL};
        use roger_core::{ChatsAction, UiAction};
        use roger_protocol::{
            ApiResponse, DecisionCommand, OrchPlanReply, PlanCommand, SetTaskAutonomyResponse,
            TaskCommand, TaskReply,
        };

        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::NeedsDecision,
            model: "sonnet-high".into(),
            agent_id: "claude".into(),
            ..Default::default()
        }];
        state.decisions = vec![OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_1".into(),
            kind: "plan".into(),
            status: "pending".into(),
            ..Default::default()
        }];

        let approve = state.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_1".into(),
        });
        let Some(BackendEffect::Api(command)) = approve else {
            panic!("expected resolve command");
        };
        assert!(matches!(
            *command,
            ApiCommand::Decision(DecisionCommand::Resolve { ref body, .. })
                if body.model.as_deref() == Some(DEFAULT_STAGE2_BUILD_MODEL)
                    && body.agent_id.as_deref() == Some(DEFAULT_STAGE2_BUILD_AGENT)
        ));

        state.decisions[0].status = "pending".into();
        state.apply_action(
            ChatsAction::Quote {
                field: "note:odec_1".into(),
                text: "Use a daily fee".into(),
                at: None,
            }
            .into(),
        );
        state.apply_action(UiAction::InputChanged {
            id: "note:odec_1".into(),
            text: format!("{} make it weekly", state.decision_note("odec_1")),
        });
        let replies = state.apply_action(UiAction::ReviseDecision {
            decision_id: "odec_1".into(),
        });
        assert!(matches!(
            replies,
            Some(BackendEffect::Api(ref cmd))
                if matches!(**cmd, ApiCommand::Plan(PlanCommand::CreateReplies { .. }))
        ));

        state.features.cards.plan_replies.push(OrchPlanReply {
            id: "pr_1".into(),
            decision_id: "odec_1".into(),
            status: "open".into(),
            ..Default::default()
        });
        state.apply_action(UiAction::InputChanged {
            id: "note:odec_1".into(),
            text: "Also cap the fee".into(),
        });
        let held = state.apply_action(UiAction::ReviseDecision {
            decision_id: "odec_1".into(),
        });
        assert!(matches!(
            held,
            Some(BackendEffect::Api(ref cmd))
                if matches!(**cmd, ApiCommand::Plan(PlanCommand::AddNote { .. }))
        ));

        let cmd = ApiCommand::Task(TaskCommand::SetAutonomy {
            task_id: "otask_1".into(),
            autonomy_mode: roger_protocol::AutonomyMode::Full,
        });
        state.apply_response(
            &cmd,
            ApiResponse::Task(TaskReply::SetAutonomy(Box::new(SetTaskAutonomyResponse {
                task: state.tasks[0].clone(),
                auto_resolved_decision_ids: vec!["odec_1".into()],
            }))),
        );
        assert_eq!(state.decisions[0].status, "resolved");
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Autonomous mode enabled — auto-resolved pending card")
        );
    }

    #[test]
    fn plan_build_model_switch_controls_payload_and_toast_on_off_and_not_offered() {
        use crate::logic::plan::plan_card::{DEFAULT_STAGE2_BUILD_AGENT, DEFAULT_STAGE2_BUILD_MODEL};
        use roger_core::{CardsAction, UiAction};
        use roger_protocol::{
            ApiCommand, ApiResponse, DecisionCommand, DecisionReply, Project,
        };

        let make_state = |model: &str, with_project: bool| {
            let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
            state.connection = ConnectionStatus::Connected;
            if with_project {
                state.projects = vec![Project {
                    id: "proj_1".into(),
                    name: "returns-desk".into(),
                    default_use_worktree: true,
                    ..Default::default()
                }];
            }
            state.tasks = vec![OrchTask {
                id: "otask_1".into(),
                project_id: with_project.then(|| "proj_1".into()),
                status: OrchTaskStatus::NeedsDecision,
                model: model.into(),
                agent_id: "claude".into(),
                ..Default::default()
            }];
            state.decisions = vec![OrchDecision {
                id: "odec_1".into(),
                task_id: "otask_1".into(),
                kind: "plan".into(),
                status: "pending".into(),
                ..Default::default()
            }];
            state
        };

        let mut on = make_state("sonnet-high", true);
        let offer = on
            .plan_build_model_offer(&on.decisions[0])
            .expect("offered when model differs");
        assert!(offer.checked);
        assert_eq!(offer.title, "Build with Opus + Sonnet");
        let cmd = match on.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_1".into(),
        }) {
            Some(BackendEffect::Api(cmd)) => *cmd,
            _ => panic!("expected resolve command"),
        };
        assert!(matches!(
            cmd,
            ApiCommand::Decision(DecisionCommand::Resolve { ref body, .. })
                if body.model.as_deref() == Some(DEFAULT_STAGE2_BUILD_MODEL)
                    && body.agent_id.as_deref() == Some(DEFAULT_STAGE2_BUILD_AGENT)
        ));
        on.apply_response(
            &cmd,
            ApiResponse::Decision(DecisionReply::Resolve(Box::new(on.decisions[0].clone()))),
        );
        assert_eq!(
            on.status_toast.as_deref(),
            Some("Plan approved — promoting worktree & building with Opus + Sonnet")
        );

        let mut off = make_state("sonnet-high", false);
        off.apply_action(
            CardsAction::SetBuildModel {
                decision_id: "odec_1".into(),
                enabled: false,
            }
            .into(),
        );
        let off_offer = off
            .plan_build_model_offer(&off.decisions[0])
            .expect("still offered when toggled off");
        assert!(!off_offer.checked);
        assert!(off_offer.description.contains("Keeps"));
        assert!(off_offer.description.contains("Opus + Sonnet"));
        let off_cmd = match off.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_1".into(),
        }) {
            Some(BackendEffect::Api(cmd)) => *cmd,
            _ => panic!("expected resolve command"),
        };
        assert!(matches!(
            off_cmd,
            ApiCommand::Decision(DecisionCommand::Resolve { ref body, .. })
                if body.model.is_none() && body.agent_id.is_none()
        ));
        off.apply_response(
            &off_cmd,
            ApiResponse::Decision(DecisionReply::Resolve(Box::new(off.decisions[0].clone()))),
        );
        assert_eq!(
            off.status_toast.as_deref(),
            Some("Plan approved — starting build")
        );

        let mut not_offered = make_state(DEFAULT_STAGE2_BUILD_MODEL, false);
        assert!(not_offered
            .plan_build_model_offer(&not_offered.decisions[0])
            .is_none());
        let same_cmd = match not_offered.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_1".into(),
        }) {
            Some(BackendEffect::Api(cmd)) => *cmd,
            _ => panic!("expected resolve command"),
        };
        assert!(matches!(
            same_cmd,
            ApiCommand::Decision(DecisionCommand::Resolve { ref body, .. })
                if body.model.is_none() && body.agent_id.is_none()
        ));
        not_offered.apply_response(
            &same_cmd,
            ApiResponse::Decision(DecisionReply::Resolve(Box::new(
                not_offered.decisions[0].clone(),
            ))),
        );
        assert_eq!(
            not_offered.status_toast.as_deref(),
            Some("Plan approved — starting build")
        );
    }

    #[test]
    fn zero_question_plan_skips_stepper_and_footer_tracks_notes_and_return_step() {
        use crate::decisions::PlanStage;
        use roger_core::{CardsAction, UiAction};
        use roger_protocol::{ApiCommand, DecisionCommand, OrchDecisionOption, OrchDecisionQuestion};

        let mut zero_q = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        zero_q.connection = ConnectionStatus::Connected;
        zero_q.tasks = vec![OrchTask {
            id: "otask_0".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        }];
        zero_q.decisions = vec![OrchDecision {
            id: "odec_0".into(),
            task_id: "otask_0".into(),
            kind: "plan".into(),
            status: "pending".into(),
            options: vec![
                OrchDecisionOption {
                    id: "opt_a".into(),
                    label: "Approach A".into(),
                    description: None,
                    recommended: true,
                },
                OrchDecisionOption {
                    id: "opt_b".into(),
                    label: "Approach B".into(),
                    description: None,
                    recommended: false,
                },
            ],
            ..Default::default()
        }];
        zero_q.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        assert!(!zero_q.plan_has_stepper(&zero_q.decisions[0]));
        assert_eq!(zero_q.plan_stage(&zero_q.decisions[0]), PlanStage::Approve);
        assert_eq!(
            zero_q.card_primary_action(),
            Some(UiAction::ApproveDecision {
                decision_id: "odec_0".into(),
            })
        );

        zero_q.apply_action(UiAction::SelectDecisionOption {
            decision_id: "odec_0".into(),
            option_id: "opt_b".into(),
        });
        let approve = zero_q.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_0".into(),
        });
        let Some(BackendEffect::Api(cmd)) = approve else {
            panic!("expected resolve command");
        };
        assert!(matches!(
            *cmd,
            ApiCommand::Decision(DecisionCommand::Resolve { ref body, .. })
                if body.option_id.as_deref() == Some("opt_b")
                    && body.answer.as_deref() == Some("Approach B")
        ));

        let mut stepped = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        stepped.connection = ConnectionStatus::Connected;
        stepped.tasks = vec![OrchTask {
            id: "otask_s".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        }];
        stepped.decisions = vec![OrchDecision {
            id: "odec_s".into(),
            task_id: "otask_s".into(),
            kind: "plan".into(),
            status: "pending".into(),
            questions: vec![OrchDecisionQuestion {
                id: "q1".into(),
                prompt: "Rate?".into(),
                section_heading: Some("Steps".into()),
                options: vec![OrchDecisionOption {
                    id: "o1".into(),
                    label: "50p".into(),
                    description: None,
                    recommended: true,
                }],
                allow_custom: true,
            }],
            ..Default::default()
        }];
        stepped.apply_action(UiAction::SetPlanStep(1));
        stepped.apply_action(UiAction::InputChanged {
            id: "step-note:odec_s:q1".into(),
            text: "Cap at 5 pounds".into(),
        });
        assert_eq!(stepped.queued_section_notes_count(&stepped.decisions[0]), 1);

        stepped.apply_action(
            CardsAction::ViewInPlan {
                decision_id: "odec_s".into(),
                heading: Some("Steps".into()),
            }
            .into(),
        );
        assert_eq!(stepped.plan_step, 0);
        assert_eq!(
            stepped.features.cards.return_to_decision_step,
            Some(("odec_s".into(), 1))
        );

        let revise = stepped.apply_action(UiAction::ReviseDecision {
            decision_id: "odec_s".into(),
        });
        assert!(matches!(
            revise,
            Some(BackendEffect::Api(ref cmd))
                if matches!(
                    **cmd,
                    ApiCommand::Decision(DecisionCommand::Resolve { ref body, .. })
                        if body.action.as_deref() == Some("revise")
                            && body.answer.as_deref().is_some_and(|a| a.contains("Note: Cap at 5 pounds"))
                )
        ));
        assert_eq!(stepped.features.cards.return_to_decision_step, None);
    }
}
