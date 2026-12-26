use roger_core::{NativeAction, UiCommand};
use roger_protocol::{ApiCommand, ClientWsMessage, StreamCommand, StreamTarget};
use std::path::PathBuf;

/// why: the state only asks; its owner does the work and reports through the `apply_*` methods.
#[derive(Debug, Clone, PartialEq)]
pub enum BackendEffect {
    Api(Box<ApiCommand>),
    /// why: the commands run one after another, not at once.
    Batch(Vec<ApiCommand>),
    Stream(Box<StreamCommand>),
    StopStream(StreamTarget),
    Upload {
        draft: String,
        key: String,
        path: PathBuf,
    },
    Socket(ClientWsMessage),
    SavePrefs,
    RefreshBootstrap,
    Reconnect,
    ReloadTokens,
    ReloadViews,
    ReloadDevBackend,
    ToggleQuickEntry,
    Native(NativeAction),
    Ui(UiCommand),
}

impl BackendEffect {
    pub fn is_mutating(&self) -> bool {
        match self {
            Self::Api(command) => command.is_mutating(),
            Self::Batch(commands) => commands.iter().any(ApiCommand::is_mutating),
            Self::Stream(_) | Self::Upload { .. } | Self::Socket(_) => true,
            Self::StopStream(_)
            | Self::SavePrefs
            | Self::RefreshBootstrap
            | Self::Reconnect
            | Self::ReloadTokens
            | Self::ReloadViews
            | Self::ReloadDevBackend
            | Self::ToggleQuickEntry
            | Self::Native(_)
            | Self::Ui(_) => false,
        }
    }
}
