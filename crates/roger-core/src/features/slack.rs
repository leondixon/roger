use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SlackAction {
    Open(String),
    Back,
    Retry(String),
    Draft {
        id: String,
        text: String,
    },
    Send(String),
    ToggleWatch,
    Watch(String),
    StopWatching(String),
    ToggleTick {
        id: String,
        ts: String,
    },
    Add {
        id: String,
        target: SlackAddTarget,
        done: String,
    },
    SetPaneCollapsed(bool),
}

/// Where messages picked from a Slack thread go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SlackAddTarget {
    PlanReply {
        decision_id: String,
    },
    QuestionNote {
        decision_id: String,
        question_id: String,
    },
    DecisionNote {
        decision_id: String,
    },
    Followup {
        task_id: String,
    },
}
