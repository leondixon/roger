use roger_core::{NativeAction, UiCommand};
use roger_protocol::{ApiCommand, ClientWsMessage, StreamCommand, StreamTarget};
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
pub enum HubEffect {
    Test {
        address: String,
        token: Option<String>,
    },
    Connect {
        address: String,
        token: Option<String>,
    },
    Disconnect,
    ClearToken,
    TransferCheck {
        node_id: String,
    },
    TransferStart {
        node_id: String,
    },
    TransferFinish {
        target: String,
    },
    TransferAcknowledge,
}

impl fmt::Debug for HubEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Test { address, token } => f
                .debug_struct("Test")
                .field("address", address)
                .field("token", &token.as_ref().map(|_| "[redacted]"))
                .finish(),
            Self::Connect { address, token } => f
                .debug_struct("Connect")
                .field("address", address)
                .field("token", &token.as_ref().map(|_| "[redacted]"))
                .finish(),
            Self::Disconnect => f.write_str("Disconnect"),
            Self::ClearToken => f.write_str("ClearToken"),
            Self::TransferCheck { node_id } => f
                .debug_struct("TransferCheck")
                .field("node_id", node_id)
                .finish(),
            Self::TransferStart { node_id } => f
                .debug_struct("TransferStart")
                .field("node_id", node_id)
                .finish(),
            Self::TransferFinish { target } => f
                .debug_struct("TransferFinish")
                .field("target", target)
                .finish(),
            Self::TransferAcknowledge => f.write_str("TransferAcknowledge"),
        }
    }
}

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
    Hub(HubEffect),
    RefreshBootstrap,
    Reconnect,
    ReloadTokens,
    ReloadViews,
    ReloadDevBackend,
    RestartBackend,
    SetDevAutoSync(bool),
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
            | Self::Hub(_)
            | Self::RefreshBootstrap
            | Self::Reconnect
            | Self::ReloadTokens
            | Self::ReloadViews
            | Self::ReloadDevBackend
            | Self::RestartBackend
            | Self::SetDevAutoSync(_)
            | Self::ToggleQuickEntry
            | Self::Native(_)
            | Self::Ui(_) => false,
        }
    }
}
