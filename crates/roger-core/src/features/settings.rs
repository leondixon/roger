use crate::{KeyCode, Modifiers};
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
    /// Asks before something that can't be undone, or withdraws the question.
    Confirm(Option<String>),
    /// Waits for the next key chord.
    Record(RecordTarget),
    KeyPressed {
        key: KeyCode,
        modifiers: Modifiers,
    },
    /// Opens or closes the form for a new shortcut.
    ShowShortcutForm(bool),
    SetShortcutCommand(String),
    SaveNewShortcut,
    SubmitAgent,
    DeleteAgent(String),
    EditMcp(String),
    ResetMcpForm,
    SetMcpJson(bool),
    SetMcpTransport(String),
    SubmitMcp,
    ImportDiscovered(String),
    DeleteMcp(String),
    SetUpWithCard,
    RefreshProviders,
    SelectProfile(FallbackProfile),
    NamePreset(bool),
    DeletePreset(String),
    ClearRoutingFeedback,
    SetPairAutoSync(bool),
    PairWorker,
    DeleteWorker(String),
    ToggleReveal(String),
    SaveCredentials,
    SaveCliPaths,
}

/// What a recorded key chord is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordTarget {
    QuickEntry,
    NewShortcut,
    Shortcut(String),
}

/// Which models are being chosen: the usual ones, or those used when a provider runs out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FallbackProfile {
    #[default]
    All,
    ClaudeLimit,
    AntigravityLimit,
}
