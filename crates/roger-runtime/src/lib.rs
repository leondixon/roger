//! Shared agent runtime domain:
//! - `acp_transport`: deep JSON-RPC ACP transport seam used by interactive chats
//! - `acp_manager`: interactive chat ACP session lifecycle, permissions, MCP notices, session tokens
//! - `agent_registry`: agent definitions and executable resolution
//! - `agent_updates`: CLI version checks and in-place agent updates
//! - `engine_errors`: engine display names and the user-facing errors for an unusable engine
//! - `engine_probe`: whether an engine can really open an ACP session
//! - `process_tree`: cleanup of processes an agent turn leaves behind
//! - `providers`: provider CLI discovery, model catalogs, warm ACP pool, and quota/usage polling

pub mod acp_manager;
pub mod acp_transport;
pub mod agent_registry;
pub mod agent_updates;
pub mod build_slots;
pub mod build_team;
pub mod compute_monitor;
pub mod engine_errors;
pub mod engine_probe;
pub mod keep_awake;
pub mod oneshot;
pub mod process_tree;
pub mod provider_limits;
pub mod providers;
pub mod reply_text;
pub mod secret_redactor;

pub struct ReceiverStream<T>(tokio::sync::mpsc::Receiver<T>);

impl<T> ReceiverStream<T> {
    pub fn new(rx: tokio::sync::mpsc::Receiver<T>) -> Self {
        Self(rx)
    }
}

impl<T> futures_util::Stream for ReceiverStream<T> {
    type Item = T;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}
pub mod locate;
pub mod setup;
pub mod terminal;
pub mod toolchain;
