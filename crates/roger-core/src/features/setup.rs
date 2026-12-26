use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SetupAction {
    Refresh,
    /// Saves the chosen models and closes setup once they are saved.
    Finish(Value),
    ChooseModels,
    ShowEngines,
    UseRecommended,
    ApplyPreset(String),
    Pick(crate::TierPick),
    Save,
    ShowFallbackSettings,
    ShowOtherTools(bool),
}
