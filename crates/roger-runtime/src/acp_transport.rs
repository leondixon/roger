//! Shared ACP (Agent Client Protocol) JSON-RPC transport seam.
//!
//! Interactive chats (`runtime::acp_manager`) cross this seam for:
//! - line-delimited JSON-RPC framing over child stdio,
//! - `initialize` handshake & capability negotiation,
//! - MCP server list assembly,
//! - session open (`session/fork` -> `session/resume` -> `session/load` -> `session/new`),
//! - mode/model/effort configuration & prompt/cancel dispatch,
//! - common ACP payload parsers (`configOptions`, content text, usage counters, permission auto-approval).

use serde_json::{json, Value};

pub struct RelayEndpoint {
    pub base_url: String,
    pub token: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AcpMcpCapabilities {
    pub http: bool,
    pub sse: bool,
}

impl AcpMcpCapabilities {
    pub fn from_initialize_response(init_resp: &Value) -> Self {
        let caps = init_resp.pointer("/result/agentCapabilities");
        let mcp = caps.and_then(|c| {
            c.get("mcpCapabilities")
                .or_else(|| c.get("mcp_capabilities"))
        });
        let http = mcp
            .and_then(|m| m.get("http"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sse = mcp
            .and_then(|m| m.get("sse"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Self { http, sse }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatMcpProfile {
    Normal,
    Orchestrator,
    TaskWorker,
}

pub trait McpServerProvider: Send + Sync {
    fn version(&self) -> u64;
    fn assemble_acp_servers(
        &self,
        mcp_caps: &AcpMcpCapabilities,
        agent_id: &str,
        cwd: &Path,
        port: u16,
        session_token: &str,
        profile: ChatMcpProfile,
    ) -> Vec<Value>;
}
use std::future::Future;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

/// The token the UI authenticates with. A child that inherits it can act as the user.
pub const BACKEND_AUTH_TOKEN_ENV: &str = "ROGER_AUTH_TOKEN";

/// The app's own credentials, which no agent process may inherit.
const INTEGRATION_CREDENTIAL_ENV_VARS: [&str; 5] = [
    BACKEND_AUTH_TOKEN_ENV,
    "LINEAR_API_KEY",
    "SLACK_BOT_TOKEN",
    "SLACK_USER_TOKEN",
    "SLACK_APP_TOKEN",
];

pub fn strip_integration_credentials(cmd: &mut std::process::Command) {
    for var in INTEGRATION_CREDENTIAL_ENV_VARS {
        cmd.env_remove(var);
    }
}

pub const STRIPPED_CREDENTIAL_ENV_VARS: [&str; 7] = [
    BACKEND_AUTH_TOKEN_ENV,
    "LINEAR_API_KEY",
    "SLACK_BOT_TOKEN",
    "SLACK_USER_TOKEN",
    "SLACK_APP_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
];

/// Approval-gated MCP calls stay open until the user answers, but Claude Code aborts HTTP tool calls
/// after 60s per request and 5 minutes idle. Its ACP adapter drops per-server timeouts, so these
/// apply to every MCP server in the session.
pub const CLAUDE_MCP_WAIT_ENV: [(&str, &str); 2] = [
    ("MCP_TOOL_TIMEOUT", "2147483647"),
    ("CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT", "0"),
];

pub const HANDSHAKE_TIMEOUT_SECS: u64 = 30;
pub const CONTROL_TIMEOUT_SECS: u64 = 5;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcpSessionCapabilities {
    pub supports_resume: bool,
    pub supports_load: bool,
    pub supports_fork: bool,
}

impl AcpSessionCapabilities {
    pub fn can_reopen(&self) -> bool {
        self.supports_resume || self.supports_load
    }

    pub fn from_initialize_response(init_resp: &Value) -> Self {
        let caps = init_resp.pointer("/result/agentCapabilities");
        let supports_resume = caps
            .and_then(|c| {
                c.pointer("/sessionCapabilities/resume")
                    .or_else(|| c.pointer("/session_capabilities/resume"))
            })
            .is_some();
        let supports_load = caps
            .and_then(|c| {
                c.get("loadSession")
                    .or_else(|| c.get("load_session"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false)
            || caps
                .and_then(|c| {
                    c.pointer("/sessionCapabilities/load")
                        .or_else(|| c.pointer("/session_capabilities/load"))
                })
                .is_some();
        let supports_fork = caps
            .and_then(|c| {
                c.pointer("/sessionCapabilities/fork")
                    .or_else(|| c.pointer("/session_capabilities/fork"))
            })
            .is_some();

        Self {
            supports_resume,
            supports_load,
            supports_fork,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AcpInitializeResult {
    pub mcp_caps: AcpMcpCapabilities,
    pub session_caps: AcpSessionCapabilities,
    pub agent_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AcpClientInitOptions {
    pub client_name: String,
    pub client_version: String,
    pub advertise_notices_and_elicitation: bool,
    /// Makes the Claude adapter list each model's reasoning efforts.
    pub advertise_reasoning_efforts: bool,
}

impl AcpClientInitOptions {
    pub fn interactive() -> Self {
        Self {
            client_name: "roger".to_string(),
            client_version: "0.1.0".to_string(),
            advertise_notices_and_elicitation: true,
            advertise_reasoning_efforts: false,
        }
    }

    pub fn probe() -> Self {
        Self {
            client_name: "roger".to_string(),
            client_version: "0.1.0".to_string(),
            advertise_notices_and_elicitation: false,
            advertise_reasoning_efforts: true,
        }
    }

    fn client_capabilities_json(&self) -> Value {
        let mut caps = if self.advertise_notices_and_elicitation {
            json!({
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false,
                "session": { "notices": {} },
                "elicitation": { "url": {} }
            })
        } else {
            json!({
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false
            })
        };
        if self.advertise_reasoning_efforts {
            caps["_meta"] = json!({
                "jetbrains": {
                    "air": { "reasoningEfforts": true, "recommendedConfigValue": true }
                }
            });
        }
        caps
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcpConfigOptionState {
    pub current_model: Option<String>,
    pub current_effort: Option<String>,
    pub supports_config_model: bool,
    pub supports_config_effort: bool,
}

impl AcpConfigOptionState {
    pub fn from_response(resp: &Value) -> Self {
        let Some(opts) = resp
            .pointer("/result/configOptions")
            .or_else(|| resp.get("configOptions"))
            .and_then(Value::as_array)
        else {
            return Self::default();
        };
        let mut state = Self::default();
        for opt in opts {
            match opt.get("id").and_then(Value::as_str) {
                Some("model") => {
                    state.supports_config_model = true;
                    state.current_model = opt
                        .get("currentValue")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                Some("effort") => {
                    state.supports_config_effort = true;
                    state.current_effort = opt
                        .get("currentValue")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty() && s != "default");
                }
                _ => {}
            }
        }
        state
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpSessionOpenMode {
    Forked,
    Resumed,
    Loaded,
    Created,
}

impl AcpSessionOpenMode {
    pub fn is_resumed_or_loaded(self) -> bool {
        matches!(self, Self::Resumed | Self::Loaded)
    }
}

pub struct AcpSessionOpenRequest<'a> {
    pub cwd: &'a str,
    pub mcp_servers: &'a [Value],
    pub existing_session_id: Option<&'a str>,
    pub fork_session: bool,
    /// Agent-specific session options, sent as `_meta`.
    pub meta: Option<&'a Value>,
}

impl AcpSessionOpenRequest<'_> {
    fn with_meta(&self, mut params: Value) -> Value {
        if let Some(meta) = self.meta {
            params["_meta"] = meta.clone();
        }
        params
    }
}

#[derive(Debug, Clone)]
pub struct OpenedAcpSession {
    pub session_id: String,
    pub mode: AcpSessionOpenMode,
    pub config_state: AcpConfigOptionState,
    pub current_model: Option<String>,
    pub current_permission_mode: String,
}

pub fn extract_content_text(update: &Value) -> Option<String> {
    if let Some(content) = update.get("content") {
        if let Some(text) = content.get("text").and_then(Value::as_str) {
            return Some(text.to_string());
        }
        if let Some(arr) = content.as_array() {
            let mut out = String::new();
            for item in arr {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    out.push_str(text);
                } else if let Some(text) = item.pointer("/content/text").and_then(Value::as_str) {
                    out.push_str(text);
                }
            }
            if !out.is_empty() {
                return Some(out);
            }
        }
        if let Some(s) = content.as_str() {
            return Some(s.to_string());
        }
    }
    update
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Reads the first matching `u64` field across a set of JSON key aliases.
pub fn read_u64_field(obj: &Value, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(n) = obj.get(*k).and_then(Value::as_u64) {
            return Some(n);
        }
    }
    None
}

pub struct AcpTransport {
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

impl AcpTransport {
    pub fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            stdin,
            stdout: BufReader::new(stdout).lines(),
            next_id: 0,
        }
    }

    pub fn next_rpc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn stdout_mut(&mut self) -> &mut Lines<BufReader<ChildStdout>> {
        &mut self.stdout
    }

    pub async fn send_json(&mut self, value: &Value) -> Result<(), String> {
        let mut line =
            serde_json::to_string(value).map_err(|e| format!("JSON encode error: {e}"))?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Failed writing to ACP agent stdin: {e}"))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| format!("Failed flushing ACP agent stdin: {e}"))?;
        Ok(())
    }

    pub async fn send_request(&mut self, method: &str, params: Value) -> Result<u64, String> {
        let id = self.next_rpc_id();
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))
        .await?;
        Ok(id)
    }

    pub async fn send_notification(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }))
        .await
    }

    /// Reads line-delimited JSON-RPC messages until the response matching `target_id` arrives.
    ///
    /// Every non-matching JSON message (notifications or agent-initiated requests) is passed to
    /// `on_incoming`. If `on_incoming` returns `Some(reply)`, that JSON-RPC message is written
    /// back to the agent's stdin.
    pub async fn read_until_response<F, Fut>(
        &mut self,
        target_id: u64,
        timeout: Duration,
        mut on_incoming: F,
    ) -> Result<Value, String>
    where
        F: FnMut(Value) -> Fut,
        Fut: Future<Output = Option<Value>>,
    {
        let fut = async {
            while let Ok(Some(line)) = self.stdout.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if val.get("id").and_then(Value::as_u64) == Some(target_id)
                    && val.get("method").is_none()
                {
                    return Ok(val);
                }
                if let Some(reply) = on_incoming(val).await {
                    let _ = self.send_json(&reply).await;
                }
            }
            Err("ACP process closed stdout before responding".to_string())
        };
        tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| "Timed out waiting for ACP JSON-RPC response".to_string())?
    }

    /// Sends an ACP `initialize` request, verifies no protocol error was returned, and parses
    /// both MCP and session capabilities from the response.
    pub async fn initialize<F, Fut>(
        &mut self,
        opts: &AcpClientInitOptions,
        timeout: Duration,
        on_incoming: F,
    ) -> Result<AcpInitializeResult, String>
    where
        F: FnMut(Value) -> Fut,
        Fut: Future<Output = Option<Value>>,
    {
        let init_id = self
            .send_request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": opts.client_capabilities_json(),
                    "clientInfo": {
                        "name": opts.client_name,
                        "version": opts.client_version
                    }
                }),
            )
            .await?;
        let resp = self
            .read_until_response(init_id, timeout, on_incoming)
            .await?;
        if let Some(err) = resp.get("error") {
            return Err(format!("ACP initialize error: {err}"));
        }
        let mcp_caps = AcpMcpCapabilities::from_initialize_response(&resp);
        let session_caps = AcpSessionCapabilities::from_initialize_response(&resp);
        let agent_version = resp
            .pointer("/result/agentInfo/version")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        Ok(AcpInitializeResult {
            mcp_caps,
            session_caps,
            agent_version,
        })
    }

    /// Opens an ACP session, attempting `session/fork` (if requested & supported),
    /// `session/resume`, and `session/load` for `existing_session_id` before falling back to
    /// `session/new`.
    pub async fn open_session<F, Fut>(
        &mut self,
        req: &AcpSessionOpenRequest<'_>,
        caps: &AcpSessionCapabilities,
        timeout: Duration,
        mut on_incoming: F,
    ) -> Result<OpenedAcpSession, String>
    where
        F: FnMut(Value) -> Fut,
        Fut: Future<Output = Option<Value>>,
    {
        let mut opened: Option<(Value, AcpSessionOpenMode, Option<String>)> = None;

        if let Some(existing_sid) = req
            .existing_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if req.fork_session && caps.supports_fork {
                if let Ok(fork_id) = self
                    .send_request(
                        "session/fork",
                        req.with_meta(json!({
                            "sessionId": existing_sid,
                            "cwd": req.cwd,
                            "mcpServers": req.mcp_servers
                        })),
                    )
                    .await
                {
                    if let Ok(resp) = self
                        .read_until_response(fork_id, timeout, &mut on_incoming)
                        .await
                    {
                        if resp.get("error").is_none() {
                            opened = Some((resp, AcpSessionOpenMode::Forked, None));
                        }
                    }
                }
            }

            if opened.is_none() && caps.supports_resume {
                if let Ok(resume_id) = self
                    .send_request(
                        "session/resume",
                        req.with_meta(json!({
                            "sessionId": existing_sid,
                            "cwd": req.cwd,
                            "mcpServers": req.mcp_servers
                        })),
                    )
                    .await
                {
                    if let Ok(resp) = self
                        .read_until_response(resume_id, timeout, &mut on_incoming)
                        .await
                    {
                        if resp.get("error").is_none() {
                            opened = Some((
                                resp,
                                AcpSessionOpenMode::Resumed,
                                Some(existing_sid.to_string()),
                            ));
                        }
                    }
                }
            }

            if opened.is_none() && caps.supports_load {
                if let Ok(load_id) = self
                    .send_request(
                        "session/load",
                        req.with_meta(json!({
                            "sessionId": existing_sid,
                            "cwd": req.cwd,
                            "mcpServers": req.mcp_servers
                        })),
                    )
                    .await
                {
                    if let Ok(resp) = self
                        .read_until_response(load_id, timeout, &mut on_incoming)
                        .await
                    {
                        if resp.get("error").is_none() {
                            opened = Some((
                                resp,
                                AcpSessionOpenMode::Loaded,
                                Some(existing_sid.to_string()),
                            ));
                        }
                    }
                }
            }
        }

        let (resp, mode, fallback_sid) = match opened {
            Some(found) => found,
            None => {
                let new_id = self
                    .send_request(
                        "session/new",
                        req.with_meta(json!({
                            "cwd": req.cwd,
                            "mcpServers": req.mcp_servers
                        })),
                    )
                    .await?;
                let resp = self
                    .read_until_response(new_id, timeout, &mut on_incoming)
                    .await?;
                if let Some(err) = resp.get("error") {
                    return Err(format!("ACP session/new error: {err}"));
                }
                (resp, AcpSessionOpenMode::Created, None)
            }
        };

        let session_id = resp
            .pointer("/result/sessionId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or(fallback_sid)
            .ok_or_else(|| "ACP session response missing sessionId".to_string())?;

        let config_state = AcpConfigOptionState::from_response(&resp);
        let current_model = resp
            .pointer("/result/models/currentModelId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| config_state.current_model.clone());
        let current_permission_mode = resp
            .pointer("/result/modes/currentModeId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| "default".to_string());

        Ok(OpenedAcpSession {
            session_id,
            mode,
            config_state,
            current_model,
            current_permission_mode,
        })
    }

    pub async fn set_mode<F, Fut>(
        &mut self,
        session_id: &str,
        mode_id: &str,
        timeout: Duration,
        on_incoming: F,
    ) -> Result<Value, String>
    where
        F: FnMut(Value) -> Fut,
        Fut: Future<Output = Option<Value>>,
    {
        let rpc_id = self
            .send_request(
                "session/set_mode",
                json!({
                    "sessionId": session_id,
                    "modeId": mode_id
                }),
            )
            .await?;
        self.read_until_response(rpc_id, timeout, on_incoming).await
    }

    pub async fn set_model<F, Fut>(
        &mut self,
        session_id: &str,
        model_id: &str,
        supports_config_model: bool,
        timeout: Duration,
        on_incoming: F,
    ) -> Result<AcpConfigOptionState, String>
    where
        F: FnMut(Value) -> Fut,
        Fut: Future<Output = Option<Value>>,
    {
        let (method, params) = if supports_config_model {
            (
                "session/set_config_option",
                json!({
                    "sessionId": session_id,
                    "configId": "model",
                    "value": model_id
                }),
            )
        } else {
            (
                "session/set_model",
                json!({
                    "sessionId": session_id,
                    "modelId": model_id
                }),
            )
        };
        let rpc_id = self.send_request(method, params).await?;
        let resp = self
            .read_until_response(rpc_id, timeout, on_incoming)
            .await?;
        Ok(AcpConfigOptionState::from_response(&resp))
    }

    pub async fn set_effort<F, Fut>(
        &mut self,
        session_id: &str,
        effort: &str,
        timeout: Duration,
        on_incoming: F,
    ) -> Result<Value, String>
    where
        F: FnMut(Value) -> Fut,
        Fut: Future<Output = Option<Value>>,
    {
        let rpc_id = self
            .send_request(
                "session/set_config_option",
                json!({
                    "sessionId": session_id,
                    "configId": "effort",
                    "value": effort
                }),
            )
            .await?;
        self.read_until_response(rpc_id, timeout, on_incoming).await
    }

    pub async fn send_prompt(
        &mut self,
        session_id: &str,
        prompt_text: &str,
    ) -> Result<u64, String> {
        self.send_request(
            "session/prompt",
            json!({
                "sessionId": session_id,
                "prompt": [
                    {
                        "type": "text",
                        "text": prompt_text
                    }
                ]
            }),
        )
        .await
    }

    pub async fn send_cancel(&mut self, session_id: &str) -> Result<(), String> {
        self.send_notification("session/cancel", json!({ "sessionId": session_id }))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_capabilities_parsing_variants() {
        let camel = json!({
            "result": {
                "agentCapabilities": {
                    "loadSession": true,
                    "sessionCapabilities": {
                        "resume": {},
                        "fork": {}
                    }
                }
            }
        });
        let caps = AcpSessionCapabilities::from_initialize_response(&camel);
        assert!(caps.supports_resume);
        assert!(caps.supports_load);
        assert!(caps.supports_fork);

        let snake = json!({
            "result": {
                "agentCapabilities": {
                    "session_capabilities": {
                        "load": {}
                    }
                }
            }
        });
        let caps2 = AcpSessionCapabilities::from_initialize_response(&snake);
        assert!(!caps2.supports_resume);
        assert!(caps2.supports_load);
        assert!(!caps2.supports_fork);
    }

    #[test]
    fn test_config_option_state_parsing() {
        let resp = json!({
            "result": {
                "configOptions": [
                    { "id": "model", "currentValue": "opus" },
                    { "id": "effort", "currentValue": "High" }
                ]
            }
        });
        let state = AcpConfigOptionState::from_response(&resp);
        assert_eq!(state.current_model.as_deref(), Some("opus"));
        assert_eq!(state.current_effort.as_deref(), Some("high"));
        assert!(state.supports_config_model);
        assert!(state.supports_config_effort);

        let default_eff = json!({
            "configOptions": [
                { "id": "effort", "currentValue": "default" }
            ]
        });
        let state2 = AcpConfigOptionState::from_response(&default_eff);
        assert_eq!(state2.current_effort, None);
        assert!(state2.supports_config_effort);
    }

    #[test]
    fn test_extract_content_text_shapes() {
        assert_eq!(
            extract_content_text(&json!({ "content": { "type": "text", "text": "hi" } })).as_deref(),
            Some("hi")
        );
        assert_eq!(
            extract_content_text(&json!({ "content": [{ "text": "a" }, { "text": "b" }] }))
                .as_deref(),
            Some("ab")
        );
        assert_eq!(
            extract_content_text(&json!({ "text": "fallback" })).as_deref(),
            Some("fallback")
        );
    }
}
