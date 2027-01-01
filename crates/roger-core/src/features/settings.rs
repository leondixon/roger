use crate::{KeyCode, Modifiers};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SettingsAction {
    Patch(Value),
    RevokeApproval(String),
    RevokeProjectApprovals(String),
    SaveShortcut {
        id: Option<String>,
        keys: String,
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
    Confirm(Option<String>),
    Record(RecordTarget),
    KeyPressed {
        key: KeyCode,
        modifiers: Modifiers,
    },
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
    RefreshIntegrations,
    SelectProfile(FallbackProfile),
    PickTier {
        profile: FallbackProfile,
        pick: TierPick,
    },
    ResetFallback(FallbackProfile),
    PickModelFamily {
        agent: String,
        family: String,
    },
    PickModelEffort {
        agent: String,
        effort: String,
    },
    ApplyPreset(String),
    SavePreset,
    UpdatePreset(String),
    NamePreset(bool),
    DeletePreset(String),
    ClearRoutingFeedback,
    ResetBuiltinWorkType(String),
    SetPairAutoSync(bool),
    ToggleWorkerExpanded(String),
    PairWorker,
    DeleteWorker(String),
    UpdateBusyWorker {
        id: String,
        force: bool,
    },
    ToggleReveal(String),
    PickAgentModel(String),
    SaveCredentials,
    SaveVaultConfig,
    ClearVaultConfig,
    TestVaultConnection,
    SaveTypedFields,
    CheckForUpdate,
    RefreshMcp,
    FocusSetting(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordTarget {
    QuickEntry,
    NewShortcut,
    Shortcut(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FallbackProfile {
    #[default]
    All,
    ClaudeLimit,
    AntigravityLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TierPick {
    Model { tier: String, option: String },
    Effort { tier: String, effort: String },
}
