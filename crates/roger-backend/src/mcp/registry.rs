use crate::mcp::oauth::{drop_stale_grant, grant_secret_name};
use crate::mcp::secrets::{write_private, SecretStore};
use crate::mcp::server::build_acp_http_entry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const WORKSPACE_CACHE_LIMIT: usize = 256;
const WORKSPACE_CACHE_TTL: Duration = Duration::from_secs(30);

fn default_true() -> bool {
    true
}

fn default_stdio() -> String {
    "stdio".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpServerConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_stdio")]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Agent ids that get this server; empty means all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<String>,
    /// Absolute repo roots that get this server, worktrees included; empty means all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    /// Header names whose values are in the secret store.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_headers: Vec<String>,
    /// Environment variable names whose values are in the secret store.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<String>,
    /// Roger signs in to this server and the relay adds the token.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oauth: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpsertMcpServerReq {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_stdio")]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Agent ids that get this server; empty means all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<String>,
    /// Absolute repo roots that get this server, worktrees included; empty means all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    #[serde(default)]
    pub oauth: bool,
}

/// Keys for one server, by header or variable name. Never serialized or logged.
#[derive(Clone, Default)]
pub struct ServerSecrets {
    pub headers: HashMap<String, String>,
    pub env: HashMap<String, String>,
}

pub use roger_runtime::acp_transport::{AcpMcpCapabilities, RelayEndpoint};

/// Why the relay won't forward a session's request to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayRefusal {
    NotFound,
    Disabled,
    NotHttp,
    NotAllowed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredMcpServer {
    pub source: String,
    pub source_label: String,
    pub config: McpServerConfig,
    pub already_configured: bool,
}

pub fn normalize_mcp_transport(raw: &str, url: &str) -> Result<String, String> {
    let t = raw.trim().to_ascii_lowercase();
    match t.as_str() {
        "" => {
            if !url.trim().is_empty() {
                Ok("http".to_string())
            } else {
                Ok("stdio".to_string())
            }
        }
        "stdio" => Ok("stdio".to_string()),
        "http" | "streamable-http" | "streamable_http" => Ok("http".to_string()),
        "sse" => Ok("sse".to_string()),
        other => Err(format!(
            "Unsupported MCP transport '{other}' (expected 'stdio', 'http', or 'sse')"
        )),
    }
}

fn sanitize_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else if (ch.is_whitespace() || ch == '/' || ch == ':')
            && !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
    }
    out.trim_matches('-').to_string()
}

/// Keys and sign-ins only travel over TLS, or to this computer.
pub(crate) fn is_secure_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| match u.scheme() {
        "https" => true,
        "http" => matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    })
}

/// The host to name in messages; never the path or query, which may hold a key.
pub(crate) fn host_label(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "the server".to_string())
}

pub(crate) fn same_origin(a: &str, b: &str) -> bool {
    match (reqwest::Url::parse(a), reqwest::Url::parse(b)) {
        (Ok(a), Ok(b)) => {
            a.scheme() == b.scheme()
                && a.host_str() == b.host_str()
                && a.port_or_known_default() == b.port_or_known_default()
        }
        _ => a == b,
    }
}

/// Whether a key or sign-in given for `old` still belongs to `new`.
fn same_target(old: &McpServerConfig, new: &McpServerConfig) -> bool {
    old.transport == new.transport
        && if new.transport == "stdio" {
            old.command == new.command && old.args == new.args
        } else {
            same_origin(&old.url, &new.url)
        }
}

fn is_sensitive_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "authorization" | "cookie")
        || ["key", "token", "secret", "password"]
            .iter()
            .any(|part| name.contains(part))
}

/// Removes and returns the values that are keys themselves rather than `${VAR}` references.
fn take_sensitive(cfg: &mut McpServerConfig) -> ServerSecrets {
    fn take(map: &mut HashMap<String, String>) -> HashMap<String, String> {
        let (secret, plain) = std::mem::take(map).into_iter().partition(|(name, value)| {
            is_sensitive_name(name) && !value.is_empty() && !value.contains("${")
        });
        *map = plain;
        secret
    }
    ServerSecrets {
        headers: take(&mut cfg.headers),
        env: take(&mut cfg.env),
    }
}

/// `cfg` as it may leave the backend: keys saved in plain text appear by name only.
pub fn redacted(mut cfg: McpServerConfig) -> McpServerConfig {
    let hidden = take_sensitive(&mut cfg);
    for name in hidden.headers.into_keys() {
        if !cfg.secret_headers.contains(&name) {
            cfg.secret_headers.push(name);
        }
    }
    for name in hidden.env.into_keys() {
        if !cfg.secret_env.contains(&name) {
            cfg.secret_env.push(name);
        }
    }
    cfg
}

fn same_name(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn secret_prefix(id: &str) -> String {
    format!("mcp/{id}/")
}

fn secret_name(id: &str, kind: &str, name: &str) -> String {
    format!("mcp/{id}/{kind}/{name}")
}

fn clean_access(entries: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.trim();
        if !entry.is_empty() && !out.iter().any(|e| e == entry) {
            out.push(entry.to_string());
        }
    }
    out
}

fn server_allows(server: &McpServerConfig, agent_id: &str, ws: &WorkspaceRepo) -> bool {
    if !server.agents.is_empty() && !server.agents.iter().any(|a| a == agent_id) {
        return false;
    }
    if server.repos.is_empty() {
        return true;
    }
    let keys = ws.trust_keys();
    server.repos.iter().any(|repo| {
        let repo = fs::canonicalize(repo).unwrap_or_else(|_| PathBuf::from(repo));
        keys.contains(&repo.as_path())
    })
}

fn validate_and_normalize(req: UpsertMcpServerReq) -> Result<McpServerConfig, String> {
    let id = req.id.trim().to_string();
    if matches!(id.as_str(), "" | "." | "..")
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("MCP server id must be non-empty alphanumeric, '-', '_', or '.'".to_string());
    }

    let name = if req.name.trim().is_empty() {
        id.clone()
    } else {
        req.name.trim().to_string()
    };
    let url = req.url.trim().to_string();
    let command = req.command.trim().to_string();
    let transport = normalize_mcp_transport(&req.transport, &url)?;

    match transport.as_str() {
        "stdio" => {
            if command.is_empty() {
                return Err("Command is required for stdio MCP servers".to_string());
            }
        }
        "http" | "sse"
            if !(url.starts_with("http://") || url.starts_with("https://")) => {
                return Err(
                    "URL must start with http:// or https:// for HTTP/SSE MCP servers".to_string(),
                );
            }
        _ => {}
    }

    let mut env_clean = HashMap::new();
    for (k, v) in req.env {
        let key = k.trim().to_string();
        if !key.is_empty() {
            env_clean.insert(key, v);
        }
    }

    let mut headers_clean = HashMap::new();
    for (k, v) in req.headers {
        let key = k.trim().to_string();
        if !key.is_empty() {
            headers_clean.insert(key, v);
        }
    }

    let is_stdio = transport == "stdio";
    Ok(McpServerConfig {
        id,
        name,
        description: req.description.trim().to_string(),
        transport,
        command: if is_stdio { command } else { String::new() },
        args: if is_stdio { req.args } else { Vec::new() },
        env: if is_stdio { env_clean } else { HashMap::new() },
        url: if is_stdio { String::new() } else { url },
        headers: if is_stdio {
            HashMap::new()
        } else {
            headers_clean
        },
        enabled: req.enabled,
        agents: req.agents,
        repos: req.repos,
        secret_headers: Vec::new(),
        secret_env: Vec::new(),
        oauth: req.oauth && !is_stdio,
        added_at: None,
    })
}

/// Only for servers Roger saves: ones a repo declares keep working as they are.
fn require_secure(cfg: &McpServerConfig) -> Result<(), String> {
    let carries_key = cfg.oauth
        || cfg
            .headers
            .iter()
            .any(|(k, v)| is_sensitive_name(k) && !v.is_empty());
    if cfg.transport != "stdio" && carries_key && !is_secure_url(&cfg.url) {
        return Err(INSECURE_URL.to_string());
    }
    Ok(())
}

const INSECURE_URL: &str =
    "Keys and sign-ins need an https address. Plain http is allowed only for this computer.";

/// Expand `${VAR}` and `${env:VAR}` placeholders from the current process environment.
/// Unset variables are preserved verbatim so literals aren't silently mangled.
pub fn expand_env_placeholders(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            if let Some(rel_end) = input[i + 2..].find('}') {
                let expr = &input[i + 2..i + 2 + rel_end];
                let var_name = expr.strip_prefix("env:").unwrap_or(expr).trim();
                if !var_name.is_empty()
                    && var_name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    if let Ok(val) = env::var(var_name) {
                        out.push_str(&val);
                        i = i + 2 + rel_end + 1;
                        continue;
                    }
                }
            }
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_string_map(val: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(v) = val else { return out };
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if !k.trim().is_empty() {
                out.insert(k.trim().to_string(), s);
            }
        }
    } else if let Some(arr) = v.as_array() {
        for item in arr {
            if let (Some(k), Some(val)) = (
                item.get("name").and_then(Value::as_str),
                item.get("value").and_then(Value::as_str),
            ) {
                if !k.trim().is_empty() {
                    out.insert(k.trim().to_string(), val.to_string());
                }
            }
        }
    }
    out
}

fn parse_single_mcp_entry(
    raw_id: &str,
    obj: &serde_json::Map<String, Value>,
) -> Option<UpsertMcpServerReq> {
    let id = sanitize_id(
        obj.get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(raw_id),
    );
    if id.is_empty() {
        return None;
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(raw_id)
        .to_string();
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let url = obj
        .get("url")
        .or_else(|| obj.get("serverUrl"))
        .or_else(|| obj.get("httpUrl"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let command = obj
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let transport = obj
        .get("transport")
        .or_else(|| obj.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let args = obj
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let env = parse_string_map(obj.get("env"));
    let headers = parse_string_map(obj.get("headers"));
    let disabled = obj
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let enabled = obj
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(!disabled);

    if command.is_empty() && url.is_empty() {
        return None;
    }

    Some(UpsertMcpServerReq {
        id,
        name,
        description,
        transport,
        command,
        args,
        env,
        url,
        headers,
        enabled,
        ..Default::default()
    })
}

pub fn parse_mcp_json_payload(payload: &Value) -> Result<Vec<UpsertMcpServerReq>, String> {
    let mut reqs = Vec::new();
    let source = payload
        .get("mcpServers")
        .or_else(|| payload.get("mcp_servers"))
        .or_else(|| payload.get("servers"))
        .unwrap_or(payload);

    if let Some(arr) = source.as_array() {
        for (idx, item) in arr.iter().enumerate() {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let fallback_id = obj
                .get("id")
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("mcp-{}", idx + 1));
            if let Some(req) = parse_single_mcp_entry(&fallback_id, obj) {
                reqs.push(req);
            }
        }
    } else if let Some(obj) = source.as_object() {
        // Support pasting a single server object directly if it has command/url
        if obj.contains_key("command") || obj.contains_key("url") || obj.contains_key("serverUrl") {
            let fallback_id = obj
                .get("id")
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("mcp-server");
            if let Some(req) = parse_single_mcp_entry(fallback_id, obj) {
                reqs.push(req);
            }
        } else {
            let mut keys: Vec<&String> = obj.keys().collect();
            keys.sort();
            for key in keys {
                if let Some(entry_obj) = obj.get(key).and_then(Value::as_object) {
                    if let Some(req) = parse_single_mcp_entry(key, entry_obj) {
                        reqs.push(req);
                    }
                }
            }
        }
    } else {
        return Err("Expected a JSON object with an 'mcpServers' map or server list".to_string());
    }

    if reqs.is_empty() {
        return Err("No valid MCP server definitions found in JSON".to_string());
    }
    Ok(reqs)
}

type WorkspaceCache = HashMap<PathBuf, (Instant, Arc<WorkspaceRepo>)>;

#[derive(Clone)]
pub struct McpRegistry {
    path: PathBuf,
    servers: Arc<RwLock<Vec<McpServerConfig>>>,
    version: Arc<AtomicU64>,
    secrets: SecretStore,
    workspaces: Arc<Mutex<WorkspaceCache>>,
    trust_path: PathBuf,
    /// Workspace root -> trusted? Absent means the user hasn't been asked yet.
    trust: Arc<RwLock<HashMap<String, bool>>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceTrust {
    pub root: String,
    pub trusted: Option<bool>,
    /// Ids of the MCP servers the workspace declares; trust only matters when non-empty.
    pub servers: Vec<String>,
}

impl roger_runtime::acp_transport::McpServerProvider for McpRegistry {
    fn version(&self) -> u64 {
        self.version()
    }

    fn assemble_acp_servers(
        &self,
        mcp_caps: &AcpMcpCapabilities,
        agent_id: &str,
        cwd: &Path,
        port: u16,
        session_token: &str,
        profile: roger_runtime::acp_transport::ChatMcpProfile,
    ) -> Vec<Value> {
        let builtin_http_entries = if port > 0 {
            crate::mcp::server::acp_entries_for_chat(port, session_token, profile)
        } else {
            Vec::new()
        };
        let relay = (port > 0).then(|| RelayEndpoint {
            base_url: format!("http://127.0.0.1:{port}"),
            token: session_token.to_string(),
        });
        let include_repo_limited =
            profile != roger_runtime::acp_transport::ChatMcpProfile::Orchestrator;
        let mut servers = self.acp_mcp_servers_for(
            mcp_caps,
            agent_id,
            cwd,
            relay.as_ref(),
            include_repo_limited,
        );
        if mcp_caps.http && !builtin_http_entries.is_empty() {
            crate::mcp::server::append_acp_entries(&mut servers, builtin_http_entries);
        }
        servers
    }
}

impl McpRegistry {
    pub fn open(data_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("create data dir: {e}"))?;
        let path = data_dir.join("mcp_servers.json");
        let servers = load_servers(&path)?;
        let trust_path = data_dir.join("trusted_workspaces.json");
        let trust: HashMap<String, bool> = fs::read_to_string(&trust_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Ok(Self {
            path,
            servers: Arc::new(RwLock::new(servers)),
            version: Arc::new(AtomicU64::new(1)),
            secrets: SecretStore::open(data_dir),
            workspaces: Arc::default(),
            trust_path,
            trust: Arc::new(RwLock::new(trust)),
        })
    }

    pub fn secrets(&self) -> &SecretStore {
        &self.secrets
    }

    fn trust_decision(&self, ws: &WorkspaceRepo) -> Option<bool> {
        let trust = self.trust.read().ok()?;
        let decisions: Vec<bool> = ws
            .trust_keys()
            .iter()
            .filter_map(|k| trust.get(k.to_string_lossy().as_ref()).copied())
            .collect();
        if decisions.contains(&true) {
            Some(true)
        } else {
            decisions.first().copied()
        }
    }

    pub fn workspace_trust(&self, cwd: &Path) -> WorkspaceTrust {
        let ws = WorkspaceRepo::resolve(cwd);
        WorkspaceTrust {
            root: ws.root().to_string_lossy().into_owned(),
            trusted: self.trust_decision(&ws),
            servers: declared_mcp_servers(&ws, "")
                .into_iter()
                .map(|s| s.id)
                .collect(),
        }
    }

    pub fn list_workspace_trust(&self) -> Vec<WorkspaceTrust> {
        let trust = self.trust.read().map(|t| t.clone()).unwrap_or_default();
        let mut out: Vec<WorkspaceTrust> = trust
            .into_iter()
            .map(|(root, trusted)| WorkspaceTrust {
                root,
                trusted: Some(trusted),
                servers: Vec::new(),
            })
            .collect();
        out.sort_by(|a, b| a.root.cmp(&b.root));
        out
    }

    /// `None` forgets the decision so the user is asked again.
    pub fn set_workspace_trust(&self, root: &str, trusted: Option<bool>) -> Result<(), String> {
        let root = root.trim();
        if root.is_empty() {
            return Err("Workspace root is required".to_string());
        }
        let snapshot = {
            let mut trust = self
                .trust
                .write()
                .map_err(|_| "Workspace trust lock poisoned".to_string())?;
            match trusted {
                Some(v) => trust.insert(root.to_string(), v),
                None => trust.remove(root),
            };
            trust.clone()
        };
        let json = serde_json::to_string_pretty(&snapshot)
            .map_err(|e| format!("serialize workspace trust: {e}"))?;
        fs::write(&self.trust_path, json)
            .map_err(|e| format!("write {}: {e}", self.trust_path.display()))?;
        // Live ACP sessions respawn on a version change, picking up (or dropping) the servers.
        self.version.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    #[cfg(test)]
    pub fn open_in_temp() -> Result<Self, String> {
        let dir = env::temp_dir().join(format!("roger-mcp-test-{}", uuid::Uuid::new_v4()));
        Self::open(&dir)
    }

    /// Respawns live ACP sessions on their next turn, e.g. after an MCP sign-in they
    /// started without.
    pub fn bump_version(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    /// Called with the write lock held, so concurrent saves reach the file in order.
    fn commit(&self, servers: &[McpServerConfig]) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(servers).map_err(|e| e.to_string())?;
        write_private(&self.path, &json)?;
        self.version.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub fn list(&self) -> Vec<McpServerConfig> {
        self.servers.read().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn replace_all_from_sync(&self, servers: Vec<McpServerConfig>) -> Result<usize, String> {
        let mut guard = self.servers.write().map_err(|e| e.to_string())?;
        let count = servers.len();
        *guard = servers;
        self.commit(&guard)?;
        Ok(count)
    }

    pub fn get(&self, id: &str) -> Option<McpServerConfig> {
        let trimmed = id.trim();
        self.servers
            .read()
            .ok()?
            .iter()
            .find(|s| s.id == trimmed)
            .cloned()
    }

    /// Settings and import. Anything the request leaves out is kept, and keys typed as plain
    /// values move to the secret store.
    pub fn upsert(&self, req: UpsertMcpServerReq) -> Result<McpServerConfig, String> {
        let cfg = validate_and_normalize(req)?;
        let mut guard = self.servers.write().map_err(|e| e.to_string())?;
        let cfg = self.apply_upsert(&mut guard, cfg)?;
        self.commit(&guard)?;
        Ok(cfg)
    }

    fn apply_upsert(
        &self,
        servers: &mut Vec<McpServerConfig>,
        mut cfg: McpServerConfig,
    ) -> Result<McpServerConfig, String> {
        // A server saved before this rule can still be switched off or edited.
        if !servers
            .iter()
            .any(|s| s.id == cfg.id && same_target(s, &cfg))
        {
            require_secure(&cfg)?;
        }
        let mut incoming = take_sensitive(&mut cfg);
        match servers.iter().find(|s| s.id == cfg.id) {
            Some(old) => {
                if cfg.agents.is_empty() {
                    cfg.agents = old.agents.clone();
                }
                if cfg.repos.is_empty() {
                    cfg.repos = old.repos.clone();
                }
                cfg.added_at = old.added_at.clone();
                if same_target(old, &cfg) {
                    cfg.oauth |= old.oauth;
                    // Keys saved in plain text by earlier versions move on the next save.
                    let legacy = take_sensitive(&mut old.clone());
                    for (name, value) in legacy.headers {
                        let given = cfg.headers.keys().chain(incoming.headers.keys());
                        if !given.into_iter().any(|k| k.eq_ignore_ascii_case(&name)) {
                            incoming.headers.insert(name, value);
                        }
                    }
                    for (name, value) in legacy.env {
                        if !cfg.env.contains_key(&name) {
                            incoming.env.entry(name).or_insert(value);
                        }
                    }
                    self.keep_secrets(old, &mut cfg, &incoming)?;
                } else {
                    self.secrets.remove_prefix(&secret_prefix(&cfg.id))?;
                }
            }
            None => cfg.added_at = Some(chrono::Utc::now().to_rfc3339()),
        }
        self.store_secrets(&mut cfg, incoming)?;
        match servers.iter_mut().find(|s| s.id == cfg.id) {
            Some(slot) => *slot = cfg.clone(),
            None => servers.push(cfg.clone()),
        }
        Ok(cfg)
    }

    /// Carries `old`'s stored keys over to `cfg`. A plain value for the same name replaces one.
    fn keep_secrets(
        &self,
        old: &McpServerConfig,
        cfg: &mut McpServerConfig,
        incoming: &ServerSecrets,
    ) -> Result<(), String> {
        let id = cfg.id.clone();
        let keep = |names: &[String],
                    plain: &mut HashMap<String, String>,
                    replaced: &HashMap<String, String>,
                    kind: &str,
                    ignore_case: bool|
         -> Result<Vec<String>, String> {
            let mut kept = Vec::new();
            for name in names {
                let replaces = |k: &String| same_name(k, name, ignore_case);
                if replaced.keys().any(replaces)
                    || plain.iter().any(|(k, v)| replaces(k) && !v.is_empty())
                {
                    self.secrets.remove(&secret_name(&id, kind, name))?;
                } else {
                    plain.retain(|k, _| !replaces(k));
                    kept.push(name.clone());
                }
            }
            Ok(kept)
        };
        cfg.secret_headers = keep(
            &old.secret_headers,
            &mut cfg.headers,
            &incoming.headers,
            "header",
            true,
        )?;
        cfg.secret_env = keep(&old.secret_env, &mut cfg.env, &incoming.env, "env", false)?;
        Ok(())
    }

    fn store_secrets(
        &self,
        cfg: &mut McpServerConfig,
        secrets: ServerSecrets,
    ) -> Result<(), String> {
        for (name, value) in secrets.headers {
            self.secrets
                .set(&secret_name(&cfg.id, "header", &name), &value)?;
            cfg.headers.retain(|k, _| !k.eq_ignore_ascii_case(&name));
            cfg.secret_headers.push(name);
        }
        for (name, value) in secrets.env {
            self.secrets
                .set(&secret_name(&cfg.id, "env", &name), &value)?;
            cfg.env.remove(&name);
            cfg.secret_env.push(name);
        }
        cfg.secret_headers.sort();
        cfg.secret_env.sort();
        Ok(())
    }

    /// Saves a server the user allowed, with its keys in the secret store.
    pub fn save_server(
        &self,
        req: UpsertMcpServerReq,
        mut secrets: ServerSecrets,
    ) -> Result<McpServerConfig, String> {
        let mut cfg = validate_and_normalize(req)?;
        require_secure(&cfg)?;
        let inline = take_sensitive(&mut cfg);
        for (name, value) in inline.headers {
            if !secrets
                .headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&name))
            {
                secrets.headers.insert(name, value);
            }
        }
        for (name, value) in inline.env {
            secrets.env.entry(name).or_insert(value);
        }
        secrets.headers.retain(|_, v| !v.is_empty());
        secrets.env.retain(|_, v| !v.is_empty());
        if cfg.transport == "stdio" {
            secrets.headers.clear();
        } else {
            secrets.env.clear();
            if !secrets.headers.is_empty() && !is_secure_url(&cfg.url) {
                return Err(INSECURE_URL.to_string());
            }
        }

        let mut guard = self.servers.write().map_err(|e| e.to_string())?;
        let old = guard.iter().find(|s| s.id == cfg.id).cloned();
        cfg.added_at = old
            .as_ref()
            .and_then(|o| o.added_at.clone())
            .or_else(|| Some(chrono::Utc::now().to_rfc3339()));
        match &old {
            Some(old)
                if secrets.headers.is_empty()
                    && secrets.env.is_empty()
                    && same_target(old, &cfg) =>
            {
                self.keep_secrets(old, &mut cfg, &secrets)?;
            }
            Some(_) => {
                for kind in ["header", "env"] {
                    self.secrets
                        .remove_prefix(&secret_name(&cfg.id, kind, ""))?;
                }
            }
            None => {}
        }
        self.store_secrets(&mut cfg, secrets)?;
        if cfg.oauth {
            // The relay's bearer token takes the place of any key.
            for name in &cfg.secret_headers {
                if name.eq_ignore_ascii_case("authorization") {
                    self.secrets.remove(&secret_name(&cfg.id, "header", name))?;
                }
            }
            cfg.secret_headers
                .retain(|n| !n.eq_ignore_ascii_case("authorization"));
            // The new sign-in may be saved just before or after this, so only a stale one goes.
            drop_stale_grant(&self.secrets, &cfg.id, &cfg.url)?;
        } else {
            self.secrets.remove(&grant_secret_name(&cfg.id))?;
        }
        match guard.iter_mut().find(|s| s.id == cfg.id) {
            Some(slot) => *slot = cfg.clone(),
            None => guard.push(cfg.clone()),
        }
        self.commit(&guard)?;
        Ok(cfg)
    }

    pub fn signed_in(&self, id: &str) -> bool {
        self.secrets.contains(&grant_secret_name(id))
    }

    fn update_saved(
        &self,
        id: &str,
        change: impl FnOnce(&mut McpServerConfig) -> Result<(), String>,
    ) -> Result<McpServerConfig, String> {
        let mut guard = self.servers.write().map_err(|e| e.to_string())?;
        let slot = guard
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("MCP server '{id}' not found"))?;
        change(slot)?;
        let cfg = slot.clone();
        self.commit(&guard)?;
        Ok(cfg)
    }

    pub fn set_access(
        &self,
        id: &str,
        agents: Vec<String>,
        repos: Vec<String>,
    ) -> Result<McpServerConfig, String> {
        let repos = clean_access(repos);
        if repos.iter().any(|repo| !Path::new(repo).is_absolute()) {
            return Err("Repos must be absolute paths".to_string());
        }
        self.update_saved(id, |cfg| {
            cfg.agents = clean_access(agents);
            cfg.repos = repos;
            Ok(())
        })
    }

    /// Forgets the server's keys and sign-in. `oauth` stays, so the relay asks to sign in again.
    pub fn sign_out(&self, id: &str) -> Result<McpServerConfig, String> {
        self.update_saved(id, |cfg| {
            self.secrets.remove_prefix(&secret_prefix(&cfg.id))?;
            take_sensitive(cfg);
            cfg.secret_headers.clear();
            cfg.secret_env.clear();
            Ok(())
        })
    }

    /// Configured headers with `${VAR}` expanded and secret values filled in.
    pub fn resolved_headers(
        &self,
        server: &McpServerConfig,
    ) -> Result<HashMap<String, String>, String> {
        self.resolved(server, "header", &server.headers, &server.secret_headers)
    }

    /// Configured environment with `${VAR}` expanded and secret values filled in.
    pub fn resolved_env(
        &self,
        server: &McpServerConfig,
    ) -> Result<HashMap<String, String>, String> {
        self.resolved(server, "env", &server.env, &server.secret_env)
    }

    fn resolved(
        &self,
        server: &McpServerConfig,
        kind: &str,
        plain: &HashMap<String, String>,
        secret: &[String],
    ) -> Result<HashMap<String, String>, String> {
        let mut out: HashMap<String, String> = plain
            .iter()
            .map(|(k, v)| (k.clone(), expand_env_placeholders(v)))
            .collect();
        for name in secret {
            let value = self
                .secrets
                .get(&secret_name(&server.id, kind, name))?
                .ok_or_else(|| {
                    format!("The saved key for {} is missing. Add it again.", server.id)
                })?;
            out.insert(name.clone(), value);
        }
        Ok(out)
    }

    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let mut guard = self.servers.write().map_err(|e| e.to_string())?;
        if !guard.iter().any(|s| s.id == id) {
            return Ok(false);
        }
        self.secrets.remove_prefix(&secret_prefix(id))?;
        guard.retain(|s| s.id != id);
        self.commit(&guard)?;
        Ok(true)
    }

    fn workspace(&self, cwd: &Path) -> Arc<WorkspaceRepo> {
        let mut cache = self
            .workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((at, ws)) = cache.get(cwd) {
            if at.elapsed() < WORKSPACE_CACHE_TTL {
                return ws.clone();
            }
        }
        if cache.len() >= WORKSPACE_CACHE_LIMIT {
            cache.clear();
        }
        let ws = Arc::new(WorkspaceRepo::resolve(cwd));
        cache.insert(cwd.to_path_buf(), (Instant::now(), ws.clone()));
        ws
    }

    /// The server the relay may forward to for an agent working in `cwd`. Checked on every
    /// request, so removing or limiting a server takes effect at once.
    pub fn relay_target(
        &self,
        id: &str,
        agent_id: &str,
        cwd: &Path,
    ) -> Result<McpServerConfig, RelayRefusal> {
        let server = self.get(id).ok_or(RelayRefusal::NotFound)?;
        if !server.enabled {
            return Err(RelayRefusal::Disabled);
        }
        if server.transport != "http" {
            return Err(RelayRefusal::NotHttp);
        }
        let allowed = if server.repos.is_empty() {
            server.agents.is_empty() || server.agents.iter().any(|a| a == agent_id)
        } else {
            server_allows(&server, agent_id, &self.workspace(cwd))
        };
        allowed.then_some(server).ok_or(RelayRefusal::NotAllowed)
    }

    /// Fills in the keys a discovered server was redacted of, when the UI posts it back to add it.
    pub fn restore_discovered(&self, req: &mut UpsertMcpServerReq) {
        if self.get(&req.id).is_none() {
            restore_from(req, self.discover_local());
        }
    }

    pub fn import_json(&self, payload: &Value) -> Result<Vec<McpServerConfig>, String> {
        let reqs = parse_mcp_json_payload(payload)?;
        let mut normalized = Vec::with_capacity(reqs.len());
        for req in reqs {
            normalized.push(validate_and_normalize(req)?);
        }
        let mut guard = self.servers.write().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        let saved = normalized
            .into_iter()
            .map(|cfg| self.apply_upsert(&mut next, cfg))
            .collect::<Result<Vec<_>, _>>()?;
        *guard = next;
        self.commit(&guard)?;
        Ok(saved)
    }

    /// Build the ACP `mcpServers` wire array for `session/new`, `session/resume`,
    /// `session/load`, and `session/fork`, filtered by the agent's advertised `mcpCapabilities`:
    /// registry servers this agent and workspace may use, plus those the working directory's repo
    /// declares, once the user trusted that workspace. Workspace servers override registry servers
    /// with the same id.
    ///
    /// Registry `http` servers point at Roger's relay, so their keys never reach the agent.
    pub fn acp_mcp_servers_for(
        &self,
        caps: &AcpMcpCapabilities,
        agent_id: &str,
        cwd: &Path,
        relay: Option<&RelayEndpoint>,
        include_repo_limited: bool,
    ) -> Vec<Value> {
        let ws = WorkspaceRepo::resolve(cwd);
        let workdir = if self.trust_decision(&ws) == Some(true) {
            declared_mcp_servers(&ws, agent_id)
        } else {
            Vec::new()
        };
        let workdir_ids: std::collections::HashSet<&str> =
            workdir.iter().map(|s| s.id.as_str()).collect();
        self.list()
            .iter()
            .filter(|s| {
                s.enabled
                    && !workdir_ids.contains(s.id.as_str())
                    && (include_repo_limited || s.repos.is_empty())
                    && server_allows(s, agent_id, &ws)
            })
            .filter_map(|server| self.registry_entry(server, caps, relay))
            .chain(
                workdir
                    .iter()
                    .filter_map(|server| server_to_acp(server, caps)),
            )
            .collect()
    }

    fn registry_entry(
        &self,
        server: &McpServerConfig,
        caps: &AcpMcpCapabilities,
        relay: Option<&RelayEndpoint>,
    ) -> Option<Value> {
        let unreadable = |_| {
            eprintln!(
                "[mcp] leaving out {}: its saved keys can't be read",
                server.id
            )
        };
        match server.transport.as_str() {
            "http" if caps.http => relay.map(|relay| {
                let base = relay.base_url.trim_end_matches('/');
                build_acp_http_entry(
                    &server.id,
                    &format!("{base}/mcp/external/{}", server.id),
                    Some(&relay.token),
                )
            }),
            "stdio" => {
                let env = self.resolved_env(server).map_err(unreadable).ok()?;
                server_to_acp(
                    &McpServerConfig {
                        env: HashMap::new(),
                        ..server.clone()
                    },
                    caps,
                )
                .map(|mut entry| {
                    entry["env"] = Value::Array(acp_pairs(&env));
                    entry
                })
            }
            "sse" if caps.sse => {
                let headers = self.resolved_headers(server).map_err(unreadable).ok()?;
                server_to_acp(server, caps).map(|mut entry| {
                    entry["headers"] = Value::Array(acp_pairs(&headers));
                    entry
                })
            }
            _ => None,
        }
    }

    /// Read-only scan of the MCP servers Claude (Code, Desktop, plugins) and Antigravity
    /// (global config, plugins) already know about, so users can import them in one click.
    pub fn discover_local(&self) -> Vec<DiscoveredMcpServer> {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        let mut sources = claude_sources(&home, dirs::config_dir().as_deref());
        sources.extend(antigravity_sources(&home));
        self.discover_from_sources(sources)
    }

    fn discover_from_sources(&self, sources: Vec<DiscoverySource>) -> Vec<DiscoveredMcpServer> {
        let configured_ids: std::collections::HashSet<String> =
            self.list().into_iter().map(|s| s.id).collect();
        let mut results = Vec::new();

        for src in sources {
            let mut keys: Vec<&String> = src.servers.keys().collect();
            keys.sort();
            for key in keys {
                let mut entry = src.servers[key].clone();
                substitute_placeholders(&mut entry, &src.substitutions);
                let Some(entry_obj) = entry.as_object() else {
                    continue;
                };
                let Some(req) = parse_single_mcp_entry(key, entry_obj) else {
                    continue;
                };
                if let Ok(cfg) = validate_and_normalize(req) {
                    let already_configured = configured_ids.contains(&cfg.id);
                    results.push(DiscoveredMcpServer {
                        source: src.source.clone(),
                        source_label: src.label.clone(),
                        config: cfg,
                        already_configured,
                    });
                }
            }
        }
        results
    }
}

fn acp_pairs(map: &HashMap<String, String>) -> Vec<Value> {
    let mut pairs: Vec<(&String, &String)> = map.iter().collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    pairs
        .into_iter()
        .map(|(k, v)| json!({ "name": k, "value": v }))
        .collect()
}

fn expanded_pairs(map: &HashMap<String, String>) -> Vec<Value> {
    let expanded = map
        .iter()
        .map(|(k, v)| (k.clone(), expand_env_placeholders(v)))
        .collect();
    acp_pairs(&expanded)
}

fn load_servers(path: &Path) -> Result<Vec<McpServerConfig>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    match serde_json::from_str(&text) {
        Ok(servers) => Ok(servers),
        // The parser's message can quote a value, so only the line is logged.
        Err(e) => {
            let bad = path.with_extension("json.bad");
            fs::rename(path, &bad).map_err(|e| format!("move {}: {e}", path.display()))?;
            eprintln!(
                "[mcp] the server list is unreadable at line {}; kept it as {}",
                e.line(),
                bad.display()
            );
            Ok(Vec::new())
        }
    }
}

fn restore_from(req: &mut UpsertMcpServerReq, discovered: Vec<DiscoveredMcpServer>) {
    let Ok(wanted) = validate_and_normalize(req.clone()) else {
        return;
    };
    let found = discovered
        .into_iter()
        .map(|d| d.config)
        .find(|c| c.id == wanted.id && same_target(c, &wanted));
    if let Some(mut found) = found {
        let secrets = take_sensitive(&mut found);
        for (name, value) in secrets.headers {
            req.headers.entry(name).or_insert(value);
        }
        for (name, value) in secrets.env {
            req.env.entry(name).or_insert(value);
        }
    }
}

fn server_to_acp(server: &McpServerConfig, caps: &AcpMcpCapabilities) -> Option<Value> {
    if !server.enabled {
        return None;
    }
    match server.transport.as_str() {
        "stdio" if !server.command.trim().is_empty() => Some(json!({
            "name": server.id,
            "command": expand_env_placeholders(&server.command),
            "args": server.args.iter().map(|a| expand_env_placeholders(a)).collect::<Vec<_>>(),
            "env": expanded_pairs(&server.env),
        })),
        "http" if caps.http && !server.url.trim().is_empty() => Some(json!({
            "type": "http",
            "name": server.id,
            "url": expand_env_placeholders(&server.url),
            "headers": expanded_pairs(&server.headers),
        })),
        "sse" if caps.sse && !server.url.trim().is_empty() => Some(json!({
            "type": "sse",
            "name": server.id,
            "url": expand_env_placeholders(&server.url),
            "headers": expanded_pairs(&server.headers),
        })),
        _ => None,
    }
}

fn git_output(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// Where `cwd` sits in git terms. Threads often run in worktrees or
/// `git clone --local` copies outside the original checkout, so trust given to the main
/// checkout carries over to them.
struct WorkspaceRepo {
    cwd: PathBuf,
    toplevel: PathBuf,
    main_worktree: Option<PathBuf>,
    local_origin: Option<PathBuf>,
}

impl WorkspaceRepo {
    fn resolve(cwd: &Path) -> Self {
        let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cwd = canon(cwd);
        let toplevel = git_output(&cwd, &["rev-parse", "--show-toplevel"])
            .map(|t| canon(Path::new(&t)))
            .unwrap_or_else(|| cwd.clone());
        let main_worktree = git_output(
            &cwd,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .and_then(|d| Path::new(&d).parent().map(canon));
        let local_origin = git_output(&cwd, &["config", "--get", "remote.origin.url"])
            .filter(|u| Path::new(u).is_absolute())
            .map(|u| canon(Path::new(&u)));
        Self {
            cwd,
            toplevel,
            main_worktree,
            local_origin,
        }
    }

    /// Decisions are stored against the main checkout so every worktree shares them.
    fn root(&self) -> &Path {
        self.main_worktree.as_deref().unwrap_or(&self.toplevel)
    }

    fn trust_keys(&self) -> Vec<&Path> {
        let mut keys = vec![self.root(), self.toplevel.as_path()];
        keys.extend(self.local_origin.as_deref());
        keys.dedup();
        keys
    }
}

/// MCP servers a workspace declares for Claude (`.mcp.json`) and Antigravity
/// (`.agents/plugins/*`), from `cwd` up to the repo root; the nearest definition wins.
fn declared_mcp_servers(ws: &WorkspaceRepo, agent_id: &str) -> Vec<McpServerConfig> {
    let ancestors: Vec<&Path> = ws
        .cwd
        .ancestors()
        .take_while(|d| d.starts_with(&ws.toplevel))
        .collect();
    let mut sources = Vec::new();

    for dir in &ancestors {
        if let Some(val) = read_json(&dir.join(".mcp.json")) {
            if let Some(servers) = servers_map(&val).or_else(|| val.as_object().cloned()) {
                sources.push(DiscoverySource {
                    source: "project".into(),
                    label: String::new(),
                    servers,
                    substitutions: Vec::new(),
                });
            }
        }
        // Antigravity already loads its own `.agents/plugins`; passing them again would
        // duplicate every tool.
        if agent_id == "agy" {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir.join(".agents/plugins")) else {
            continue;
        };
        let mut plugin_roots: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        plugin_roots.sort();
        for plugin_root in plugin_roots {
            let Some(servers) = plugin_servers(&plugin_root, "mcp_config.json") else {
                continue;
            };
            let name = plugin_root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let data_dir = dirs::home_dir()
                .unwrap_or_default()
                .join(".gemini/antigravity/plugin_data")
                .join(&name);
            sources.push(DiscoverySource {
                source: "project".into(),
                label: String::new(),
                servers,
                substitutions: vec![
                    (
                        "${PLUGIN_ROOT}".into(),
                        plugin_root.to_string_lossy().into_owned(),
                    ),
                    (
                        "${PLUGIN_DATA}".into(),
                        data_dir.to_string_lossy().into_owned(),
                    ),
                ],
            });
        }
    }

    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for src in sources {
        let mut keys: Vec<&String> = src.servers.keys().collect();
        keys.sort();
        for key in keys {
            let mut entry = src.servers[key].clone();
            substitute_placeholders(&mut entry, &src.substitutions);
            let Some(req) = entry
                .as_object()
                .and_then(|o| parse_single_mcp_entry(key, o))
            else {
                continue;
            };
            let Ok(cfg) = validate_and_normalize(req) else {
                continue;
            };
            if seen.insert(cfg.id.clone()) {
                out.push(cfg);
            }
        }
    }
    out
}

struct DiscoverySource {
    /// Unique per config file so the UI can key `source:id` without collisions.
    source: String,
    label: String,
    servers: serde_json::Map<String, Value>,
    /// why: plugin-relative placeholders must be resolved at discovery time: once imported,
    /// Roger launches the server itself and the harness no longer injects them.
    substitutions: Vec<(String, String)>,
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn servers_map(val: &Value) -> Option<serde_json::Map<String, Value>> {
    val.get("mcpServers")
        .or_else(|| val.get("mcp_servers"))
        .and_then(Value::as_object)
        .cloned()
}

fn substitute_placeholders(val: &mut Value, subs: &[(String, String)]) {
    match val {
        Value::String(s) => {
            for (from, to) in subs {
                if s.contains(from.as_str()) {
                    *s = s.replace(from.as_str(), to);
                }
            }
        }
        Value::Array(arr) => arr
            .iter_mut()
            .for_each(|v| substitute_placeholders(v, subs)),
        Value::Object(obj) => obj
            .values_mut()
            .for_each(|v| substitute_placeholders(v, subs)),
        _ => {}
    }
}

/// Plugin manifests either inline `mcpServers`, point at a JSON file relative to the
/// plugin root, or omit it and ship a default file (`.mcp.json` / `mcp_config.json`).
fn plugin_servers(root: &Path, default_file: &str) -> Option<serde_json::Map<String, Value>> {
    let manifest = [
        root.join(".claude-plugin/plugin.json"),
        root.join("plugin.json"),
    ]
    .into_iter()
    .find_map(|p| read_json(&p));
    let file = match manifest.as_ref().and_then(|m| m.get("mcpServers")) {
        Some(Value::Object(inline)) => return Some(inline.clone()),
        Some(Value::String(rel)) => root.join(rel),
        _ => root.join(default_file),
    };
    let val = read_json(&file)?;
    servers_map(&val).or_else(|| val.as_object().cloned())
}

fn claude_sources(home: &Path, config_dir: Option<&Path>) -> Vec<DiscoverySource> {
    let mut out = Vec::new();

    if let Some(cfg) = read_json(&home.join(".claude.json")) {
        if let Some(servers) = servers_map(&cfg) {
            out.push(DiscoverySource {
                source: "claude".into(),
                label: "Claude Code (~/.claude.json)".into(),
                servers,
                substitutions: Vec::new(),
            });
        }
        if let Some(projects) = cfg.get("projects").and_then(Value::as_object) {
            let mut paths: Vec<&String> = projects.keys().collect();
            paths.sort();
            // ~/.claude.json keeps entries for folders that were moved or deleted.
            for path in paths.into_iter().filter(|p| Path::new(p).is_dir()) {
                let Some(servers) = servers_map(&projects[path]) else {
                    continue;
                };
                let name = Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
                out.push(DiscoverySource {
                    source: format!("claude-project:{path}"),
                    label: format!("Claude Code project ({name})"),
                    servers,
                    substitutions: Vec::new(),
                });
            }
        }
    }

    if let Some(dir) = config_dir {
        if let Some(servers) =
            read_json(&dir.join("Claude/claude_desktop_config.json")).and_then(|v| servers_map(&v))
        {
            out.push(DiscoverySource {
                source: "claude-desktop".into(),
                label: "Claude Desktop".into(),
                servers,
                substitutions: Vec::new(),
            });
        }
    }

    // Only plugins switched on in user settings: installed_plugins.json also lists disabled
    // plugins and per-project installs, which aren't servers the user actually runs.
    let enabled = read_json(&home.join(".claude/settings.json"));
    let enabled = enabled
        .as_ref()
        .and_then(|v| v.get("enabledPlugins"))
        .and_then(Value::as_object);
    let installed = read_json(&home.join(".claude/plugins/installed_plugins.json"));
    if let (Some(enabled), Some(plugins)) = (
        enabled,
        installed
            .as_ref()
            .and_then(|v| v.get("plugins"))
            .and_then(Value::as_object),
    ) {
        let mut names: Vec<&String> = enabled
            .iter()
            .filter(|(_, on)| on.as_bool() == Some(true))
            .map(|(name, _)| name)
            .collect();
        names.sort();
        for name in names {
            let Some(entries) = plugins.get(name).and_then(Value::as_array) else {
                continue;
            };
            let entry = entries
                .iter()
                .find(|e| e.get("scope").and_then(Value::as_str) == Some("user"))
                .or_else(|| {
                    entries.iter().max_by_key(|e| {
                        e.get("lastUpdated")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    })
                });
            let Some(root) = entry
                .and_then(|e| e.get("installPath"))
                .and_then(Value::as_str)
                .map(PathBuf::from)
            else {
                continue;
            };
            let Some(servers) = plugin_servers(&root, ".mcp.json") else {
                continue;
            };
            let short = name.split('@').next().unwrap_or(name);
            out.push(DiscoverySource {
                source: format!("claude-plugin:{name}"),
                label: format!("Claude plugin ({short})"),
                servers,
                substitutions: vec![(
                    "${CLAUDE_PLUGIN_ROOT}".into(),
                    root.to_string_lossy().into_owned(),
                )],
            });
        }
    }

    out
}

fn antigravity_sources(home: &Path) -> Vec<DiscoverySource> {
    let mut out = Vec::new();
    let gemini = home.join(".gemini");

    for (source, label, rel) in [
        (
            "antigravity",
            "Antigravity (~/.gemini/config/mcp_config.json)",
            "config/mcp_config.json",
        ),
        (
            "antigravity-cli",
            "Antigravity CLI (~/.gemini/antigravity-cli/mcp_config.json)",
            "antigravity-cli/mcp_config.json",
        ),
    ] {
        if let Some(servers) = read_json(&gemini.join(rel)).and_then(|v| servers_map(&v)) {
            out.push(DiscoverySource {
                source: source.into(),
                label: label.into(),
                servers,
                substitutions: Vec::new(),
            });
        }
    }

    let Ok(dir) = fs::read_dir(gemini.join("config/plugins")) else {
        return out;
    };
    let mut roots: Vec<PathBuf> = dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    roots.sort();
    for root in roots {
        let Some(servers) = plugin_servers(&root, "mcp_config.json") else {
            continue;
        };
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let data_dir = gemini.join("antigravity/plugin_data").join(&name);
        out.push(DiscoverySource {
            source: format!("antigravity-plugin:{name}"),
            label: format!("Antigravity plugin ({name})"),
            servers,
            substitutions: vec![
                ("${PLUGIN_ROOT}".into(), root.to_string_lossy().into_owned()),
                (
                    "${PLUGIN_DATA}".into(),
                    data_dir.to_string_lossy().into_owned(),
                ),
            ],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mcp_registry_crud_and_acp_wire_format() {
        let reg = McpRegistry::open_in_temp().unwrap();
        let v0 = reg.version();

        // Add stdio server
        let mut env_map = HashMap::new();
        env_map.insert("API_KEY".to_string(), "secret123".to_string());
        let stdio = reg
            .upsert(UpsertMcpServerReq {
                id: "fs".into(),
                name: "Filesystem".into(),
                description: "Local files".into(),
                transport: "stdio".into(),
                command: "npx".into(),
                args: vec![
                    "-y".into(),
                    "@modelcontextprotocol/server-filesystem".into(),
                ],
                env: env_map,
                url: String::new(),
                headers: HashMap::new(),
                enabled: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(stdio.id, "fs");
        assert!(reg.version() > v0);

        // Add http server
        let mut hdrs = HashMap::new();
        hdrs.insert("Authorization".to_string(), "Bearer tok".to_string());
        reg.upsert(UpsertMcpServerReq {
            id: "remote-http".into(),
            name: "Remote HTTP".into(),
            description: String::new(),
            transport: "http".into(),
            command: String::new(),
            args: vec![],
            env: HashMap::new(),
            url: "https://example.com/mcp".into(),
            headers: hdrs,
            enabled: true,
            ..Default::default()
        })
        .unwrap();

        // Add sse server
        reg.upsert(UpsertMcpServerReq {
            id: "legacy-sse".into(),
            name: "Legacy SSE".into(),
            description: String::new(),
            transport: "sse".into(),
            command: String::new(),
            args: vec![],
            env: HashMap::new(),
            url: "https://example.com/sse".into(),
            headers: HashMap::new(),
            enabled: true,
            ..Default::default()
        })
        .unwrap();

        // Disabled server should be omitted
        reg.upsert(UpsertMcpServerReq {
            id: "off".into(),
            name: "Disabled".into(),
            description: String::new(),
            transport: "stdio".into(),
            command: "echo".into(),
            args: vec![],
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            enabled: false,
            ..Default::default()
        })
        .unwrap();

        // Antigravity caps: http=true, sse=false
        let relay = RelayEndpoint {
            base_url: "http://127.0.0.1:47821/".into(),
            token: "clks_session".into(),
        };
        let agy_servers = reg.acp_mcp_servers_for(
            &AcpMcpCapabilities {
                http: true,
                sse: false,
            },
            "agy",
            &env::temp_dir(),
            Some(&relay),
            true,
        );
        assert_eq!(agy_servers.len(), 2);
        assert_eq!(agy_servers[0]["name"], "fs");
        assert_eq!(agy_servers[0]["command"], "npx");
        assert_eq!(agy_servers[0]["env"][0]["name"], "API_KEY");
        assert_eq!(agy_servers[0]["env"][0]["value"], "secret123");
        assert!(agy_servers[0].get("type").is_none());

        assert_eq!(agy_servers[1]["type"], "http");
        assert_eq!(agy_servers[1]["name"], "remote-http");
        assert_eq!(
            agy_servers[1]["url"],
            "http://127.0.0.1:47821/mcp/external/remote-http"
        );
        assert_eq!(
            agy_servers[1]["headers"],
            json!([{ "name": "Authorization", "value": "Bearer clks_session" }])
        );

        // Claude caps: http=true, sse=true
        let claude_servers = reg.acp_mcp_servers_for(
            &AcpMcpCapabilities {
                http: true,
                sse: true,
            },
            "claude",
            &env::temp_dir(),
            Some(&relay),
            true,
        );
        assert_eq!(claude_servers.len(), 3);
        assert_eq!(claude_servers[2]["type"], "sse");
        assert_eq!(claude_servers[2]["name"], "legacy-sse");

        // Delete
        assert!(reg.delete("legacy-sse").unwrap());
        assert!(reg.get("legacy-sse").is_none());
    }

    #[test]
    fn test_import_standard_mcp_json_and_discovery() {
        let dir = env::temp_dir().join(format!("roger-mcp-imp-{}", uuid::Uuid::new_v4()));
        let reg = McpRegistry::open(&dir).unwrap();

        let payload = json!({
            "mcpServers": {
                "playwright": {
                    "command": "npx",
                    "args": ["@playwright/mcp@latest"]
                },
                "linear": {
                    "type": "http",
                    "url": "https://mcp.linear.app/mcp",
                    "headers": { "Authorization": "Bearer abc" }
                }
            }
        });
        let imported = reg.import_json(&payload).unwrap();
        assert_eq!(imported.len(), 2);

        // Re-open from disk to verify persistence
        let reg2 = McpRegistry::open(&dir).unwrap();
        assert_eq!(reg2.list().len(), 2);
        assert_eq!(reg2.get("linear").unwrap().transport, "http");

        // Discovery from a synthetic home covering every Claude and Antigravity source
        let home = dir.join("home");
        let write = |rel: &str, val: Value| {
            let path = home.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_string(&val).unwrap()).unwrap();
        };
        write(
            ".claude.json",
            json!({
                "mcpServers": {
                    "playwright": { "command": "npx", "args": ["@playwright/mcp"] },
                    "github": { "url": "https://api.githubcopilot.com/mcp/" }
                },
                "projects": {
                    home.join("epc").to_string_lossy(): { "mcpServers": { "atlassian": { "type": "sse", "url": "https://mcp.atlassian.com/v1/sse" } } },
                    "/no/longer/exists": { "mcpServers": { "stale": { "url": "https://stale.example/mcp" } } }
                }
            }),
        );
        write(
            "AppSupport/Claude/claude_desktop_config.json",
            json!({ "mcpServers": { "fs": { "command": "npx", "args": ["fs-mcp"] } } }),
        );
        let lanes_root = home.join(".claude/plugins/cache/lanes/0.2.0");
        let old_root = home.join(".claude/plugins/cache/lanes/0.1.0");
        write(
            ".claude/plugins/installed_plugins.json",
            json!({ "version": 2, "plugins": {
                "lanes@lanes": [
                    { "scope": "project", "installPath": old_root, "lastUpdated": "2026-01-01" },
                    { "scope": "user", "installPath": lanes_root, "lastUpdated": "2025-01-01" }
                ],
                "brain@workflow": [
                    { "scope": "project", "installPath": home.join(".claude/plugins/cache/brain"), "lastUpdated": "2026-01-01" }
                ],
                "off@x": [
                    { "scope": "user", "installPath": home.join(".claude/plugins/cache/off"), "lastUpdated": "2026-01-01" }
                ]
            }}),
        );
        write(
            ".claude/settings.json",
            json!({ "enabledPlugins": { "lanes@lanes": true, "brain@workflow": true, "off@x": false } }),
        );
        write(
            ".claude/plugins/cache/off/.mcp.json",
            json!({ "off": { "command": "node", "args": ["off.js"] } }),
        );
        fs::create_dir_all(home.join("epc")).unwrap();
        write(
            ".claude/plugins/cache/lanes/0.2.0/.mcp.json",
            json!({ "lanes": { "command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/dist/server.mjs"] } }),
        );
        write(
            ".claude/plugins/cache/brain/.claude-plugin/plugin.json",
            json!({ "name": "brain", "mcpServers": { "brain": { "command": "bun", "args": ["${CLAUDE_PLUGIN_ROOT}/brain.ts"] } } }),
        );
        write(
            ".gemini/config/plugins/linear/plugin.json",
            json!({ "name": "linear", "mcpServers": "./mcp_config.json" }),
        );
        write(
            ".gemini/config/plugins/linear/mcp_config.json",
            json!({ "mcpServers": { "linear": { "serverUrl": "https://mcp.linear.app/mcp" } } }),
        );
        write(
            ".gemini/config/plugins/picker/mcp_config.json",
            json!({ "mcpServers": { "picker": {
                "command": "node",
                "args": ["${PLUGIN_ROOT}/server.mjs", "--data-dir", "${PLUGIN_DATA}"],
                "env": { "LINEAR_API_KEY": "${LINEAR_API_KEY}" }
            } } }),
        );
        fs::write(home.join(".gemini/config/mcp_config.json"), "").unwrap();

        let mut sources = claude_sources(&home, Some(&home.join("AppSupport")));
        sources.extend(antigravity_sources(&home));
        let discovered = reg2.discover_from_sources(sources);
        let find = |id: &str| discovered.iter().find(|d| d.config.id == id).unwrap();

        assert_eq!(discovered.len(), 8);
        assert!(!find("github").already_configured);
        assert_eq!(find("github").config.transport, "http");
        assert!(find("playwright").already_configured);
        assert_eq!(
            find("atlassian").source,
            format!("claude-project:{}", home.join("epc").display())
        );
        assert!(discovered
            .iter()
            .all(|d| d.config.id != "stale" && d.config.id != "off"));
        assert_eq!(find("atlassian").config.transport, "sse");
        assert_eq!(find("fs").source, "claude-desktop");
        assert_eq!(
            find("lanes").config.args,
            vec![format!("{}/dist/server.mjs", lanes_root.display())]
        );
        assert_eq!(find("brain").source_label, "Claude plugin (brain)");
        assert_eq!(find("linear").source, "antigravity-plugin:linear");
        assert_eq!(find("linear").config.url, "https://mcp.linear.app/mcp");
        let picker = find("picker");
        assert_eq!(
            picker.config.args[2],
            home.join(".gemini/antigravity/plugin_data/picker")
                .to_string_lossy()
        );
        assert_eq!(picker.config.env["LINEAR_API_KEY"], "${LINEAR_API_KEY}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_workdir_servers_only_for_trusted_workspaces() {
        let dir = env::temp_dir().join(format!("roger-mcp-wd-{}", uuid::Uuid::new_v4()));
        let proj = dir.join("proj");
        let other = dir.join("other");
        let write = |path: PathBuf, val: Value| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_string(&val).unwrap()).unwrap();
        };
        let git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        for repo in [&proj, &other] {
            write(
                repo.join(".mcp.json"),
                json!({ "mcpServers": {
                    "repo-tool": { "command": "node", "args": ["tool.js"] },
                    "fs": { "command": "project-fs" }
                } }),
            );
            git(repo, &["init", "-q"]);
        }
        write(
            proj.join(".agents/plugins/picker/mcp_config.json"),
            json!({ "mcpServers": { "picker": { "command": "node", "args": ["${PLUGIN_ROOT}/s.mjs"] } } }),
        );
        fs::create_dir_all(proj.join("sub")).unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-qm", "init"]);
        git(
            &proj,
            &["worktree", "add", "-q", dir.join("wt").to_str().unwrap()],
        );
        git(
            &dir,
            &["clone", "-q", "--local", proj.to_str().unwrap(), "clone"],
        );

        let reg = McpRegistry::open(&dir.join("data")).unwrap();
        reg.upsert(UpsertMcpServerReq {
            id: "fs".into(),
            name: "fs".into(),
            description: String::new(),
            transport: "stdio".into(),
            command: "global-fs".into(),
            args: vec![],
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            enabled: true,
            ..Default::default()
        })
        .unwrap();

        let caps = AcpMcpCapabilities {
            http: true,
            sse: true,
        };
        let names = |agent: &str, cwd: &Path| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = reg
                .acp_mcp_servers_for(&caps, agent, cwd, None, true)
                .iter()
                .map(|s| {
                    (
                        s["name"].as_str().unwrap().to_string(),
                        s["command"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect();
            v.sort();
            v
        };
        let trusted = vec![
            ("fs".to_string(), "project-fs".to_string()),
            ("picker".to_string(), "node".to_string()),
            ("repo-tool".to_string(), "node".to_string()),
        ];

        let global_only = vec![("fs".to_string(), "global-fs".to_string())];
        assert_eq!(names("claude", &proj.join("sub")), global_only);

        let check = reg.workspace_trust(&dir.join("wt"));
        let root = fs::canonicalize(&proj).unwrap();
        assert_eq!(check.root, root.to_string_lossy());
        assert_eq!(check.trusted, None);
        assert_eq!(check.servers, vec!["fs", "repo-tool", "picker"]);

        let v0 = reg.version();
        reg.set_workspace_trust(&check.root, Some(true)).unwrap();
        assert!(reg.version() > v0);
        assert_eq!(reg.workspace_trust(&proj.join("sub")).trusted, Some(true));

        assert_eq!(names("claude", &proj.join("sub")), trusted);
        assert_eq!(names("claude", &dir.join("wt")), trusted);
        assert_eq!(names("claude", &dir.join("clone")), trusted);
        assert_eq!(
            names("agy", &proj),
            vec![
                ("fs".to_string(), "project-fs".to_string()),
                ("repo-tool".to_string(), "node".to_string()),
            ]
        );
        assert_eq!(names("claude", &other), global_only);
        let other_root = reg.workspace_trust(&other).root;
        reg.set_workspace_trust(&other_root, Some(false)).unwrap();
        assert_eq!(names("claude", &other), global_only);

        let reopened = McpRegistry::open(&dir.join("data")).unwrap();
        assert_eq!(reopened.workspace_trust(&other).trusted, Some(false));
        assert_eq!(reopened.list_workspace_trust().len(), 2);
        reopened.set_workspace_trust(&other_root, None).unwrap();
        assert_eq!(reopened.workspace_trust(&other).trusted, None);

        let picker = reg
            .acp_mcp_servers_for(&caps, "claude", &proj, None, true)
            .into_iter()
            .find(|s| s["name"] == "picker")
            .unwrap();
        let plugin_root = root.join(".agents/plugins/picker");
        assert_eq!(
            picker["args"][0],
            format!("{}/s.mjs", plugin_root.display())
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_expand_env_placeholders() {
        env::set_var("ROGER_TEST_MCP_TOK", "tok_999");
        assert_eq!(
            expand_env_placeholders("Bearer ${ROGER_TEST_MCP_TOK}"),
            "Bearer tok_999"
        );
        assert_eq!(
            expand_env_placeholders("Bearer ${env:ROGER_TEST_MCP_TOK}"),
            "Bearer tok_999"
        );
        assert_eq!(
            expand_env_placeholders("${ROGER_DEFINITELY_UNSET_VAR_XYZ}"),
            "${ROGER_DEFINITELY_UNSET_VAR_XYZ}"
        );
        env::remove_var("ROGER_TEST_MCP_TOK");
    }

    #[test]
    fn test_parse_acp_mcp_capabilities() {
        let agy = json!({
            "result": {
                "agentCapabilities": {
                    "mcpCapabilities": { "http": true }
                }
            }
        });
        assert_eq!(
            AcpMcpCapabilities::from_initialize_response(&agy),
            AcpMcpCapabilities {
                http: true,
                sse: false
            }
        );

        let claude = json!({
            "result": {
                "agentCapabilities": {
                    "mcpCapabilities": { "http": true, "sse": true, "acp": true }
                }
            }
        });
        assert_eq!(
            AcpMcpCapabilities::from_initialize_response(&claude),
            AcpMcpCapabilities {
                http: true,
                sse: true
            }
        );
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("roger-mcp-{label}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn http_req(id: &str, url: &str, headers: &[(&str, &str)]) -> UpsertMcpServerReq {
        UpsertMcpServerReq {
            id: id.into(),
            transport: "http".into(),
            url: url.into(),
            headers: pairs(headers),
            enabled: true,
            ..Default::default()
        }
    }

    fn stdio_req(id: &str, args: &[&str], env: &[(&str, &str)]) -> UpsertMcpServerReq {
        UpsertMcpServerReq {
            id: id.into(),
            transport: "stdio".into(),
            command: "npx".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: pairs(env),
            enabled: true,
            ..Default::default()
        }
    }

    fn pairs(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn saved_json(dir: &Path) -> String {
        fs::read_to_string(dir.join("mcp_servers.json")).unwrap()
    }

    #[test]
    fn keys_leave_the_server_list_and_survive_a_toggle() {
        let dir = temp_dir("keys");
        let reg = McpRegistry::open(&dir).unwrap();
        let cfg = reg
            .upsert(http_req(
                "api",
                "https://mcp.example.com/mcp",
                &[
                    ("Authorization", "Bearer sk-live-1"),
                    ("X-Workspace", "acme"),
                    ("X-Api-Key", "${EXAMPLE_KEY}"),
                ],
            ))
            .unwrap();
        assert_eq!(cfg.secret_headers, ["Authorization"]);
        assert!(!saved_json(&dir).contains("sk-live-1"));
        assert_eq!(cfg.headers["X-Api-Key"], "${EXAMPLE_KEY}");
        assert!(cfg.added_at.is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("mcp_servers.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        reg.set_access("api", vec!["claude".into()], vec!["/tmp/repo".into()])
            .unwrap();

        // The UI posts back only what it was given, without keys or access.
        let mut toggled = http_req(
            "api",
            "https://mcp.example.com/mcp",
            &[("X-Workspace", "acme"), ("authorization", "")],
        );
        toggled.enabled = false;
        let after = reg.upsert(toggled).unwrap();
        assert!(!after.enabled);
        assert_eq!(after.agents, ["claude"]);
        assert_eq!(after.repos, ["/tmp/repo"]);
        assert_eq!(after.added_at, cfg.added_at);
        assert_eq!(after.secret_headers, ["Authorization"]);
        assert!(!after.headers.contains_key("authorization"));
        assert_eq!(
            reg.resolved_headers(&after).unwrap()["Authorization"],
            "Bearer sk-live-1"
        );

        // A new value for the same name replaces the key, whatever its case.
        let replaced = reg
            .upsert(http_req(
                "api",
                "https://mcp.example.com/mcp",
                &[("authorization", "Bearer sk-live-2")],
            ))
            .unwrap();
        assert_eq!(replaced.secret_headers, ["authorization"]);
        assert_eq!(
            reg.resolved_headers(&replaced).unwrap()["authorization"],
            "Bearer sk-live-2"
        );
        assert_eq!(
            reg.secrets().get("mcp/api/header/Authorization").unwrap(),
            None
        );
    }

    #[test]
    fn a_new_address_or_command_drops_keys_and_sign_in() {
        let reg = McpRegistry::open(&temp_dir("target")).unwrap();
        reg.upsert(http_req(
            "api",
            "https://mcp.example.com/mcp",
            &[("Authorization", "Bearer one")],
        ))
        .unwrap();
        reg.secrets().set("mcp/api/oauth", "grant").unwrap();

        let same_origin = reg
            .upsert(http_req("api", "https://mcp.example.com/v2", &[]))
            .unwrap();
        assert_eq!(same_origin.secret_headers, ["Authorization"]);

        let moved = reg
            .upsert(http_req("api", "https://evil.example.net/mcp", &[]))
            .unwrap();
        assert!(moved.secret_headers.is_empty());
        assert_eq!(
            reg.secrets().get("mcp/api/header/Authorization").unwrap(),
            None
        );
        assert_eq!(reg.secrets().get("mcp/api/oauth").unwrap(), None);

        reg.upsert(stdio_req("tool", &["pkg"], &[("API_TOKEN", "t0p")]))
            .unwrap();
        let same = reg.upsert(stdio_req("tool", &["pkg"], &[])).unwrap();
        assert_eq!(reg.resolved_env(&same).unwrap()["API_TOKEN"], "t0p");
        let changed = reg.upsert(stdio_req("tool", &["other"], &[])).unwrap();
        assert!(changed.secret_env.is_empty());
        assert_eq!(reg.secrets().get("mcp/tool/env/API_TOKEN").unwrap(), None);
    }

    #[test]
    fn deleting_and_signing_out_remove_the_keys() {
        let reg = McpRegistry::open(&temp_dir("delete")).unwrap();
        let mut req = http_req("api", "https://mcp.example.com/mcp", &[]);
        req.oauth = true;
        reg.save_server(req, ServerSecrets::default()).unwrap();
        reg.secrets().set("mcp/api/oauth", "grant").unwrap();
        let signed_out = reg.sign_out("api").unwrap();
        assert!(signed_out.oauth, "the relay still asks to sign in");
        assert_eq!(reg.secrets().get("mcp/api/oauth").unwrap(), None);

        reg.upsert(stdio_req("tool", &[], &[("API_TOKEN", "t0p")]))
            .unwrap();
        assert!(reg.delete("tool").unwrap());
        assert_eq!(reg.secrets().get("mcp/tool/env/API_TOKEN").unwrap(), None);
    }

    #[test]
    fn save_server_takes_the_cards_keys_and_access_literally() {
        let reg = McpRegistry::open(&temp_dir("save")).unwrap();
        let mut req = http_req("api", "https://mcp.example.com/mcp", &[]);
        req.agents = vec!["claude".into()];
        let with_key = ServerSecrets {
            headers: pairs(&[("Authorization", "Bearer k1"), ("X-Extra", "plain")]),
            env: HashMap::new(),
        };
        let first = reg.save_server(req.clone(), with_key).unwrap();
        assert_eq!(first.secret_headers, ["Authorization", "X-Extra"]);

        req.agents = Vec::new();
        let kept = reg
            .save_server(req.clone(), ServerSecrets::default())
            .unwrap();
        assert!(kept.agents.is_empty());
        assert_eq!(kept.secret_headers, first.secret_headers);

        let replaced = reg
            .save_server(
                req.clone(),
                ServerSecrets {
                    headers: pairs(&[("Authorization", "Bearer k2")]),
                    env: HashMap::new(),
                },
            )
            .unwrap();
        assert_eq!(replaced.secret_headers, ["Authorization"]);
        assert_eq!(reg.secrets().get("mcp/api/header/X-Extra").unwrap(), None);

        let insecure = http_req("other", "http://mcp.example.com/mcp", &[]);
        let secrets = ServerSecrets {
            headers: pairs(&[("Authorization", "Bearer k")]),
            env: HashMap::new(),
        };
        assert!(reg.save_server(insecure, secrets).is_err());

        req.oauth = true;
        let signed_in = reg.save_server(req, ServerSecrets::default()).unwrap();
        assert!(signed_in.oauth && signed_in.secret_headers.is_empty());
    }

    #[test]
    fn declared_servers_may_still_send_a_key_over_plain_http() {
        let declared = validate_and_normalize(http_req(
            "intranet",
            "http://intranet.example/mcp",
            &[("Authorization", "Bearer ${TOKEN}")],
        ));
        assert!(declared.is_ok());
    }

    #[test]
    fn keys_are_not_accepted_over_plain_http_to_another_computer() {
        let reg = McpRegistry::open(&temp_dir("http")).unwrap();
        let key = [("Authorization", "Bearer k")];
        assert!(reg
            .upsert(http_req("a", "http://mcp.example.com/mcp", &key))
            .is_err());
        assert!(reg
            .upsert(http_req("a", "http://127.0.0.1.example.com/mcp", &key))
            .is_err());
        for url in [
            "http://127.0.0.1:9/mcp",
            "http://localhost/mcp",
            "http://[::1]:9/mcp",
        ] {
            reg.upsert(http_req("a", url, &key)).unwrap();
        }
        reg.upsert(http_req("b", "http://intranet.example/mcp", &[]))
            .unwrap();
        assert!(reg.upsert(stdio_req("..", &[], &[])).is_err());
    }

    #[test]
    fn older_files_load_and_their_plain_keys_move_on_the_next_save() {
        let dir = temp_dir("old");
        fs::write(
            dir.join("mcp_servers.json"),
            r#"[{"id":"api","name":"API","transport":"http","url":"https://mcp.example.com/mcp",
                 "headers":{"Authorization":"Bearer old-key"},"enabled":true}]"#,
        )
        .unwrap();
        let reg = McpRegistry::open(&dir).unwrap();
        let loaded = reg.get("api").unwrap();
        assert!(!loaded.oauth && loaded.agents.is_empty());
        let shown = redacted(loaded.clone());
        assert!(shown.headers.is_empty());
        assert_eq!(shown.secret_headers, ["Authorization"]);

        let saved = reg
            .upsert(http_req("api", "https://mcp.example.com/mcp", &[]))
            .unwrap();
        assert!(!saved_json(&dir).contains("old-key"));
        assert_eq!(
            reg.resolved_headers(&saved).unwrap()["Authorization"],
            "Bearer old-key"
        );
    }

    #[test]
    fn an_unreadable_file_is_kept_aside_rather_than_overwritten() {
        let dir = temp_dir("bad");
        fs::write(dir.join("mcp_servers.json"), "[{ broken").unwrap();
        let reg = McpRegistry::open(&dir).unwrap();
        assert!(reg.list().is_empty());
        reg.upsert(stdio_req("tool", &[], &[])).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("mcp_servers.json.bad")).unwrap(),
            "[{ broken"
        );
    }

    #[test]
    fn access_is_limited_by_agent_and_repo_including_worktrees() {
        let dir = temp_dir("scope");
        let repo = dir.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["commit", "-qm", "init", "--allow-empty"]);
        let worktree = dir.join("wt");
        git(&["worktree", "add", "-q", worktree.to_str().unwrap()]);
        let elsewhere = temp_dir("elsewhere");

        let reg = McpRegistry::open(&dir.join("data")).unwrap();
        reg.upsert(http_req("api", "https://mcp.example.com/mcp", &[]))
            .unwrap();
        reg.set_access(
            "api",
            vec!["claude".into()],
            vec![repo.to_string_lossy().into_owned()],
        )
        .unwrap();
        assert!(reg
            .set_access("api", vec![], vec!["relative/path".into()])
            .is_err());

        for cwd in [&repo, &worktree] {
            assert!(reg.relay_target("api", "claude", cwd).is_ok());
        }
        let refusal = |id: &str, agent: &str, cwd: &Path| reg.relay_target(id, agent, cwd).err();
        assert_eq!(refusal("api", "agy", &repo), Some(RelayRefusal::NotAllowed));
        assert_eq!(
            refusal("api", "claude", &elsewhere),
            Some(RelayRefusal::NotAllowed)
        );
        assert_eq!(
            refusal("nope", "claude", &repo),
            Some(RelayRefusal::NotFound)
        );

        let caps = AcpMcpCapabilities {
            http: true,
            sse: true,
        };
        let relay = RelayEndpoint {
            base_url: "http://127.0.0.1:1".into(),
            token: "t".into(),
        };
        let count = |agent: &str, cwd: &Path, relay: Option<&RelayEndpoint>, limited: bool| {
            reg.acp_mcp_servers_for(&caps, agent, cwd, relay, limited)
                .len()
        };
        assert_eq!(count("claude", &worktree, Some(&relay), true), 1);
        assert_eq!(count("claude", &worktree, Some(&relay), false), 0);
        assert_eq!(count("claude", &worktree, None, true), 0);
        assert_eq!(count("agy", &repo, Some(&relay), true), 0);
        assert_eq!(count("claude", &elsewhere, Some(&relay), true), 0);
    }

    #[test]
    fn adding_a_discovered_server_restores_the_keys_it_was_shown_without() {
        let found =
            validate_and_normalize(stdio_req("tool", &["pkg"], &[("API_TOKEN", "t0p")])).unwrap();
        let discovered = || {
            vec![DiscoveredMcpServer {
                source: "claude".into(),
                source_label: "Claude Code".into(),
                config: found.clone(),
                already_configured: false,
            }]
        };
        let mut posted = stdio_req("tool", &["pkg"], &[]);
        restore_from(&mut posted, discovered());
        assert_eq!(posted.env["API_TOKEN"], "t0p");

        let mut other_command = stdio_req("tool", &["else"], &[]);
        restore_from(&mut other_command, discovered());
        assert!(other_command.env.is_empty());
    }
}
