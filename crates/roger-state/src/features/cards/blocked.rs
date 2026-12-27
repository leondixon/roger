use crate::logic::plan::plan_card::PlanAction;
use crate::logic::threads::thread_blocking::UPDATE_PLAN_REQUEST;
use crate::{AppState, BackendEffect};

impl AppState {
    pub(crate) fn update_plan(&mut self, decision_id: &str) -> Option<BackendEffect> {
        self.resolve_decision_with(decision_id, PlanAction::Revise, Some(UPDATE_PLAN_REQUEST))
    }
}
