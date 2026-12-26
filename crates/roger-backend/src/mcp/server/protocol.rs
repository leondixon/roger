use axum::{
    body::Bytes,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::future::Future;

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";

pub const ERR_PARSE: i64 = -32700;
pub const ERR_INVALID_REQUEST: i64 = -32600;
pub const ERR_METHOD_NOT_FOUND: i64 = -32601;
pub const ERR_INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

impl ToolDef {
    pub fn new(name: &'static str, description: &'static str, input_schema: Value) -> Self {
        Self {
            name,
            description,
            input_schema,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ToolOutput {
    Json(Value),
    Error(String),
}

impl ToolOutput {
    pub fn ok_json<T: Serialize>(value: &T) -> Self {
        match serde_json::to_value(value) {
            Ok(v) => Self::Json(v),
            Err(e) => Self::Error(format!("Failed to serialize tool output: {e}")),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self::Error(msg.into())
    }

    fn into_mcp_result(self) -> Value {
        match self {
            ToolOutput::Json(v) => {
                let text = serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string());
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                })
            }
            ToolOutput::Error(msg) => json!({
                "content": [{ "type": "text", "text": msg }],
                "isError": true
            }),
        }
    }
}

pub fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

pub fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}

pub async fn method_not_allowed_response() -> Response {
    let mut resp = (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({
            "error": "Method not allowed: Roger MCP endpoints are stateless and only accept POST JSON-RPC 2.0 requests"
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST"));
    resp
}

fn negotiate_protocol_version(params: &Value) -> &'static str {
    if let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) {
        if let Some(&matched) = SUPPORTED_PROTOCOL_VERSIONS
            .iter()
            .find(|&&v| v == requested)
        {
            return matched;
        }
    }
    DEFAULT_PROTOCOL_VERSION
}

async fn handle_single_message<F, Fut>(
    server_name: &str,
    tools: &[ToolDef],
    msg: Value,
    call_tool: &F,
) -> Option<Value>
where
    F: Fn(String, Value) -> Fut,
    Fut: Future<Output = ToolOutput>,
{
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            ERR_INVALID_REQUEST,
            "JSON-RPC message must be an object",
        ));
    };

    let id = obj.get("id").cloned();
    let is_notification = id.is_none();
    let response_id = id.unwrap_or(Value::Null);

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        if is_notification {
            return None;
        }
        return Some(jsonrpc_error(
            response_id,
            ERR_INVALID_REQUEST,
            "Invalid jsonrpc version; expected '2.0'",
        ));
    }

    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // Response or malformed message without method
        if is_notification {
            return None;
        }
        return Some(jsonrpc_error(
            response_id,
            ERR_INVALID_REQUEST,
            "Missing JSON-RPC 'method' field",
        ));
    };

    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let negotiated = negotiate_protocol_version(&params);
            let result = json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": server_name,
                    "version": env!("CARGO_PKG_VERSION")
                }
            });
            if is_notification {
                None
            } else {
                Some(jsonrpc_result(response_id, result))
            }
        }
        "notifications/initialized" | "notifications/cancelled" | "notifications/progress" => None,
        m if m.starts_with("notifications/") => None,
        "ping" => {
            if is_notification {
                None
            } else {
                Some(jsonrpc_result(response_id, json!({})))
            }
        }
        "tools/list" => {
            if is_notification {
                return None;
            }
            let tool_values: Vec<Value> = tools
                .iter()
                .filter_map(|t| serde_json::to_value(t).ok())
                .collect();
            Some(jsonrpc_result(response_id, json!({ "tools": tool_values })))
        }
        "tools/call" => {
            if is_notification {
                return None;
            }
            let Some(name) = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Some(jsonrpc_error(
                    response_id,
                    ERR_INVALID_PARAMS,
                    "tools/call requires non-empty string 'params.name'",
                ));
            };

            if !tools.iter().any(|t| t.name == name) {
                return Some(jsonrpc_error(
                    response_id,
                    ERR_INVALID_PARAMS,
                    format!("Unknown tool '{name}' for MCP server '{server_name}'"),
                ));
            }

            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Some(jsonrpc_error(
                        response_id,
                        ERR_INVALID_PARAMS,
                        "'params.arguments' must be a JSON object",
                    ));
                }
            };

            let output = call_tool(name.to_string(), arguments).await;
            Some(jsonrpc_result(response_id, output.into_mcp_result()))
        }
        other => {
            if is_notification {
                None
            } else {
                Some(jsonrpc_error(
                    response_id,
                    ERR_METHOD_NOT_FOUND,
                    format!("Method not found: {other}"),
                ))
            }
        }
    }
}

/// Handle a Stateless Streamable HTTP MCP POST body (single JSON-RPC 2.0 message or batch).
pub async fn handle_mcp_http<F, Fut>(
    server_name: &str,
    tools: &[ToolDef],
    body: Bytes,
    call_tool: F,
) -> Response
where
    F: Fn(String, Value) -> Fut,
    Fut: Future<Output = ToolOutput>,
{
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(jsonrpc_error(
                    Value::Null,
                    ERR_PARSE,
                    format!("Invalid JSON payload: {e}"),
                )),
            )
                .into_response();
        }
    };

    match payload {
        Value::Object(_) => {
            match handle_single_message(server_name, tools, payload, &call_tool).await {
                Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
                None => StatusCode::ACCEPTED.into_response(),
            }
        }
        Value::Array(items) => {
            if items.is_empty() {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(jsonrpc_error(
                        Value::Null,
                        ERR_INVALID_REQUEST,
                        "Empty JSON-RPC batch",
                    )),
                )
                    .into_response();
            }
            let mut responses = Vec::new();
            for item in items {
                if let Some(resp) =
                    handle_single_message(server_name, tools, item, &call_tool).await
                {
                    responses.push(resp);
                }
            }
            if responses.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                (StatusCode::OK, Json(Value::Array(responses))).into_response()
            }
        }
        _ => (
            StatusCode::BAD_REQUEST,
            Json(jsonrpc_error(
                Value::Null,
                ERR_INVALID_REQUEST,
                "JSON-RPC payload must be a JSON object or batch array",
            )),
        )
            .into_response(),
    }
}

// ============================================================================
// Argument Extraction Helpers
// ============================================================================

pub fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn arg_str_raw(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

pub fn arg_str_any(args: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = arg_str(args, k) {
            return Some(val);
        }
    }
    None
}

pub fn arg_required_str(args: &Value, keys: &[&str]) -> Result<String, String> {
    arg_str_any(args, keys).ok_or_else(|| {
        let primary = keys.first().copied().unwrap_or("value");
        format!("Missing required string argument '{primary}'")
    })
}

pub fn arg_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub fn arg_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(Value::as_u64).map(|v| v as usize)
}

pub fn arg_str_or_num(args: &Value, key: &str) -> Option<String> {
    match args.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(other) => Some(other.to_string()),
    }
}
