//! MCP (Model Context Protocol) domain:
//! - `registry`: persisted & workspace-trusted MCP server registry
//! - `secrets`: encrypted keys and sign-ins for registry servers
//! - `oauth`: Roger's own browser sign-in to registry servers
//! - `relay`: passes agents' calls to registry servers, adding credentials
//! - `client`: tests a server and lists its tools
//! - `setup`: setup cards, from lookup and approval to a saved server
//! - `sign_in`: sign-in probes for servers a workspace declares, which Claude Code signs in to

pub mod client;
pub mod oauth;
pub mod registry;
pub mod relay;
pub mod secrets;
pub mod server;
pub mod setup;
pub mod sign_in;
