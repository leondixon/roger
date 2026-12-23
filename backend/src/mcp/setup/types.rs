//! Wire types for MCP setup cards. Mirrored in `src/lib/types.ts`. Nothing here ever holds a key
//! or token: cards are persisted and broadcast as they are.

use crate::mcp::client::{ConnectError, ToolInfo};
use crate::mcp::oauth::GrantStatus;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SetupMode {
    Add,
    /// Opened on a saved server.
    Edit,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SetupStep {
    /// Searching for the server.
    Lookup,
    /// Choosing and allowing the exact address or command.
    Address,
    /// Signing in, entering keys, testing.
    Connect,
    /// Choosing agents and repos.
    Access,
    /// The saved server's details.
    Manage,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSource {
    /// Already in Claude's or Antigravity's own config on this Mac.
    Local,
    Registry,
    /// The user typed it, in the card or in their message.
    Typed,
    /// The saved server being edited.
    Saved,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherKind {
    /// The registry checked the publisher owns this domain.
    Domain,
    /// The registry checked the publisher's GitHub account.
    Github,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Publisher {
    pub kind: PublisherKind,
    /// `linear.app` or a GitHub account name.
    pub name: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    Header,
    Env,
}

/// A value the server asks for.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupInput {
    pub name: String,
    pub kind: InputKind,
    pub secret: bool,
    pub required: bool,
    #[serde(default)]
    pub description: String,
    /// Put before what the user types, such as `Bearer `.
    #[serde(default)]
    pub prefix: String,
}

/// One address a candidate offers, when it publishes more than one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AddressOption {
    /// `read_only` | `full`
    pub id: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub source: CandidateSource,
    /// "Claude Code", "Antigravity"; empty for other sources.
    #[serde(default)]
    pub source_label: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub publisher: Option<Publisher>,
    /// `http` | `sse` | `stdio`
    pub transport: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// The exact text the user allows: the URL, or the shell-quoted command line.
    pub target: String,
    #[serde(default)]
    pub options: Vec<AddressOption>,
    #[serde(default)]
    pub inputs: Vec<SetupInput>,
    /// Mentions the requested service but isn't on its domain.
    #[serde(default)]
    pub different_publisher: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthNeed {
    None,
    /// Browser sign-in, or a key.
    SignIn,
    Key,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SetupTest {
    Running,
    Passed { tools: Vec<ToolInfo> },
    Failed { error: ConnectError },
}

/// The saved server, for the Manage step.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedServer {
    pub id: String,
    pub name: String,
    pub target: String,
    pub transport: String,
    pub enabled: bool,
    pub agents: Vec<String>,
    pub repos: Vec<String>,
    /// `oauth` | `key` | `none`
    pub auth: String,
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpSetup {
    pub id: String,
    pub mode: SetupMode,
    pub step: SetupStep,
    /// What was asked for, such as "Linear".
    pub query: String,
    /// The user's own words, shown above the card.
    #[serde(default)]
    pub request_text: Option<String>,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub selected: Option<String>,
    /// Set when the lookup could not reach the registry.
    #[serde(default)]
    pub lookup_error: Option<String>,
    /// `linear` | `slack` when Roger already has tools for this service.
    #[serde(default)]
    pub builtin: Option<String>,
    /// The exact text the user allowed. Cleared whenever the selected target changes.
    #[serde(default)]
    pub approved_target: Option<String>,
    /// Known once the allowed address answered.
    #[serde(default)]
    pub auth: Option<AuthNeed>,
    pub grant: GrantStatus,
    #[serde(default)]
    pub test: Option<SetupTest>,
    /// Repo root to tick first.
    #[serde(default)]
    pub suggested_repo: Option<String>,
    #[serde(default)]
    pub server: Option<SavedServer>,
    /// The saved sign-in stopped working and the card is asking for a new one.
    #[serde(default)]
    pub sign_in_expired: bool,
    /// Asked to remove the server: the card opens on its remove confirmation.
    #[serde(default)]
    pub confirm_remove: bool,
    pub created_at: String,
}

/// Broadcast as `mcp_setup_updated`; `setup` is null once the card is finished or dismissed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpSetupUpdate {
    pub setup_id: String,
    pub setup: Option<McpSetup>,
}
