use crate::logic::plan::plan_card::PlanAction;
use crate::logic::threads::thread_blocking::UPDATE_PLAN_REQUEST;
use crate::{AppState, BackendEffect};

impl AppState {
    pub(crate) fn update_plan(&mut self, decision_id: &str) -> Option<BackendEffect> {
        self.resolve_decision_with(decision_id, PlanAction::Revise, Some(UPDATE_PLAN_REQUEST))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};
    use roger_core::{CardsAction, UiAction};
    use roger_protocol::{
        ApiCommand, DecisionCommand, OrchDecision, OrchTask, OrchTaskBlocker, OrchTaskStatus,
        TaskCommand, UnblockTaskBody,
    };

    fn live(outcome: Option<&str>) -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "otask_page".into(),
            title: "Build the page".into(),
            status: OrchTaskStatus::Paused,
            work_stage: "plan".into(),
            blocked_by: vec![OrchTaskBlocker {
                task_id: "otask_orbit".into(),
                title: "Orbit mocks".into(),
                outcome: outcome.map(str::to_string),
                ..Default::default()
            }],
            ..Default::default()
        }];
        state
    }

    fn sent(effect: Option<BackendEffect>) -> ApiCommand {
        let Some(BackendEffect::Api(command)) = effect else {
            panic!("nothing was sent");
        };
        *command
    }

    #[test]
    fn start_anyway_unblocks_every_blocker_of_that_thread() {
        let mut state = live(None);
        state.blocked_card_task_id = Some("otask_page".into());
        assert_eq!(state.deck_cards()[0].kind, DeckCardKind::Blocked);
        let effect = state.apply_action(UiAction::StartBlockedThread("otask_page".into()));
        assert_eq!(
            sent(effect),
            TaskCommand::Unblock {
                task_id: "otask_page".into(),
                body: UnblockTaskBody::default(),
            }
            .into()
        );
        assert!(state.deck_cards().is_empty());
    }

    #[test]
    fn update_plan_asks_for_a_revision_with_the_note_kept() {
        let mut state = live(Some("merged"));
        state.decisions = vec![OrchDecision {
            id: "d1".into(),
            task_id: "otask_page".into(),
            kind: "plan".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        state.apply_action(
            CardsAction::SetNote {
                decision_id: "d1".into(),
                text: "Keep the header".into(),
            }
            .into(),
        );
        let effect = state.apply_action(CardsAction::UpdatePlan("d1".into()).into());
        let ApiCommand::Decision(DecisionCommand::Resolve { decision_id, body }) = sent(effect)
        else {
            panic!("not a decision answer");
        };
        assert_eq!(decision_id, "d1");
        assert_eq!(body.action.as_deref(), Some("revise"));
        let answer = body.answer.unwrap_or_default();
        assert!(answer.contains("Keep the header"), "{answer}");
        assert!(answer.contains(UPDATE_PLAN_REQUEST), "{answer}");
    }
}
