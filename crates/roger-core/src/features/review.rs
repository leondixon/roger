use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ReviewAction {
    Merge {
        task_id: String,
        choice: MergeChoice,
    },
    CheckAgain(String),
    DismissBlocker(String),
    FixManually {
        task_id: String,
        manual: bool,
    },
    CopyWorktreePath(String),
    ShowAllBlockerFiles(String),
    ShowDomain {
        task_id: String,
        paths: Vec<String>,
        label: String,
    },
    ToggleRawSummary(String),
    Accept(String),
    Approve(String),
    Done(String),
    DismissPushFailure(String),
    DismissMissingWorktree(String),
    AskClose(String),
    CancelClose(String),
    CloseUnmerged(String),
    AskMergeAnyway(String),
    CancelMergeAnyway(String),
    Delete(String),
    Submit(String),
    SendFollowup(String),
    FocusFollowup(String),
    StartThreads(String),
    ToggleSuggestion {
        task_id: String,
        action_id: String,
    },
    SelectSuggestions {
        task_id: String,
        all: bool,
    },
    SetTargetProject {
        task_id: String,
        project_id: String,
    },
    SetTargetNode {
        task_id: String,
        node_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MergeChoice {
    Default,
    ShipNow,
    StashAndMerge,
    CommitWipAndMerge,
    ResolveAndMerge,
    ResolveThenReview,
    RetryPush,
    FixChecks,
    MergeAnyway,
}
