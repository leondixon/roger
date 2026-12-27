mod catalog;
mod change;
mod exchange;
mod journal;
mod marks;
mod merge;
mod rows;

pub use catalog::{Catalog, Home, Table};
pub use change::{Change, Page, Refusal, RefusalReason};
pub use exchange::{Accepted, Applied, Hooks};
pub use journal::{Audience, Journal};
pub use marks::Mark;

pub const PROTOCOL: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("sync storage: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("sync data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("'{0}' is not a synced table")]
    UnknownTable(String),
    #[error("{table} has an unexpected column '{column}'")]
    UnknownColumn { table: String, column: String },
    #[error("{table}.{column} holds data that cannot be synced")]
    Unsupported { table: String, column: String },
    #[error("{table} '{id}' could not be saved: {reason}")]
    Row {
        table: String,
        id: String,
        reason: String,
    },
    #[error("{0}")]
    Domain(String),
}

pub type Result<T> = std::result::Result<T, SyncError>;
