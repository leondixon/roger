use serde_json::{json, Value};
use std::env;
use std::io::{self, BufRead, Write};
use std::thread;
use std::time::Duration;

fn send_json(out: &mut impl Write, val: &Value) {
    if let Ok(line) = serde_json::to_string(val) {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn send_update(out: &mut impl Write, session_id: &str, update: Value) {
    send_json(
        out,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": update
            }
        }),
    );
}

/// why: the Claude adapter streams the limit text as a normal answer before it fails the prompt.
fn send_quota_refusal(out: &mut impl Write, session_id: &str, req_id: Option<Value>) {
    send_update(
        out,
        session_id,
        json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "You've hit your limit · resets 4pm" }
        }),
    );
    let Some(req_id) = req_id else {
        return;
    };
    let resets = chrono::Utc::now() + chrono::Duration::hours(1);
    send_json(
        out,
        &json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32003,
                "message": "You've hit your limit",
                "data": {
                    "errorKind": "rate_limit",
                    "resetsAt": resets.to_rfc3339(),
                    "rateLimit": {
                        "status": "rejected",
                        "rateLimitType": "five_hour",
                        "resetsAt": resets.timestamp()
                    }
                }
            }
        }),
    );
}

fn send_safeguard_refusal(
    out: &mut impl Write,
    session_id: &str,
    req_id: Option<Value>,
    explanation: Option<&str>,
) {
    if let Some(text) = explanation.map(str::trim).filter(|s| !s.is_empty()) {
        send_update(
            out,
            session_id,
            json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text }
            }),
        );
    }
    if let Some(req_id) = req_id {
        send_json(
            out,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": { "stopReason": "refusal" }
            }),
        );
    }
}

fn parse_refuse_flags() -> (bool, Option<String>) {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut refuse = false;
    let mut reason: Option<String> = None;
    let mut reason_set = false;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--refuse" {
            refuse = true;
        } else if args[i] == "--refuse-reason" {
            reason_set = true;
            if let Some(val) = args.get(i + 1) {
                let trimmed = val.trim();
                reason = (!trimmed.is_empty()).then(|| trimmed.to_string());
                i += 1;
            }
        } else if let Some(val) = args[i].strip_prefix("--refuse-reason=") {
            reason_set = true;
            let trimmed = val.trim();
            reason = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        i += 1;
    }
    if refuse && !reason_set {
        reason = Some("Request refused by provider safeguard.".to_string());
    }
    (refuse, reason)
}

fn extract_prompt_text(params: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(arr) = params.get("prompt").and_then(Value::as_array) {
        for item in arr {
            if let Some(t) = item.get("text").and_then(Value::as_str) {
                parts.push(t.to_string());
            }
        }
    }
    parts.join("\n")
}

fn call_mcp_http_tool(
    mcp_servers: &[Value],
    server_name: &str,
    tool_name: &str,
    arguments: Value,
) -> Result<String, String> {
    let server = mcp_servers
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(server_name))
        .ok_or_else(|| format!("MCP server '{server_name}' not injected into ACP session"))?;
    let url = server
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("MCP server '{server_name}' missing url"))?
        .to_string();

    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(arr) = server.get("headers").and_then(Value::as_array) {
        for h in arr {
            if let (Some(k), Some(v)) = (
                h.get("name").and_then(Value::as_str),
                h.get("value").and_then(Value::as_str),
            ) {
                headers.push((k.to_string(), v.to_string()));
            }
        }
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Failed building tokio runtime for MCP call: {e}"))?;

    rt.block_on(async move {
        let client = reqwest::Client::new();
        let mut req = client.post(&url).json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": tool_name,
                "arguments": arguments
            }
        }));
        for (k, v) in headers {
            req = req.header(&k, &v);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("MCP HTTP POST to {url} failed: {e}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("Failed reading MCP response body: {e}"))?;
        if !status.is_success() {
            return Err(format!("MCP HTTP {status}: {text}"));
        }
        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| format!("Invalid MCP JSON response: {e} ({text})"))?;
        if let Some(err) = parsed.get("error") {
            return Err(format!("MCP JSON-RPC error: {err}"));
        }
        let content_text = parsed
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if parsed.pointer("/result/isError").and_then(Value::as_bool) == Some(true) {
            return Err(content_text);
        }
        Ok(content_text)
    })
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut reader = stdin.lock();

    let fast = env::var("MOCK_ACP_FAST")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let require_perm_env = env::var("MOCK_ACP_REQUIRE_PERMISSION")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let quota_exceeded = env::args().any(|arg| arg == "--quota-exceeded");
    let (refuse_mode, refuse_reason) = parse_refuse_flags();

    let mut session_counter: u64 = 0;
    let mut server_req_counter: u64 = 1000;
    let mut current_cwd = env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| ".".to_string());
    let mut current_model = "mock-default".to_string();
    let mut cumulative_used_tokens: u64 = 0;
    let mut current_mcp_servers: Vec<Value> = Vec::new();
    let mut stay_empty = false;
    let mut line = String::new();

    loop {
        line.clear();
        let bytes = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(_) => break,
        };
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        match method {
            "initialize" => {
                if let Some(req_id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": {
                                "protocolVersion": 1,
                                "agentInfo": {
                                    "name": "roger-mock-acp",
                                    "version": "0.1.0"
                                },
                                "agentCapabilities": {
                                    "loadSession": true,
                                    "mcpCapabilities": {
                                        "http": true,
                                        "sse": true
                                    },
                                    "sessionCapabilities": {
                                        "resume": {},
                                        "load": {},
                                        "fork": {}
                                    }
                                }
                            }
                        }),
                    );
                }
            }
            "session/new" => {
                session_counter += 1;
                if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
                    if !cwd.trim().is_empty() {
                        current_cwd = cwd.trim().to_string();
                    }
                }
                if let Some(arr) = params.get("mcpServers").and_then(Value::as_array) {
                    current_mcp_servers = arr.clone();
                }
                let pid = std::process::id();
                let sid = format!("mock-sess-{pid}-{session_counter}");
                if let Some(req_id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": {
                                "sessionId": sid,
                                "models": {
                                    "currentModelId": current_model,
                                    "availableModels": [
                                        { "modelId": "mock-default", "name": "Mock ACP Agent" },
                                        { "modelId": "mock-fast", "name": "Mock Fast" }
                                    ]
                                }
                            }
                        }),
                    );
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "available_commands_update",
                            "availableCommands": [
                                {
                                    "name": "plan",
                                    "description": "Plan carefully before executing a task."
                                },
                                {
                                    "name": "review",
                                    "description": "Review changes in the current workspace.",
                                    "input": { "hint": "[branch]" }
                                }
                            ]
                        }),
                    );
                }
            }
            "session/resume" | "session/load" => {
                if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
                    if !cwd.trim().is_empty() {
                        current_cwd = cwd.trim().to_string();
                    }
                }
                if let Some(arr) = params.get("mcpServers").and_then(Value::as_array) {
                    current_mcp_servers = arr.clone();
                }
                let sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let reject_env = env::var("MOCK_ACP_REJECT_RESUME")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                if let Some(req_id) = id {
                    if reject_env || sid.is_empty() || sid.starts_with("expired-") {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "error": {
                                    "code": -32603,
                                    "message": format!("Session '{sid}' not found")
                                }
                            }),
                        );
                    } else {
                        if method == "session/load" {
                            // Simulate replayed history update prior to session/load response
                            send_update(
                                &mut out,
                                &sid,
                                json!({
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "replayed-history" }
                                }),
                            );
                        }
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": {
                                    "sessionId": sid,
                                    "models": {
                                        "currentModelId": current_model,
                                        "availableModels": [
                                            { "modelId": "mock-default", "name": "Mock ACP Agent" },
                                            { "modelId": "mock-fast", "name": "Mock Fast" }
                                        ]
                                    },
                                    "modes": {
                                        "currentModeId": "default"
                                    }
                                }
                            }),
                        );
                    }
                }
            }
            "session/fork" => {
                session_counter += 1;
                if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
                    if !cwd.trim().is_empty() {
                        current_cwd = cwd.trim().to_string();
                    }
                }
                if let Some(arr) = params.get("mcpServers").and_then(Value::as_array) {
                    current_mcp_servers = arr.clone();
                }
                let parent_sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("parent");
                let forked_sid = format!("{parent_sid}-fork-{session_counter}");
                if let Some(req_id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": {
                                "sessionId": forked_sid,
                                "models": {
                                    "currentModelId": current_model,
                                    "availableModels": [
                                        { "modelId": "mock-default", "name": "Mock ACP Agent" },
                                        { "modelId": "mock-fast", "name": "Mock Fast" }
                                    ]
                                },
                                "modes": {
                                    "currentModeId": "default"
                                }
                            }
                        }),
                    );
                }
            }
            "session/set_mode" => {
                if let Some(req_id) = id {
                    send_json(&mut out, &json!({ "jsonrpc": "2.0", "id": req_id, "result": {} }));
                }
            }
            "session/set_model" => {
                if let Some(m) = params.get("modelId").and_then(Value::as_str) {
                    current_model = m.to_string();
                }
                if let Some(req_id) = id {
                    send_json(&mut out, &json!({ "jsonrpc": "2.0", "id": req_id, "result": {} }));
                }
            }
            "session/cancel" => {
                // Notification received outside an active prompt; keep session alive.
            }
            "session/prompt" => {
                let sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("mock-sess-1")
                    .to_string();
                let prompt_text = extract_prompt_text(&params);
                let lower = prompt_text.to_lowercase();

                if quota_exceeded {
                    send_quota_refusal(&mut out, &sid, id);
                    continue;
                }

                if refuse_mode {
                    send_safeguard_refusal(&mut out, &sid, id, refuse_reason.as_deref());
                    continue;
                }

                if lower.contains("trigger_refusal_empty") {
                    send_safeguard_refusal(&mut out, &sid, id, None);
                    continue;
                }

                if lower.contains("trigger_refusal") {
                    let custom_reason = prompt_text
                        .lines()
                        .find_map(|l| l.trim().strip_prefix("refuse_reason:"))
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let explanation = custom_reason
                        .or(refuse_reason.as_deref())
                        .or(Some("Request refused by provider safeguard."));
                    send_safeguard_refusal(&mut out, &sid, id, explanation);
                    continue;
                }

                if lower.contains("echo-mcp") {
                    let summary = serde_json::to_string(&current_mcp_servers)
                        .unwrap_or_else(|_| "[]".to_string());
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": format!("MCP_SERVERS={summary}") }
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": {
                                    "stopReason": "end_turn",
                                    "usage": { "inputTokens": 10, "outputTokens": 5, "totalTokens": 15 }
                                }
                            }),
                        );
                    }
                    continue;
                }

                let scripted: Vec<Value> = prompt_text
                    .lines()
                    .filter_map(|line| line.trim().strip_prefix("stream_update: "))
                    .filter_map(|update| serde_json::from_str(update).ok())
                    .collect();
                if !scripted.is_empty() {
                    for update in scripted {
                        send_update(&mut out, &sid, update);
                    }
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                if lower.contains("trigger_connection_lost") {
                    let error = "API Error: Can't reach the API server — check your internet or DNS (ENOTFOUND)";
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": error }
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "error": { "code": -32603, "message": format!("Internal error: {error}") }
                            }),
                        );
                    }
                    continue;
                }

                if lower.contains("trigger_partial_failure") {
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Partial output before the failure" }
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "error": { "code": -32603, "message": "Simulated failure partway" }
                            }),
                        );
                    }
                    continue;
                }

                if lower.contains("trigger_transient_error") {
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "error": {
                                    "code": -32000,
                                    "message": "Simulated transient rate limit error"
                                }
                            }),
                        );
                    }
                    continue;
                }

                // why: tests of branch merging need a turn that leaves a file behind (`writefile: <name>`).
                for name in prompt_text.lines().filter_map(|l| l.strip_prefix("writefile: ")) {
                    let path = std::path::Path::new(&current_cwd).join(name.trim());
                    if let Err(e) = std::fs::write(&path, "written by the mock agent\n") {
                        eprintln!("mock could not write {name}: {e}");
                    }
                }

                if let Some(pid_path) = prompt_text
                    .split_once("pidfile=")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                {
                    let _ = std::fs::write(pid_path, std::process::id().to_string());
                }

                let skip_once = prompt_text
                    .split_once("once=")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .is_some_and(|marker| {
                        let path = std::path::Path::new(marker);
                        if path.exists() {
                            true
                        } else {
                            let _ = std::fs::write(path, "1");
                            false
                        }
                    });

                if !skip_once && lower.contains("silent_compaction") {
                    server_req_counter += 1;
                    let tc_id = format!("tc-compact-{server_req_counter}");
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": tc_id,
                            "title": "Compact conversation",
                            "kind": "other",
                            "status": "in_progress",
                            "_meta": { "claudeCode": { "toolName": "compact" } }
                        }),
                    );
                    thread::sleep(Duration::from_secs(30));
                    continue;
                }

                if lower.contains("silent_model") {
                    thread::sleep(Duration::from_secs(30));
                    continue;
                }

                if let Some(ms) = prompt_text
                    .split_once("open_compaction_then_slow_tool=")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    server_req_counter += 1;
                    let compact_id = format!("tc-compact-{server_req_counter}");
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": compact_id,
                            "title": "Compact conversation",
                            "kind": "other",
                            "status": "in_progress",
                            "_meta": { "claudeCode": { "toolName": "compact" } }
                        }),
                    );
                    server_req_counter += 1;
                    let tool_id = format!("tc-slow-{server_req_counter}");
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": tool_id,
                            "title": "Run build",
                            "kind": "execute",
                            "status": "in_progress"
                        }),
                    );
                    thread::sleep(Duration::from_millis(ms));
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": tool_id,
                            "status": "completed"
                        }),
                    );
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Recovered after open compaction" }
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                if let Some(ms) = prompt_text
                    .split_once("slow_tool=")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    server_req_counter += 1;
                    let tool_id = format!("tc-slow-{server_req_counter}");
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": tool_id,
                            "title": "Run tests",
                            "kind": "execute",
                            "status": "in_progress"
                        }),
                    );
                    thread::sleep(Duration::from_millis(ms));
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": tool_id,
                            "status": "completed"
                        }),
                    );
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Slow tool finished" }
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                // `holdturn=<path>` keeps the turn open until the file exists, then ends it normally.
                if let Some(release) = prompt_text
                    .split_once("holdturn=")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                {
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Partial output while held" }
                        }),
                    );
                    for _ in 0..1500 {
                        if std::path::Path::new(release).exists() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                if let Some(marker) = prompt_text
                    .split_once("silentonce=")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                {
                    let path = std::path::Path::new(marker);
                    if !path.exists() {
                        let _ = std::fs::write(path, "1");
                        if let Some(req_id) = id {
                            send_json(
                                &mut out,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": req_id,
                                    "result": { "stopReason": "end_turn" }
                                }),
                            );
                        }
                        continue;
                    }
                }

                if lower.contains("toolonce") {
                    server_req_counter += 1;
                    let tc_id = format!("tc-toolonce-{server_req_counter}");
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": tc_id,
                            "title": "Read file",
                            "kind": "read",
                            "status": "completed"
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                if lower.contains("emptytool") || stay_empty {
                    stay_empty = true;
                    server_req_counter += 1;
                    let tc_id = format!("tc-empty-{server_req_counter}");
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": tc_id,
                            "title": "Blocked action",
                            "kind": "execute",
                            "status": "failed"
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                if lower.contains("denyabort") {
                    server_req_counter += 1;
                    let perm_rpc_id = server_req_counter;
                    let perm_tc_id = format!("tc-denyabort-{perm_rpc_id}");
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": perm_rpc_id,
                            "method": "session/request_permission",
                            "params": {
                                "sessionId": sid,
                                "toolCall": {
                                    "toolCallId": perm_tc_id,
                                    "title": "rg -l pty",
                                    "kind": "execute"
                                },
                                "options": [
                                    { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                                    { "optionId": "deny", "name": "Deny", "kind": "reject_once" }
                                ]
                            }
                        }),
                    );
                    let mut perm_resp_line = String::new();
                    loop {
                        perm_resp_line.clear();
                        let n = reader.read_line(&mut perm_resp_line).unwrap_or_default();
                        if n == 0 {
                            break;
                        }
                        let Ok(rv) = serde_json::from_str::<Value>(perm_resp_line.trim()) else {
                            continue;
                        };
                        if rv.get("id").and_then(Value::as_u64) == Some(perm_rpc_id) {
                            break;
                        }
                    }
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": perm_tc_id,
                            "title": "rg -l pty",
                            "kind": "execute",
                            "status": "failed"
                        }),
                    );
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                    }
                    continue;
                }

                if lower.contains("waitcancel") {
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Partial output before cancel" }
                        }),
                    );
                    let mut cancel_line = String::new();
                    loop {
                        cancel_line.clear();
                        let n = reader.read_line(&mut cancel_line).unwrap_or_default();
                        if n == 0 {
                            break;
                        }
                        let Ok(cv) = serde_json::from_str::<Value>(cancel_line.trim()) else {
                            continue;
                        };
                        if cv.get("method").and_then(Value::as_str) == Some("session/cancel") {
                            break;
                        }
                    }
                    if let Some(req_id) = id {
                        send_json(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": { "stopReason": "cancelled" }
                            }),
                        );
                    }
                    continue;
                }

                // 1. Emit initial ACP plan (task breakdown)
                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "plan",
                        "entries": [
                            {
                                "content": "Inspect workspace context",
                                "priority": "high",
                                "status": "in_progress"
                            },
                            {
                                "content": "Prepare response summary",
                                "priority": "medium",
                                "status": "pending"
                            }
                        ]
                    }),
                );

                // 2. Emit thought chunk
                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "agent_thought_chunk",
                        "content": {
                            "type": "text",
                            "text": format!("Inspecting request in workspace `{current_cwd}` using model `{current_model}`.")
                        }
                    }),
                );

                // 2. Emit tool_call + tool_call_update
                let tc_id = format!("tc-inspect-{session_counter}-{server_req_counter}");
                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": tc_id,
                        "title": "Inspect workspace context",
                        "kind": "read",
                        "status": "in_progress",
                        "rawInput": { "cwd": current_cwd }
                    }),
                );
                if !fast {
                    thread::sleep(Duration::from_millis(15));
                }
                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": tc_id,
                        "title": "Inspect workspace context",
                        "kind": "read",
                        "status": "completed",
                        "rawOutput": { "cwd": current_cwd, "ok": true }
                    }),
                );

                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "plan",
                        "entries": [
                            {
                                "content": "Inspect workspace context",
                                "priority": "high",
                                "status": "completed"
                            },
                            {
                                "content": "Prepare response summary",
                                "priority": "medium",
                                "status": "in_progress"
                            }
                        ]
                    }),
                );

                let mut extra_notes: Vec<String> = Vec::new();

                // 3. Optional interactive permission handshake
                let needs_perm = require_perm_env
                    || lower.contains("permission")
                    || lower.contains("approve")
                    || lower.contains("run ");
                if needs_perm {
                    server_req_counter += 1;
                    let perm_rpc_id = server_req_counter;
                    let perm_tc_id = format!("tc-perm-{perm_rpc_id}");
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": perm_rpc_id,
                            "method": "session/request_permission",
                            "params": {
                                "sessionId": sid,
                                "toolCall": {
                                    "toolCallId": perm_tc_id,
                                    "title": "Execute workspace action",
                                    "kind": "execute"
                                },
                                "options": [
                                    { "optionId": "allow_once", "name": "Allow Once", "kind": "allow_once" },
                                    { "optionId": "allow_always", "name": "Always Allow", "kind": "allow_always" },
                                    { "optionId": "reject_once", "name": "Deny", "kind": "reject_once" }
                                ]
                            }
                        }),
                    );

                    // Wait for JSON-RPC response matching perm_rpc_id
                    let mut perm_resp_line = String::new();
                    let mut perm_outcome_desc = "cancelled".to_string();
                    loop {
                        perm_resp_line.clear();
                        let n = reader.read_line(&mut perm_resp_line).unwrap_or_default();
                        if n == 0 {
                            break;
                        }
                        let Ok(rv) = serde_json::from_str::<Value>(perm_resp_line.trim()) else {
                            continue;
                        };
                        if rv.get("id").and_then(Value::as_u64) == Some(perm_rpc_id) {
                            let outcome = rv
                                .pointer("/result/outcome/outcome")
                                .and_then(Value::as_str)
                                .unwrap_or("cancelled");
                            let opt_id = rv
                                .pointer("/result/outcome/optionId")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            perm_outcome_desc = if outcome == "selected" && !opt_id.is_empty() {
                                format!("selected:{opt_id}")
                            } else {
                                outcome.to_string()
                            };
                            break;
                        }
                    }

                    let status = if perm_outcome_desc.starts_with("selected:allow") {
                        "completed"
                    } else {
                        "failed"
                    };
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": perm_tc_id,
                            "title": "Execute workspace action",
                            "kind": "execute",
                            "status": status,
                            "rawOutput": { "permission": perm_outcome_desc }
                        }),
                    );
                    extra_notes.push(format!("Permission decision: `{perm_outcome_desc}`."));
                }

                // 4. Optional environment check (never prints secret values)
                if lower.contains("envcheck") {
                    let has_session_token = env::var("ROGER_SESSION_TOKEN")
                        .map(|v| !v.trim().is_empty())
                        .unwrap_or(false);
                    let has_api_url = env::var("ROGER_API_URL")
                        .map(|v| !v.trim().is_empty())
                        .unwrap_or(false);
                    let linear_stripped = env::var("LINEAR_API_KEY").is_err();
                    let slack_stripped = ["SLACK_BOT_TOKEN", "SLACK_USER_TOKEN", "SLACK_APP_TOKEN"]
                        .iter()
                        .all(|var| env::var(var).is_err());
                    extra_notes.push(format!(
                        "Env check: session_token={has_session_token}, api_url={has_api_url}, linear_stripped={linear_stripped}, slack_stripped={slack_stripped}."
                    ));
                }

                // why: the redaction tests need an agent that prints a key it was given (`printenv: <name>`).
                for name in prompt_text.lines().filter_map(|l| l.strip_prefix("printenv: ")) {
                    let value = env::var(name.trim()).unwrap_or_else(|_| "unset".into());
                    extra_notes.push(format!("{}={value};", name.trim()));
                }

                if lower.contains("promptcheck") {
                    extra_notes.push(format!("Prompt echo: {prompt_text}"));
                }

                // 5. Optional HTTP MCP tool invocation (`mcp: <server> <tool> [<json_args>]`)
                if let Some(pos) = lower.find("mcp:") {
                    let raw_mcp = prompt_text[pos + 4..].lines().next().unwrap_or("").trim();
                    let mut parts = raw_mcp.splitn(3, char::is_whitespace);
                    let server_name = parts.next().unwrap_or("").trim();
                    let tool_name = parts.next().unwrap_or("").trim();
                    let raw_args = parts.next().unwrap_or("").trim();
                    if !server_name.is_empty() && !tool_name.is_empty() {
                        let arguments: Value = if raw_args.is_empty() {
                            json!({})
                        } else {
                            serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}))
                        };
                        server_req_counter += 1;
                        let mcp_tc_id = format!("tc-mcp-{server_req_counter}");
                        let tc_title = format!("mcp__{server_name}__{tool_name}");
                        send_update(
                            &mut out,
                            &sid,
                            json!({
                                "sessionUpdate": "tool_call",
                                "toolCallId": mcp_tc_id,
                                "title": tc_title,
                                "kind": "execute",
                                "status": "in_progress",
                                "rawInput": arguments
                            }),
                        );
                        match call_mcp_http_tool(
                            &current_mcp_servers,
                            server_name,
                            tool_name,
                            arguments,
                        ) {
                            Ok(output_text) => {
                                send_update(
                                    &mut out,
                                    &sid,
                                    json!({
                                        "sessionUpdate": "tool_call_update",
                                        "toolCallId": mcp_tc_id,
                                        "title": tc_title,
                                        "kind": "execute",
                                        "status": "completed",
                                        "rawOutput": {
                                            "ok": true,
                                            "text": output_text
                                        }
                                    }),
                                );
                                extra_notes.push(format!("MCP output:\n```json\n{output_text}\n```"));
                            }
                            Err(err) => {
                                send_update(
                                    &mut out,
                                    &sid,
                                    json!({
                                        "sessionUpdate": "tool_call_update",
                                        "toolCallId": mcp_tc_id,
                                        "title": tc_title,
                                        "kind": "execute",
                                        "status": "failed",
                                        "rawOutput": {
                                            "ok": false,
                                            "error": err
                                        }
                                    }),
                                );
                                extra_notes.push(format!("MCP error: {err}"));
                            }
                        }
                    }
                }

                // 6. Stream agent_message_chunk response
                let has_attached_ctx = prompt_text.contains("<attached_context>");
                let summary_line = prompt_text
                    .lines()
                    .rev()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("(empty prompt)");

                let mut chunks = vec![
                    format!("Mock ACP (`{current_model}`) processed your prompt.\n\n"),
                    format!("- Workspace: `{current_cwd}`\n"),
                    format!("- Prompt summary: {summary_line}\n"),
                ];
                if has_attached_ctx {
                    chunks.push("- Attached context block detected and included.\n".to_string());
                }
                for note in extra_notes {
                    chunks.push(format!("\n{note}\n"));
                }

                let mut response_chars: u64 = 0;
                for chunk in chunks {
                    response_chars += chunk.len() as u64;
                    send_update(
                        &mut out,
                        &sid,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": chunk }
                        }),
                    );
                    if !fast {
                        thread::sleep(Duration::from_millis(12));
                    }
                }

                let input_tokens = ((prompt_text.len() as u64) / 4).max(120);
                let output_tokens = (response_chars / 4).max(32);
                cumulative_used_tokens = cumulative_used_tokens.saturating_add(input_tokens + output_tokens);
                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "usage_update",
                        "used": cumulative_used_tokens,
                        "size": 200_000,
                        "_meta": {
                            "antigravity": {
                                "turnUsage": {
                                    "inputTokens": input_tokens,
                                    "outputTokens": output_tokens,
                                    "cachedReadTokens": 0,
                                    "cachedWriteTokens": 0,
                                    "thoughtTokens": 24,
                                    "totalTokens": input_tokens + output_tokens
                                }
                            }
                        }
                    }),
                );

                send_update(
                    &mut out,
                    &sid,
                    json!({
                        "sessionUpdate": "plan",
                        "entries": [
                            {
                                "content": "Inspect workspace context",
                                "priority": "high",
                                "status": "completed"
                            },
                            {
                                "content": "Prepare response summary",
                                "priority": "medium",
                                "status": "completed"
                            }
                        ]
                    }),
                );

                if let Some(req_id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": { "stopReason": "end_turn" }
                        }),
                    );
                }
            }
            _ => {
                if let Some(req_id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "error": { "code": -32601, "message": format!("Method not found: {method}") }
                        }),
                    );
                }
            }
        }
    }
}
