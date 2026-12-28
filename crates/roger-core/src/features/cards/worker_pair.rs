use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkerPairCardAction {
    Dismiss,
    Probe,
    Pair,
    ToggleAutoSync,
    StartReplaceToken,
    CancelReplaceToken,
}
