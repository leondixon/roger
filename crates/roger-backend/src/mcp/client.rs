//! A minimal MCP client, used only to test a server the user allowed and list its tools.

use crate::mcp::registry::{host_label, is_secure_url};
use crate::runtime::acp_transport::STRIPPED_CREDENTIAL_ENV_VARS;
use crate::workspace::terminal::script_search_path;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};

const PROTOCOL_VERSION: &str = "2025-06-18";
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
/// Long enough for `npx` or `uvx` to download the server first.
const STDIO_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOOL_PAGES: usize = 20;
const MAX_TOOLS: usize = 1000;
const STDERR_KEPT_BYTES: usize = 64 * 1024;
const STDERR_SHOWN_CHARS: usize = 300;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectErrorKind {
    /// DNS, TCP or TLS failure.
    Unreachable,
    /// 401 with OAuth metadata: a browser sign-in works.
    SignInRequired,
    /// 401 or 403 without OAuth metadata, or with credentials already sent.
    Refused,
    CommandNotFound,
    TimedOut,
    /// It answered, but not as an MCP server.
    NotMcp,
    Failed,
}

/// `message` is shown to the user: never put a header, env value or token in it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectError {
    pub kind: ConnectErrorKind,
    pub message: String,
}

fn error(kind: ConnectErrorKind, message: impl Into<String>) -> ConnectError {
    ConnectError {
        kind,
        message: message.into(),
    }
}

fn initialize_request() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "Roger", "version": "0.1.0" }
        }
    })
}

fn initialized_notification() -> Value {
    json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
}

fn tools_request(id: u64, cursor: Option<&str>) -> Value {
    let params = match cursor {
        Some(cursor) => json!({ "cursor": cursor }),
        None => json!({}),
    };
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list", "params": params })
}

fn is_reply_to(message: &Value, id: u64) -> bool {
    message.get("method").is_none() && message.get("id").and_then(Value::as_u64) == Some(id)
}

/// The server's own error text is left out: it can quote what Roger sent.
fn result_of(mut reply: Value, who: &str) -> Result<Value, ConnectError> {
    if let Some(code) = reply.pointer("/error/code").and_then(Value::as_i64) {
        let message = format!("{who} returned an error (code {code}).");
        return Err(error(ConnectErrorKind::Failed, message));
    }
    match reply.get_mut("result") {
        Some(result) => Ok(result.take()),
        None => Err(not_mcp(who)),
    }
}

fn not_mcp(who: &str) -> ConnectError {
    error(
        ConnectErrorKind::NotMcp,
        format!("{who} didn't answer as an MCP server."),
    )
}

/// Adds a `tools/list` page to `tools` and returns the next page's cursor.
fn take_tools(
    result: &Value,
    tools: &mut Vec<ToolInfo>,
    who: &str,
) -> Result<Option<String>, ConnectError> {
    let page = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| not_mcp(who))?;
    for tool in page.iter().take(MAX_TOOLS - tools.len()) {
        tools.push(ToolInfo::deserialize(tool).map_err(|_| not_mcp(who))?);
    }
    Ok(result
        .get("nextCursor")
        .and_then(Value::as_str)
        .filter(|cursor| !cursor.is_empty() && tools.len() < MAX_TOOLS)
        .map(str::to_string))
}

struct HttpSession<'a> {
    client: reqwest::Client,
    url: &'a str,
    host: String,
    headers: HeaderMap,
    session_id: Option<HeaderValue>,
    protocol: Option<HeaderValue>,
    received: usize,
}

pub async fn connect_http(
    url: &str,
    headers: &HashMap<String, String>,
) -> Result<Vec<ToolInfo>, ConnectError> {
    if !is_secure_url(url) {
        let message = "Roger only connects over https, or to this computer.";
        return Err(error(ConnectErrorKind::Failed, message));
    }
    let host = host_label(url);
    let mut sent = HeaderMap::new();
    for (name, value) in headers {
        let parsed = HeaderName::from_bytes(name.as_bytes())
            .ok()
            .zip(HeaderValue::from_str(value).ok());
        let Some((name, mut value)) = parsed else {
            let message = "A header has characters that can't be sent.";
            return Err(error(ConnectErrorKind::Failed, message));
        };
        value.set_sensitive(true);
        sent.insert(name, value);
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| {
            error(
                ConnectErrorKind::Failed,
                "Roger couldn't start a connection.",
            )
        })?;
    let mut session = HttpSession {
        client,
        url,
        host: host.clone(),
        headers: sent,
        session_id: None,
        protocol: None,
        received: 0,
    };
    let tools = tokio::time::timeout(HTTP_TIMEOUT, session.list_tools())
        .await
        .unwrap_or_else(|_| {
            let message = format!("{host} took too long to answer.");
            Err(error(ConnectErrorKind::TimedOut, message))
        });
    session.close().await;
    tools
}

impl HttpSession<'_> {
    async fn list_tools(&mut self) -> Result<Vec<ToolInfo>, ConnectError> {
        let reply = self.call(&initialize_request(), 1).await?;
        let result = result_of(reply, &self.host)?;
        let version = result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .and_then(|v| HeaderValue::from_str(v).ok())
            .ok_or_else(|| not_mcp(&self.host))?;
        self.protocol = Some(version);
        self.post(&initialized_notification()).await?;

        let mut tools = Vec::new();
        let mut cursor = None;
        for page in 0..MAX_TOOL_PAGES as u64 {
            let id = page + 2;
            let reply = self.call(&tools_request(id, cursor.as_deref()), id).await?;
            let result = result_of(reply, &self.host)?;
            cursor = take_tools(&result, &mut tools, &self.host)?;
            if cursor.is_none() {
                break;
            }
        }
        Ok(tools)
    }

    fn request_headers(&self) -> HeaderMap {
        let mut headers = self.headers.clone();
        headers.insert(
            header::ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        if let Some(id) = &self.session_id {
            headers.insert("mcp-session-id", id.clone());
        }
        if let Some(protocol) = &self.protocol {
            headers.insert("mcp-protocol-version", protocol.clone());
        }
        headers
    }

    async fn post(&mut self, message: &Value) -> Result<reqwest::Response, ConnectError> {
        let response = self
            .client
            .post(self.url)
            .headers(self.request_headers())
            .json(message)
            .send()
            .await
            .map_err(|e| self.network_error(&e))?;
        let status = response.status();
        let host = &self.host;
        if status == StatusCode::UNAUTHORIZED {
            return Err(self.unauthorized(&response).await);
        }
        if status == StatusCode::FORBIDDEN {
            let message = format!("{host} refused the connection.");
            return Err(error(ConnectErrorKind::Refused, message));
        }
        if status.is_redirection() {
            let message = format!("{host} tried to redirect, which Roger doesn't follow.");
            return Err(error(ConnectErrorKind::NotMcp, message));
        }
        if !status.is_success() {
            let kind = if status.is_server_error() {
                ConnectErrorKind::Failed
            } else {
                ConnectErrorKind::NotMcp
            };
            let message = format!("{host} answered with HTTP {}.", status.as_u16());
            return Err(error(kind, message));
        }
        if let Some(id) = response.headers().get("mcp-session-id") {
            self.session_id = Some(id.clone());
        }
        Ok(response)
    }

    /// Sends a request and waits for its reply, sent as JSON or as an event stream.
    async fn call(&mut self, request: &Value, id: u64) -> Result<Value, ConnectError> {
        let mut response = self.post(request).await?;
        let is_stream = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        let mut buffer = Vec::new();
        let mut event = String::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| self.network_error(&e))? {
            self.received += chunk.len();
            if self.received > MAX_RESPONSE_BYTES {
                let message = format!("{} sent more than Roger reads.", self.host);
                return Err(error(ConnectErrorKind::Failed, message));
            }
            buffer.extend_from_slice(&chunk);
            if !is_stream {
                continue;
            }
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                if let Some(reply) = read_event_line(&line, &mut event, id) {
                    return Ok(reply);
                }
            }
        }
        let reply = if is_stream {
            read_event_line(&buffer, &mut event, id)
                .or_else(|| read_event_line(b"", &mut event, id))
        } else {
            match serde_json::from_slice::<Value>(&buffer) {
                Ok(Value::Array(batch)) => batch.into_iter().find(|m| is_reply_to(m, id)),
                Ok(message) => Some(message).filter(|m| is_reply_to(m, id)),
                Err(_) => None,
            }
        };
        reply.ok_or_else(|| not_mcp(&self.host))
    }

    fn network_error(&self, cause: &reqwest::Error) -> ConnectError {
        let host = &self.host;
        if cause.is_connect() {
            let message = format!("Roger couldn't reach {host}.");
            error(ConnectErrorKind::Unreachable, message)
        } else {
            let message = format!("The connection to {host} broke off.");
            error(ConnectErrorKind::Failed, message)
        }
    }

    async fn unauthorized(&self, response: &reqwest::Response) -> ConnectError {
        let host = &self.host;
        if self.headers.contains_key(header::AUTHORIZATION) {
            let message = format!("{host} didn't accept the key.");
            return error(ConnectErrorKind::Refused, message);
        }
        let advertised = response
            .headers()
            .get_all(header::WWW_AUTHENTICATE)
            .iter()
            .any(|v| v.to_str().is_ok_and(|v| v.contains("resource_metadata")));
        if advertised || self.publishes_oauth_metadata().await {
            let message = format!("{host} needs you to sign in.");
            return error(ConnectErrorKind::SignInRequired, message);
        }
        let message = format!("{host} refused the connection. It may need a key.");
        error(ConnectErrorKind::Refused, message)
    }

    async fn publishes_oauth_metadata(&self) -> bool {
        let Ok(base) = reqwest::Url::parse(self.url) else {
            return false;
        };
        let path = base.path().trim_end_matches('/');
        let candidates = [
            format!("/.well-known/oauth-protected-resource{path}"),
            "/.well-known/oauth-protected-resource".to_string(),
            "/.well-known/oauth-authorization-server".to_string(),
        ];
        for candidate in candidates {
            let mut url = base.clone();
            url.set_path(&candidate);
            url.set_query(None);
            let Ok(response) = self.client.get(url).send().await else {
                continue;
            };
            if response.status() == StatusCode::OK
                && response.json::<Value>().await.is_ok_and(|v| v.is_object())
            {
                return true;
            }
        }
        false
    }

    async fn close(&self) {
        if self.session_id.is_some() {
            let request = self
                .client
                .delete(self.url)
                .headers(self.request_headers())
                .timeout(CLOSE_TIMEOUT);
            // Courtesy only: the test's result is already known.
            let _ = request.send().await;
        }
    }
}

/// Feeds one line of an event stream; returns the reply to `id` once its event is complete.
fn read_event_line(line: &[u8], event: &mut String, id: u64) -> Option<Value> {
    let line = String::from_utf8_lossy(line);
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(data) = line.strip_prefix("data:") {
        if !event.is_empty() {
            event.push('\n');
        }
        event.push_str(data.strip_prefix(' ').unwrap_or(data));
        return None;
    }
    if !line.is_empty() {
        return None;
    }
    let message = serde_json::from_str::<Value>(&std::mem::take(event)).ok()?;
    is_reply_to(&message, id).then_some(message)
}

/// An empty folder to run a command in, removed afterwards.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create() -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("roger-mcp-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Kills the command and everything it started, also when the test is abandoned midway.
struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // SAFETY: `killpg` only signals; the group is the one this child leads.
            unsafe {
                libc::killpg(pid as libc::pid_t, libc::SIGKILL);
            }
        }
    }
}

enum StdioFailure {
    Exited,
    Connect(ConnectError),
}

/// Runs the command in an empty temporary folder without Roger's own credentials, lists its
/// tools, then stops it and everything it started.
pub async fn connect_stdio(
    command: &str,
    args: &[String],
    env: &HashMap<String, String>,
) -> Result<Vec<ToolInfo>, ConnectError> {
    let search_path = script_search_path().await;
    let path = env
        .get("PATH")
        .map_or(search_path.as_os_str(), |p| OsStr::new(p.as_str()));
    let not_found = || {
        let message = format!("Roger couldn't find '{command}' on this computer.");
        error(ConnectErrorKind::CommandNotFound, message)
    };
    let program = find_program(command, path).ok_or_else(not_found)?;
    let dir = ScratchDir::create().map_err(|e| {
        error(
            ConnectErrorKind::Failed,
            format!("Roger couldn't make a folder: {e}"),
        )
    })?;

    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(&dir.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    for var in STRIPPED_CREDENTIAL_ENV_VARS {
        cmd.env_remove(var);
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("ROGER_") {
            cmd.env_remove(name);
        }
    }
    cmd.env("PATH", search_path).envs(env);
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => not_found(),
        kind => error(
            ConnectErrorKind::Failed,
            format!("Roger couldn't start '{command}': {kind}."),
        ),
    })?;
    let group = ProcessGroup(child.id());
    let no_pipe = || {
        error(
            ConnectErrorKind::Failed,
            "Roger couldn't talk to the command.",
        )
    };
    let stdin = child.stdin.take().ok_or_else(no_pipe)?;
    let stdout = child.stdout.take().ok_or_else(no_pipe)?;
    let mut stderr = child.stderr.take().ok_or_else(no_pipe)?;
    let kept = Arc::new(Mutex::new(Vec::new()));
    let drain = {
        let kept = kept.clone();
        tokio::spawn(async move {
            let mut chunk = [0u8; 4096];
            while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
                let Ok(mut kept) = kept.lock() else { break };
                kept.extend_from_slice(&chunk[..read]);
                let excess = kept.len().saturating_sub(STDERR_KEPT_BYTES);
                kept.drain(..excess);
            }
        })
    };

    let outcome =
        tokio::time::timeout(STDIO_TIMEOUT, StdioSession::new(stdin, stdout).list_tools()).await;
    match outcome {
        Ok(Ok(tools)) => Ok(tools),
        Ok(Err(StdioFailure::Connect(e))) => Err(e),
        Err(_) => Err(error(
            ConnectErrorKind::TimedOut,
            "The command took too long to answer.",
        )),
        Ok(Err(StdioFailure::Exited)) => {
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            drop(group);
            let _ = tokio::time::timeout(Duration::from_secs(1), drain).await;
            let tail = kept
                .lock()
                .map(|bytes| stderr_tail(&bytes, env))
                .unwrap_or_default();
            let mut message = "The command stopped before it answered.".to_string();
            if !tail.is_empty() {
                message = format!("{message} {tail}");
            }
            Err(error(ConnectErrorKind::Failed, message))
        }
    }
}

fn find_program(command: &str, search_path: &OsStr) -> Option<PathBuf> {
    if command.contains('/') {
        return Some(PathBuf::from(command));
    }
    std::env::split_paths(search_path)
        .map(|dir| dir.join(command))
        .find(|candidate| candidate.is_file())
}

fn stderr_tail(bytes: &[u8], env: &HashMap<String, String>) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    let mut values: Vec<&String> = env.values().filter(|v| !v.is_empty()).collect();
    // Longest first, so a value containing another is hidden whole.
    values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    for value in values {
        text = text.replace(value.as_str(), "[hidden]");
    }
    let text = text.trim();
    let skipped = text.chars().count().saturating_sub(STDERR_SHOWN_CHARS);
    text.chars().skip(skipped).collect()
}

/// Newline-delimited JSON-RPC over a child's pipes.
struct StdioSession {
    stdin: ChildStdin,
    stdout: BufReader<tokio::io::Take<ChildStdout>>,
}

impl StdioSession {
    fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            stdin,
            stdout: BufReader::new(stdout.take(MAX_RESPONSE_BYTES as u64)),
        }
    }

    async fn list_tools(mut self) -> Result<Vec<ToolInfo>, StdioFailure> {
        let who = "The command";
        let reply = self.call(&initialize_request(), 1).await?;
        result_of(reply, who).map_err(StdioFailure::Connect)?;
        self.send(&initialized_notification()).await?;

        let mut tools = Vec::new();
        let mut cursor = None;
        for page in 0..MAX_TOOL_PAGES as u64 {
            let id = page + 2;
            let reply = self.call(&tools_request(id, cursor.as_deref()), id).await?;
            let result = result_of(reply, who).map_err(StdioFailure::Connect)?;
            cursor = take_tools(&result, &mut tools, who).map_err(StdioFailure::Connect)?;
            if cursor.is_none() {
                break;
            }
        }
        Ok(tools)
    }

    async fn send(&mut self, message: &Value) -> Result<(), StdioFailure> {
        let line = format!("{message}\n");
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|_| StdioFailure::Exited)
    }

    async fn call(&mut self, request: &Value, id: u64) -> Result<Value, StdioFailure> {
        self.send(request).await?;
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = self.stdout.read_until(b'\n', &mut line).await;
            if !matches!(read, Ok(1..)) {
                return Err(if self.stdout.get_ref().limit() == 0 {
                    StdioFailure::Connect(error(
                        ConnectErrorKind::Failed,
                        "The command sent more than Roger reads.",
                    ))
                } else {
                    StdioFailure::Exited
                });
            }
            // Servers sometimes log to stdout; anything that isn't a message is skipped.
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if is_reply_to(&message, id) {
                return Ok(message);
            }
            let (Some(method), Some(server_id)) = (
                message.get("method").and_then(Value::as_str),
                message.get("id"),
            ) else {
                continue;
            };
            let reply = if method == "ping" {
                json!({ "jsonrpc": "2.0", "id": server_id, "result": {} })
            } else {
                json!({
                    "jsonrpc": "2.0",
                    "id": server_id,
                    "error": { "code": -32601, "message": "Method not found" }
                })
            };
            self.send(&reply).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap as AxumHeaders, Method};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{any, get};
    use axum::{Json, Router};

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        base
    }

    /// Answers like an MCP server with two pages of tools, as JSON or as an event stream.
    fn mcp_server(stream: bool, seen: Arc<Mutex<Vec<String>>>) -> Router {
        let handler = move |method: Method, headers: AxumHeaders, body: String| {
            let seen = seen.clone();
            async move {
                let message: Value = serde_json::from_str(&body).unwrap_or_default();
                let rpc = message["method"].as_str().unwrap_or("").to_string();
                let session = headers.get("mcp-session-id").map(|v| v.to_str().unwrap());
                seen.lock()
                    .unwrap()
                    .push(format!("{method} {rpc} {}", session.unwrap_or("-")));
                let result = match rpc.as_str() {
                    "initialize" => json!({ "protocolVersion": "2025-06-18" }),
                    "tools/list" if message["params"]["cursor"].is_null() => json!({
                        "tools": [{ "name": "one", "description": "First" }],
                        "nextCursor": "more"
                    }),
                    "tools/list" => json!({ "tools": [{ "name": "two" }] }),
                    _ => return axum::http::StatusCode::ACCEPTED.into_response(),
                };
                let reply = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
                let session = [("mcp-session-id", "s-1")];
                if !stream {
                    return (session, Json(reply)).into_response();
                }
                let note = json!({ "jsonrpc": "2.0", "method": "notifications/message" });
                let events = format!(
                    ": hello\r\n\r\nevent: message\r\ndata: {note}\r\n\r\ndata: {reply}\r\n\r\n"
                );
                let content = [("content-type", "text/event-stream")];
                (session, content, events).into_response()
            }
        };
        Router::new().route("/mcp", any(handler))
    }

    #[tokio::test]
    async fn lists_every_page_of_tools_from_json_and_event_streams() {
        for stream in [false, true] {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let base = serve(mcp_server(stream, seen.clone())).await;
            let tools = connect_http(&format!("{base}/mcp"), &HashMap::new())
                .await
                .unwrap();
            let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
            assert_eq!(names, ["one", "two"]);
            assert_eq!(tools[0].description, "First");
            assert_eq!(
                *seen.lock().unwrap(),
                [
                    "POST initialize -",
                    "POST notifications/initialized s-1",
                    "POST tools/list s-1",
                    "POST tools/list s-1",
                    "DELETE  s-1",
                ]
            );
        }
    }

    #[tokio::test]
    async fn tells_a_sign_in_apart_from_a_refusal() {
        let deny = |challenge: &'static str| {
            any(move || async move {
                (StatusCode::UNAUTHORIZED, [("www-authenticate", challenge)]).into_response()
                    as Response
            })
        };
        let advertised = serve(Router::new().route(
            "/mcp",
            deny("Bearer resource_metadata=\"/.well-known/oauth-protected-resource\""),
        ))
        .await;
        let published = serve(Router::new().route("/mcp", deny("Bearer")).route(
            "/.well-known/oauth-authorization-server",
            get(|| async { Json(json!({ "issuer": "x" })) }),
        ))
        .await;
        let neither = serve(Router::new().route("/mcp", deny("Bearer"))).await;
        let kind = |base: String, headers: HashMap<String, String>| async move {
            connect_http(&format!("{base}/mcp"), &headers)
                .await
                .unwrap_err()
                .kind
        };
        let none = HashMap::new;
        assert_eq!(
            kind(advertised.clone(), none()).await,
            ConnectErrorKind::SignInRequired
        );
        assert_eq!(
            kind(published, none()).await,
            ConnectErrorKind::SignInRequired
        );
        assert_eq!(kind(neither, none()).await, ConnectErrorKind::Refused);
        let with_key = HashMap::from([("authorization".to_string(), "Bearer k".to_string())]);
        assert_eq!(kind(advertised, with_key).await, ConnectErrorKind::Refused);
        assert_eq!(
            kind("http://127.0.0.1:1".into(), none()).await,
            ConnectErrorKind::Unreachable
        );
        let web_page = serve(Router::new().route("/mcp", any(|| async { "<html>" }))).await;
        assert_eq!(kind(web_page, none()).await, ConnectErrorKind::NotMcp);
    }

    fn shell(script: &str) -> Vec<String> {
        vec!["-c".to_string(), script.to_string()]
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lists_tools_over_stdio_in_an_empty_folder_and_answers_the_server() {
        let script = r#"
read line
printf '%s\n' 'starting up' '{"jsonrpc":"2.0","id":"p","method":"ping"}'
read pong
case "$pong" in *'"result"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}'
read initialized
read line
printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"%s:%s:%s:%s"}]}}\n' \
  "$(ls -A | wc -l | tr -d ' ')" "${ANTHROPIC_API_KEY-unset}" "${ROGER_SECRET-unset}" "$GIVEN"
sleep 30
"#;
        std::env::set_var("ROGER_SECRET", "leak");
        let env = HashMap::from([("GIVEN".to_string(), "yes".to_string())]);
        let tools = connect_stdio("sh", &shell(script), &env).await.unwrap();
        assert_eq!(tools[0].name, "0:unset:unset:yes");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_early_exit_shows_the_end_of_stderr_without_the_values_passed() {
        let env = HashMap::from([("API_KEY".to_string(), "sk-very-secret".to_string())]);
        let script = r#"printf 'x%.0s' $(seq 1 500) >&2; echo "bad key $API_KEY" >&2; exit 1"#;
        let failure = connect_stdio("sh", &shell(script), &env).await.unwrap_err();
        assert_eq!(failure.kind, ConnectErrorKind::Failed);
        assert!(
            failure.message.ends_with("bad key [hidden]"),
            "{}",
            failure.message
        );
        assert!(!failure.message.contains("sk-very-secret"));
        assert!(failure.message.len() < 360);

        let missing = connect_stdio("roger-no-such-command", &[], &HashMap::new())
            .await
            .unwrap_err();
        assert_eq!(missing.kind, ConnectErrorKind::CommandNotFound);
    }
}
