use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ResultsAction {
    Toggle {
        decision_id: String,
        task_id: String,
    },
    Compare {
        decision_id: String,
        comparing: bool,
    },
    Continue {
        decision_id: String,
        picked_ids: Vec<String>,
    },
    Plan {
        decision_id: String,
        picked_ids: Vec<String>,
    },
    PlanInRepo {
        decision_id: String,
        project_id: String,
    },
    SendNote {
        decision_id: String,
    },
    ConfirmClose {
        decision_id: String,
        confirming: bool,
    },
    CloseKeep {
        decision_id: String,
    },
    DeleteEverything {
        decision_id: String,
    },
    Resume {
        task_id: String,
    },
    Remove {
        task_id: String,
    },
}
