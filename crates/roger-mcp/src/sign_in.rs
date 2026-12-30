//! Signs in to the MCP servers a workspace's ACP sessions get, outside any chat.
//!
//! A background claude-agent-acp session with the same servers as a chat makes Claude Code
//! report which need OAuth: the adapter asks for each sign-in as a URL elicitation. Claude
//! Code keeps the token it gets, so later sessions connect without asking. The adapter asks
//! for one server at a time: the next request comes once this one is signed in or skipped.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use roger_runtime::acp_manager::parse_mcp_sign_in;
use roger_runtime::acp_transport::STRIPPED_CREDENTIAL_ENV_VARS;
use roger_runtime::agent_registry::AgentRegistry;
use crate::registry::{AcpMcpCapabilities, McpRegistry};
use roger_backend_models::models::AppSettings;

/// claude-agent-acp gives up on a sign-in 10 minutes after the session starts.
const PROBE_LIFETIME: Duration = Duration::from_secs(11 * 60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// Servers connect in the background after `session/new`; a sign-in request comes once
/// Claude Code finds the server needs one.
const SETTLE_AFTER_SESSION: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum McpSignInStatus {
    NeedsSignIn,
    SigningIn,
    SignedIn,
    /// The adapter stopped waiting; check again for a fresh link.
    Expired,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpSignInServer {
    pub server: String,
    pub status: McpSignInStatus,
    pub url: String,
    #[serde(skip)]
    rpc_id: Value,
    #[serde(skip)]
    elicitation_id: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct McpSignInSnapshot {
    pub workspace_dir: Option<String>,
    pub servers: Vec<McpSignInServer>,
}

struct Probe {
    workspace_dir: String,
    stdin: Arc<Mutex<ChildStdin>>,
    servers: Arc<std::sync::Mutex<Vec<McpSignInServer>>>,
    reader: JoinHandle<()>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        // The reader owns the child, spawned with kill_on_drop.
        self.reader.abort();
    }
}

#[derive(Clone)]
pub struct McpSignIns {
    registry: AgentRegistry,
    mcp: McpRegistry,
    probe: Arc<Mutex<Option<Probe>>>,
}

impl McpSignIns {
    pub fn new(registry: AgentRegistry, mcp: McpRegistry) -> Self {
        Self {
            registry,
            mcp,
            probe: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn snapshot(&self) -> McpSignInSnapshot {
        let guard = self.probe.lock().await;
        match guard.as_ref() {
            Some(p) if !p.reader.is_finished() => McpSignInSnapshot {
                workspace_dir: Some(p.workspace_dir.clone()),
                servers: p.servers.lock().map(|s| s.clone()).unwrap_or_default(),
            },
            _ => McpSignInSnapshot::default(),
        }
    }

    /// Starts a fresh probe for `cwd` and returns the servers that need a sign-in.
    pub async fn check(&self, cwd: &Path, settings: &AppSettings) -> Result<McpSignInSnapshot, String> {
        let mut guard = self.probe.lock().await;
        guard.take();

        let agent = self
            .registry
            .get("claude")
            .filter(|a| a.enabled && a.transport == "acp")
            .ok_or("MCP sign-in needs the Claude ACP agent enabled")?;
        let bin = AgentRegistry::resolve_command(&agent, settings)
            .ok_or_else(|| format!("Could not find '{}' in PATH", agent.command))?;

        let mut cmd = Command::new(&bin);
        cmd.args(&agent.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for var in STRIPPED_CREDENTIAL_ENV_VARS {
            cmd.env_remove(var);
        }
        for (k, v) in &agent.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().map_err(|e| format!("Failed to start Claude ACP: {e}"))?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or("ACP stdin unavailable")?));
        let mut lines = BufReader::new(child.stdout.take().ok_or("ACP stdout unavailable")?).lines();

        write_line(
            &stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": 1,
                    "clientCapabilities": {
                        "fs": { "readTextFile": false, "writeTextFile": false },
                        "terminal": false,
                        "elicitation": { "url": {} }
                    },
                    "clientInfo": { "name": "roger", "version": "0.1.0" }
                }
            }),
        )
        .await?;
        let init = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(msg) = serde_json::from_str::<Value>(line.trim()) {
                    if msg.get("id") == Some(&json!(1)) && msg.get("method").is_none() {
                        return Ok(msg);
                    }
                }
            }
            Err("Claude ACP exited during initialize".to_string())
        })
        .await
        .map_err(|_| "Timed out starting Claude ACP".to_string())??;
        if let Some(err) = init.get("error") {
            return Err(format!("Claude ACP initialize failed: {err}"));
        }

        let caps = AcpMcpCapabilities::from_initialize_response(&init);
        // Registry http servers sign in through Roger's relay, so the probe leaves them out.
        let mcp_servers = self
            .mcp
            .acp_mcp_servers_for(&caps, &agent.id, cwd, None, true);
        write_line(
            &stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "session/new",
                "params": { "cwd": cwd.to_string_lossy(), "mcpServers": mcp_servers }
            }),
        )
        .await?;

        let servers = Arc::new(std::sync::Mutex::new(Vec::<McpSignInServer>::new()));
        let session_ready = Arc::new(std::sync::Mutex::new(None::<Instant>));
        let reader = {
            let servers = servers.clone();
            let session_ready = session_ready.clone();
            let stdin = stdin.clone();
            let mcp = self.mcp.clone();
            tokio::spawn(async move {
                let _child = child;
                let deadline = Instant::now() + PROBE_LIFETIME;
                while let Ok(Ok(Some(line))) = tokio::time::timeout_at(deadline, lines.next_line()).await {
                    let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
                        continue;
                    };
                    if msg.get("id") == Some(&json!(2)) && msg.get("method").is_none() {
                        *session_ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                        continue;
                    }
                    let params = msg.get("params").unwrap_or(&Value::Null);
                    match msg.get("method").and_then(Value::as_str) {
                        Some("elicitation/create") => {
                            let Some(rpc_id) = msg.get("id").cloned() else { continue };
                            match parse_mcp_sign_in(params) {
                                Some(req) => {
                                    let mut list = servers.lock().unwrap_or_else(|e| e.into_inner());
                                    list.retain(|s| s.server != req.server);
                                    list.push(McpSignInServer {
                                        server: req.server,
                                        status: McpSignInStatus::NeedsSignIn,
                                        url: req.url,
                                        rpc_id,
                                        elicitation_id: req.elicitation_id,
                                    });
                                }
                                None => {
                                    let _ = write_line(
                                        &stdin,
                                        &json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "action": "decline" } }),
                                    )
                                    .await;
                                }
                            }
                        }
                        Some("elicitation/complete") => {
                            let id = params.get("elicitationId").and_then(Value::as_str).unwrap_or("");
                            let mut list = servers.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(s) = list.iter_mut().find(|s| s.elicitation_id == id) {
                                s.status = McpSignInStatus::SignedIn;
                                mcp.bump_version();
                            }
                        }
                        Some("$/cancel_request") => {
                            let request_id = params.get("requestId");
                            let mut list = servers.lock().unwrap_or_else(|e| e.into_inner());
                            for s in list.iter_mut() {
                                if Some(&s.rpc_id) == request_id && s.status != McpSignInStatus::SignedIn {
                                    s.status = McpSignInStatus::Expired;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            })
        };

        *guard = Some(Probe {
            workspace_dir: cwd.to_string_lossy().to_string(),
            stdin,
            servers: servers.clone(),
            reader,
        });
        drop(guard);

        let give_up = Instant::now() + HANDSHAKE_TIMEOUT;
        loop {
            let ready = *session_ready.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if now >= give_up || ready.is_some_and(|at| now >= at + SETTLE_AFTER_SESSION) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Ok(self.snapshot().await)
    }

    /// Tells the adapter the user is opening `server`'s sign-in link; returns the link.
    pub async fn start(&self, server: &str) -> Result<String, String> {
        let guard = self.probe.lock().await;
        let probe = guard.as_ref().ok_or("No sign-in check is running; check again")?;
        let (rpc_id, url) = {
            let mut list = probe.servers.lock().unwrap_or_else(|e| e.into_inner());
            let entry = list
                .iter_mut()
                .find(|s| s.server == server)
                .ok_or_else(|| format!("MCP server \"{server}\" has no pending sign-in"))?;
            match entry.status {
                McpSignInStatus::NeedsSignIn => {}
                McpSignInStatus::SigningIn => return Ok(entry.url.clone()),
                McpSignInStatus::SignedIn => return Err(format!("Already signed in to \"{server}\"")),
                McpSignInStatus::Expired => return Err("This sign-in link expired; check again".into()),
            }
            entry.status = McpSignInStatus::SigningIn;
            (entry.rpc_id.clone(), entry.url.clone())
        };
        write_line(
            &probe.stdin,
            &json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "action": "accept" } }),
        )
        .await?;
        Ok(url)
    }

    /// Declines `server`'s sign-in, so the adapter moves on to the next server.
    pub async fn skip(&self, server: &str) -> Result<(), String> {
        let guard = self.probe.lock().await;
        let probe = guard.as_ref().ok_or("No sign-in check is running; check again")?;
        let rpc_id = {
            let mut list = probe.servers.lock().unwrap_or_else(|e| e.into_inner());
            let idx = list
                .iter()
                .position(|s| s.server == server && s.status == McpSignInStatus::NeedsSignIn)
                .ok_or_else(|| format!("MCP server \"{server}\" has no pending sign-in"))?;
            list.remove(idx).rpc_id
        };
        write_line(
            &probe.stdin,
            &json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "action": "decline" } }),
        )
        .await
    }
}

async fn write_line(stdin: &Mutex<ChildStdin>, value: &Value) -> Result<(), String> {
    let mut line = value.to_string();
    line.push('\n');
    let mut stdin = stdin.lock().await;
    stdin.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
    stdin.flush().await.map_err(|e| e.to_string())
}
