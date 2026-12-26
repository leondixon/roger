use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SetupAction {
    Refresh,
    /// Saves the chosen models and closes setup once they are saved.
    Finish(Value),
    ChooseModels,
    UseRecommended,
    ApplyPreset(String),
    /// Replaces one tier of the draft. `writers` is the remembered build writers after the pick.
    Pick {
        /// A tier name such as `main`.
        tier: String,
        agent: String,
        model: String,
        writers: Option<Value>,
    },
    Save,
    ShowOtherTools(bool),
}
