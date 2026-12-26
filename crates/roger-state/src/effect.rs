use roger_core::{NativeAction, UiCommand};
use roger_protocol::{ApiCommand, ClientWsMessage, StreamCommand, StreamTarget};
use std::path::PathBuf;

/// Work the state asks its owner to do. Results come back through `AppState::apply_response`,
/// `apply_failure`, `apply_stream_event` and `apply_upload`.
#[derive(Debug, Clone, PartialEq)]
pub enum BackendEffect {
    Api(Box<ApiCommand>),
    /// Runs one command after another.
    Batch(Vec<ApiCommand>),
    Stream(Box<StreamCommand>),
    /// Closes the connection of a reply this app started.
    StopStream(StreamTarget),
    Upload {
        draft: String,
        key: String,
        path: PathBuf,
    },
    Socket(ClientWsMessage),
    SavePrefs,
    RefreshBootstrap,
    /// Opens a new connection to the backend and loads everything again.
    Reconnect,
    ReloadTokens,
    ReloadViews,
    ReloadDevBackend,
    ToggleQuickEntry,
    Native(NativeAction),
    /// A command for the toolkit, such as scrolling to an element.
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
