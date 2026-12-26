use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SettingsAction {
    /// Only the keys present are changed.
    Patch(Value),
    RevokeApproval(String),
    RevokeProjectApprovals(String),
    /// Replaces the shortcut with the same id, or adds it.
    SaveShortcut {
        id: Option<String>,
        keys: String,
        /// A command name such as `toggle-theme`.
        command: String,
        enabled: bool,
    },
    RemoveShortcut(String),
    LoadUsage {
        refresh: bool,
    },
    LoadModels {
        refresh: bool,
    },
}
