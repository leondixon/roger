//! Shared agent runtime domain:
//! - `acp_transport`: deep JSON-RPC ACP transport seam used by interactive chats
//! - `acp_manager`: interactive chat ACP session lifecycle, permissions, MCP notices, session tokens
//! - `agent_registry`: agent definitions and executable resolution
//! - `agent_updates`: CLI version checks and in-place agent updates
//! - `build_slots`: the queue that limits builds and tests across all threads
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
pub mod process_tree;
pub mod provider_limits;
pub mod providers;
