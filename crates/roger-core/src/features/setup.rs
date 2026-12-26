use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SetupAction {
    Refresh,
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
