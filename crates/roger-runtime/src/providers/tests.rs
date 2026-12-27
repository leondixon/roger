use super::antigravity::*;
use super::claude::*;
use super::models::*;
use super::usage::*;
use roger_backend_models::models::AppSettings;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;
use tokio::sync::{mpsc, Mutex};

#[test]
fn test_build_claude_code_args_maps_settings() {
    let mut settings = AppSettings::default();
    let args = build_claude_code_args("", None, &[], &settings);
    assert_eq!(
        args,
        vec![
            "-p",
            "--no-session-persistence",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--autocompact",
            "160000",
            "--exclude-dynamic-system-prompt-sections",
        ]
    );
    assert!(!args.iter().any(|a| a == "--bare"));
    assert!(!args.iter().any(|a| a == "--effort"));

    settings.claude_permission_mode = "acceptEdits".into();
    let args = build_claude_code_args("Be terse", Some("opus"), &["/tmp/a".into()], &settings);
    let joined = args.join(" ");
    assert!(args.iter().any(|a| a == "--no-session-persistence"));
    assert!(args.iter().any(|a| a == "--exclude-dynamic-system-prompt-sections"));
    assert!(joined.contains("--autocompact 160000"));
    assert!(!args.iter().any(|a| a == "--bare"));
    assert!(!args.iter().any(|a| a == "--effort"));
    assert!(joined.contains("--append-system-prompt Be terse"));
    assert!(joined.contains("--model opus"));
    assert!(joined.contains("--permission-mode acceptEdits"));
    assert!(joined.contains("--add-dir /tmp/a"));

    settings.claude_permission_mode = "bypassPermissions".into();
    settings.execution_mode = "Off".into();
    let args = build_claude_code_args("", None, &[], &settings);
    assert!(args.iter().any(|a| a == "--no-session-persistence"));
    assert!(args.iter().any(|a| a == "--exclude-dynamic-system-prompt-sections"));
    assert!(args.windows(2).any(|w| w == ["--autocompact", "160000"]));
    assert!(!args.iter().any(|a| a == "--bare"));
    assert!(!args.iter().any(|a| a == "--permission-mode"));
}

#[test]
fn test_is_frontier_claude_model() {
    assert!(is_frontier_claude_model(Some("opus")));
    assert!(is_frontier_claude_model(Some("claude-opus-4-6")));
    assert!(is_frontier_claude_model(Some("  OPUS  ")));
    assert!(is_frontier_claude_model(Some("fable")));
    assert!(is_frontier_claude_model(Some("  Fable ")));
    assert!(!is_frontier_claude_model(Some("sonnet")));
    assert!(!is_frontier_claude_model(Some("claude-sonnet-4-5")));
    assert!(!is_frontier_claude_model(Some("haiku")));
    assert!(!is_frontier_claude_model(Some("")));
    assert!(!is_frontier_claude_model(Some("   ")));
    assert!(!is_frontier_claude_model(None));
}

#[test]
fn test_build_claude_code_args_minimal_mode_opus() {
    let settings = AppSettings {
        claude_minimal_mode: true,
        ..Default::default()
    };

    let args = build_claude_code_args("Be concise", Some("opus"), &[], &settings);
    assert!(args.iter().any(|a| a == "--no-session-persistence"));
    assert!(args.iter().any(|a| a == "--system-prompt"));
    assert!(!args.iter().any(|a| a == "--append-system-prompt"));
    assert!(!args.iter().any(|a| a == "--exclude-dynamic-system-prompt-sections"));
    assert!(!args.iter().any(|a| a == "--bare"));
    assert!(args.windows(2).any(|w| w == ["--tools", "Bash"]));
    assert!(args.iter().any(|a| a == "--safe-mode"));
    assert!(args.iter().any(|a| a == "--strict-mcp-config"));
    assert!(args.windows(2).any(|w| w == ["--effort", "high"]));

    let prompt_idx = args.iter().position(|a| a == "--system-prompt").unwrap();
    let prompt_val = &args[prompt_idx + 1];
    assert!(prompt_val.contains("Bash"));
    assert!(prompt_val.contains("Be concise"));
}

#[test]
fn test_build_claude_code_args_minimal_mode_non_frontier_falls_back() {
    let settings = AppSettings {
        claude_minimal_mode: true,
        ..Default::default()
    };

    for model in [Some("sonnet"), Some("haiku"), None] {
        let args = build_claude_code_args("Be terse", model, &[], &settings);
        assert!(args.iter().any(|a| a == "--no-session-persistence"));
        assert!(args.iter().any(|a| a == "--exclude-dynamic-system-prompt-sections"));
        assert!(args.windows(2).any(|w| w == ["--append-system-prompt", "Be terse"]));
        assert!(!args.iter().any(|a| a == "--system-prompt"));
        assert!(!args.iter().any(|a| a == "--tools"));
        assert!(!args.iter().any(|a| a == "--safe-mode"));
        assert!(!args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(!args.iter().any(|a| a == "--effort"));
        assert!(!args.iter().any(|a| a == "--bare"));
    }
}

#[test]
fn test_build_claude_code_args_minimal_mode_disabled_preserves_opus() {
    let settings = AppSettings {
        claude_minimal_mode: false,
        ..Default::default()
    };

    let args = build_claude_code_args("Be terse", Some("opus"), &[], &settings);
    assert!(args.iter().any(|a| a == "--no-session-persistence"));
    assert!(args.iter().any(|a| a == "--exclude-dynamic-system-prompt-sections"));
    assert!(args.windows(2).any(|w| w == ["--append-system-prompt", "Be terse"]));
    assert!(!args.iter().any(|a| a == "--system-prompt"));
    assert!(!args.iter().any(|a| a == "--tools"));
    assert!(!args.iter().any(|a| a == "--safe-mode"));
    assert!(!args.iter().any(|a| a == "--strict-mcp-config"));
    assert!(!args.iter().any(|a| a == "--effort"));
    assert!(!args.iter().any(|a| a == "--bare"));
}

#[test]
fn test_extract_claude_result_input_tokens() {
    let full = json!({
        "type": "result",
        "usage": {
            "input_tokens": 120,
            "cache_read_input_tokens": 4500,
            "cache_creation_input_tokens": 380,
            "output_tokens": 99
        }
    });
    assert_eq!(extract_claude_result_input_tokens(&full), Some(5000));

    let partial = json!({
        "type": "result",
        "usage": {
            "cache_read_input_tokens": 250
        }
    });
    assert_eq!(extract_claude_result_input_tokens(&partial), Some(250));

    let zero = json!({
        "type": "result",
        "usage": {
            "input_tokens": 0,
            "cache_read_input_tokens": 0,
            "cache_creation_input_tokens": 0
        }
    });
    assert_eq!(extract_claude_result_input_tokens(&zero), None);

    let no_usage = json!({ "type": "result", "result": "ok" });
    assert_eq!(extract_claude_result_input_tokens(&no_usage), None);

    let non_result = json!({
        "type": "assistant",
        "usage": { "input_tokens": 500 }
    });
    assert_eq!(extract_claude_result_input_tokens(&non_result), None);
}

#[test]
fn test_claude_stream_line_text_dedupes_partials_and_surfaces_errors() {
    let mut partials = false;
    let delta = json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}});
    assert_eq!(claude_stream_line_text(&delta, &mut partials, false).unwrap().as_deref(), Some("Hi"));
    assert!(partials);

    let thinking = json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hmm"}}});
    assert_eq!(claude_stream_line_text(&thinking, &mut partials, true).unwrap(), None);

    let full = json!({"type":"assistant","message":{"content":[{"type":"text","text":"Hi"}]}});
    assert_eq!(claude_stream_line_text(&full, &mut partials, true).unwrap(), None);

    let result = json!({"type":"result","is_error":false,"result":"Hi"});
    assert_eq!(claude_stream_line_text(&result, &mut partials, true).unwrap(), None);

    let mut fresh = false;
    assert_eq!(
        claude_stream_line_text(&full, &mut fresh, false).unwrap().as_deref(),
        Some("Hi")
    );
    assert_eq!(
        claude_stream_line_text(&result, &mut fresh, false).unwrap().as_deref(),
        Some("Hi")
    );

    let err = json!({"type":"result","is_error":true,"result":"Not logged in"});
    assert_eq!(claude_stream_line_text(&err, &mut fresh, true).unwrap_err(), "Not logged in");
}

#[tokio::test]
async fn test_stream_claude_code_streams_and_strips_api_key_env() {
    use std::os::unix::fs::PermissionsExt;

    let script_path =
        std::env::temp_dir().join(format!("mock-claude-{}.py", uuid::Uuid::new_v4()));
    let script = r#"#!/usr/bin/env python3
import json, os, sys
prompt = sys.stdin.read()
billing = "api" if os.environ.get("ANTHROPIC_API_KEY") else "subscription"
for text in ["echo:", prompt, " via ", billing, " model=", sys.argv[sys.argv.index("--model") + 1]]:
    print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}}), flush=True)
print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": "dup"}]}}), flush=True)
print(json.dumps({"type": "result", "is_error": False, "result": "dup"}), flush=True)
"#;
    std::fs::write(&script_path, script).unwrap();
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

    let settings = AppSettings {
        claude_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };

    std::env::set_var("ANTHROPIC_API_KEY", "sk-test-should-be-stripped");
    let (tx, mut rx) = mpsc::channel(32);
    let result =
        stream_claude_code("sys", "hello", Some("sonnet"), None, &[], &settings, &tx).await;
    std::env::remove_var("ANTHROPIC_API_KEY");
    drop(tx);
    let _ = std::fs::remove_file(&script_path);

    result.unwrap();
    let mut out = String::new();
    while let Some(chunk) = rx.recv().await {
        out.push_str(&chunk.unwrap());
    }
    assert_eq!(out, "echo:hello via subscription model=sonnet");
}

#[tokio::test]
async fn test_stream_antigravity_acp_streams_chunks_sets_model_and_handles_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = pool_test_guard().lock().await;
    let script_path = std::env::temp_dir().join(format!(
        "mock-agy-stream-{}.py",
        uuid::Uuid::new_v4()
    ));
    let script = r#"#!/usr/bin/env python3
import json, sys

if len(sys.argv) < 2 or sys.argv[1] != "acp":
    sys.stderr.write("expected acp subcommand\n")
    sys.exit(2)

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

chosen_model = None
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": req_id, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "sessionId": "sess-dm-1",
                "models": {
                    "currentModelId": "flash",
                    "availableModels": [
                        {"modelId": "flash", "name": "Flash"},
                        {"modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)"}
                    ]
                }
            }
        })
    elif method == "session/set_model":
        chosen_model = msg.get("params", {}).get("modelId")
        send({"jsonrpc": "2.0", "id": req_id, "result": {"ok": True}})
    elif method == "session/prompt":
        send({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "session/request_permission",
            "params": {
                "toolCall": {"title": "Read file"},
                "options": [{"optionId": "allow-1", "name": "Allow once", "kind": "allow_once"}]
            }
        })
        perm_reply = json.loads(sys.stdin.readline())
        outcome = perm_reply.get("result", {}).get("outcome", {}).get("outcome")
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess-dm-1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": f"Hello from ACP ({chosen_model}, {outcome})"}
                }
            }
        })
        send({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
        break
"#;
    std::fs::write(&script_path, script).unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        antigravity_model: "gemini-4-neon-high".to_string(),
        ..Default::default()
    };

    let (tx, mut rx) = mpsc::channel(16);
    stream_antigravity_acp_with_session(
        "System prompt",
        "Hi bot",
        Some("gemini-4-neon-high"),
        None,
        &[],
        &settings,
        None,
        &tx,
    )
    .await
    .expect("stream_antigravity_acp_with_session should succeed");
    drop(tx);

    let mut collected = String::new();
    while let Some(item) = rx.recv().await {
        collected.push_str(&item.unwrap());
    }
    assert_eq!(collected, "Hello from ACP (gemini-4-neon-high, selected)");

    let _ = std::fs::remove_file(&script_path);
}

#[tokio::test]
async fn test_stream_antigravity_acp_claude_parity_features() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-agy-parity-{}", uuid::Uuid::new_v4()));
    let ws1 = dir.join("ws1");
    let ws2 = dir.join("ws2");
    std::fs::create_dir_all(&ws1).unwrap();
    std::fs::create_dir_all(&ws2).unwrap();
    let script_path = dir.join("mock-agy-parity.py");
    let log_path = dir.join("recorded.json");

    let script = format!(
        r#"#!/usr/bin/env python3
import json, sys

args = sys.argv[1:]
recorded = {{"args": args, "session_new_meta": None, "mode_set": None, "prompt_text": None}}

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        send({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{
                    "_meta": {{"antigravity": {{"systemPrompt": {{"append": True}}}}}}
                }}
            }}
        }})
    elif method == "session/new":
        recorded["session_new_meta"] = msg.get("params", {{}}).get("_meta")
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"sessionId": "sess-parity-1"}}}})
    elif method == "session/set_mode":
        recorded["mode_set"] = msg.get("params", {{}}).get("modeId")
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{}}}})
    elif method == "session/prompt":
        prompt_items = msg.get("params", {{}}).get("prompt", [])
        recorded["prompt_text"] = prompt_items[0].get("text") if prompt_items else ""
        with open({log_path:?}, "w") as lf:
            json.dump(recorded, lf)
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": "sess-parity-1",
                "update": {{"sessionUpdate": "agent_thought_chunk", "content": {{"type": "text", "text": "thinking 1"}}}}
            }}
        }})
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": "sess-parity-1",
                "update": {{"sessionUpdate": "agent_thought_chunk", "content": {{"type": "text", "text": "thinking 2"}}}}
            }}
        }})
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": "sess-parity-1",
                "update": {{"sessionUpdate": "tool_call", "toolCallId": "tc-1", "title": "Read file", "kind": "read"}}
            }}
        }})
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": "sess-parity-1",
                "update": {{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "Final answer."}}}}
            }}
        }})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})
        break
"#,
        log_path = log_path.to_string_lossy()
    );
    std::fs::write(&script_path, script).unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    let mut settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        antigravity_permission_mode: "accept-edits".to_string(),
        ..Default::default()
    };

    // Explicit nonexistent working dir must fail fast before spawning
    let (tx0, _rx0) = mpsc::channel(4);
    let dir_err = stream_antigravity_acp_with_session(
        "Sys",
        "Hi",
        None,
        Some("/nonexistent/working/dir/roger-agy"),
        &[],
        &settings,
        None,
        &tx0,
    )
    .await
    .unwrap_err();
    assert!(dir_err.contains("Working directory does not exist"));

    // Native systemPrompt.append + session/set_mode + --add-dir + thinking/tool markers
    let (tx, mut rx) = mpsc::channel(16);
    let extra = vec![ws2.to_string_lossy().to_string()];
    stream_antigravity_acp_with_session(
        "You are Builder.",
        "Implement feature X",
        None,
        Some(&ws1.to_string_lossy()),
        &extra,
        &settings,
        None,
        &tx,
    )
    .await
    .expect("parity stream_antigravity_acp_with_session should succeed");
    drop(tx);

    let mut output = String::new();
    while let Some(item) = rx.recv().await {
        output.push_str(&item.unwrap());
    }
    assert_eq!(output.matches("_[Thinking...]_").count(), 1);
    assert!(output.contains("_[Using tool: Read file]_"));
    assert!(output.contains("Final answer."));

    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(&log_path).unwrap()).unwrap();
    assert_eq!(
        recorded.pointer("/session_new_meta/antigravity/systemPrompt/append").and_then(|v| v.as_str()),
        Some("You are Builder.")
    );
    assert_eq!(recorded.get("mode_set").and_then(|v| v.as_str()), Some("accept-edits"));
    assert_eq!(recorded.get("prompt_text").and_then(|v| v.as_str()), Some("Implement feature X"));
    let args: Vec<&str> = recorded["args"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(args.contains(&"--add-dir"));
    assert!(args.contains(&ws2.to_string_lossy().as_ref()));

    // Bypass mode passes --dangerously-skip-permissions
    settings.antigravity_permission_mode = "bypass".to_string();
    let (tx2, _rx2) = mpsc::channel(16);
    stream_antigravity_acp_with_session(
        "You are Builder.",
        "Quick check",
        None,
        Some(&ws1.to_string_lossy()),
        &[],
        &settings,
        None,
        &tx2,
    )
    .await
    .expect("bypass stream_antigravity_acp_with_session should succeed");
    let recorded2: Value = serde_json::from_str(&std::fs::read_to_string(&log_path).unwrap()).unwrap();
    let args2: Vec<&str> = recorded2["args"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(args2.contains(&"--dangerously-skip-permissions"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Fake `agy` whose `session/new` answers with `session_reply` (a Python dict entry).
async fn check_fake_antigravity(session_reply: &str) -> roger_backend_models::models::IntegrationCheck {
    use std::os::unix::fs::PermissionsExt;

    let script_path = std::env::temp_dir().join(format!(
        "mock-agy-acp-{}.py",
        uuid::Uuid::new_v4()
    ));
    let script = r#"#!/usr/bin/env python3
import json, sys

if len(sys.argv) > 1 and sys.argv[1] == "--version":
    print("agy 0.9.0-mock")
    sys.exit(0)

if len(sys.argv) < 2 or sys.argv[1] != "acp":
    sys.stderr.write("expected acp subcommand\n")
    sys.exit(2)

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    if msg.get("method") == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": msg.get("id"),
            "result": {
                "protocolVersion": 1,
                "agentInfo": {"name": "antigravity-mock", "version": "0.9.0-mock"}
            }
        })
    if msg.get("method") == "session/new":
        send({"jsonrpc": "2.0", "id": msg.get("id"), SESSION_REPLY})
        break
"#
    .replace("SESSION_REPLY", session_reply);
    std::fs::write(&script_path, script).unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };

    let check = check_antigravity(&settings).await;
    let _ = std::fs::remove_file(&script_path);
    check
}

#[tokio::test]
async fn test_check_antigravity_acp_handshake() {
    let check = check_fake_antigravity(r#""result": {"sessionId": "sess_1"}"#).await;
    assert!(check.available, "expected ACP check available, got: {:?}", check);
    assert_eq!(check.active_transport, "acp");
    assert_eq!(check.version.as_deref(), Some("0.9.0-mock"));
}

#[tokio::test]
async fn test_check_antigravity_is_unavailable_when_session_needs_auth() {
    let check = check_fake_antigravity(
        r#""error": {"code": -32000, "message": "Authentication required"}"#,
    )
    .await;
    assert!(!check.available);
    assert!(check.detail.contains("authenticate"), "{}", check.detail);
}

#[test]
fn test_parse_acp_models_from_session_result() {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": {
            "sessionId": "sess_1",
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)" },
                    { "modelId": "claude-opus-5-5-high", "name": "Claude Opus 5.5 (High)" },
                    { "modelId": "gemini-4-neon-high", "name": "Duplicate ignored" }
                ]
            }
        }
    });
    let (current, models) = parse_acp_models_from_session_result(&payload, "antigravity");
    assert_eq!(current.as_deref(), Some("gemini-4-neon-high"));
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "gemini-4-neon-high");
    assert_eq!(models[0].name, "Gemini 4 Neon (High)");
    assert!(models[0].is_default);
    assert_eq!(models[1].id, "claude-opus-5-5-high");
    assert!(!models[1].is_default);
}

#[test]
fn test_parse_antigravity_usage_json() {
    let sample = r#"{
            "conversation_id": "",
            "status": "SUCCESS",
            "response": "Quota usage",
            "command": {
                "name": "usage",
                "data": {
                    "description": "Within each group, models share a weekly limit and a 5-hour limit.",
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "description": "Models within this group: Gemini 4 Neon",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "name": "Weekly Limit Remaining",
                                    "description": "4 days, 8 hours",
                                    "window": "weekly",
                                    "remaining_fraction": 0.835,
                                    "reset_time": "2026-12-08T07:55:37Z"
                                },
                                {
                                    "id": "gemini-5h",
                                    "name": "Five Hour Limit Remaining",
                                    "window": "5h",
                                    "remaining_fraction": 1,
                                    "reset_time": "1970-01-01T00:00:00Z"
                                }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-weekly",
                                    "name": "Weekly Limit Remaining",
                                    "window": "weekly",
                                    "remaining_fraction": 0.5,
                                    "reset_time": "2026-12-06T19:25:10Z"
                                }
                            ]
                        }
                    ]
                }
            }
        }"#;

    let parsed = parse_antigravity_usage_json(sample).expect("parse usage json");
    assert!(parsed.available);
    assert!(parsed.error.is_none());
    assert_eq!(parsed.groups.len(), 2);

    let g0 = &parsed.groups[0];
    assert_eq!(g0.name, "Gemini Models");
    assert_eq!(g0.buckets.len(), 2);
    assert_eq!(g0.buckets[0].window, "weekly");
    assert!((g0.buckets[0].remaining_pct - 83.5).abs() < 0.01);
    assert!((g0.buckets[0].used_pct - 16.5).abs() < 0.01);
    assert_eq!(
        g0.buckets[0].reset_time.as_deref(),
        Some("2026-12-08T07:55:37Z")
    );

    assert_eq!(g0.buckets[1].window, "5h");
    assert!((g0.buckets[1].remaining_pct - 100.0).abs() < 0.01);
    assert!((g0.buckets[1].used_pct - 0.0).abs() < 0.01);
    assert!(g0.buckets[1].reset_time.is_none());

    let g1 = &parsed.groups[1];
    assert_eq!(g1.name, "Claude and GPT models");
    assert!((g1.buckets[0].used_pct - 50.0).abs() < 0.01);
}

fn pool_test_guard() -> &'static Mutex<()> {
    static GUARD: OnceLock<Mutex<()>> = OnceLock::new();
    GUARD.get_or_init(|| Mutex::new(()))
}

async fn evict_pool_for_bin(bin: &Path) {
    let evicted = {
        let mut pool = acp_pool().lock().await;
        let mut removed = Vec::new();
        let mut i = 0;
        while i < pool.idle.len() {
            if pool.idle[i].key.bin_path == bin {
                removed.push(pool.idle.swap_remove(i).worker);
            } else {
                i += 1;
            }
        }
        removed
    };
    drop(evicted);
}

fn write_mock_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

fn warm_mock_script(log_path: &Path) -> String {
    format!(
        r#"#!/usr/bin/env python3
import json, os, sys

LOG_PATH = {log_path:?}
PID = os.getpid()
session_counter = 0

def log_event(event):
    event["pid"] = PID
    with open(LOG_PATH, "a") as f:
        f.write(json.dumps(event) + "\n")

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        log_event({{"method": "initialize", "id": req_id}})
        send({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{
                    "_meta": {{"antigravity": {{"systemPrompt": {{"append": True}}}}}}
                }}
            }}
        }})
    elif method == "session/new":
        session_counter += 1
        sid = f"sess-{{PID}}-{{session_counter}}"
        sys_append = (
            msg.get("params", {{}})
            .get("_meta", {{}})
            .get("antigravity", {{}})
            .get("systemPrompt", {{}})
            .get("append")
        )
        log_event({{"method": "session/new", "id": req_id, "sessionId": sid, "sysAppend": sys_append}})
        send({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "sessionId": sid,
                "models": {{
                    "currentModelId": "flash",
                    "availableModels": [
                        {{"modelId": "flash", "name": "Flash"}},
                        {{"modelId": "pro", "name": "Pro"}}
                    ]
                }}
            }}
        }})
    elif method == "session/set_mode":
        log_event({{"method": "session/set_mode", "id": req_id, "modeId": msg.get("params", {{}}).get("modeId")}})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"ok": True}}}})
    elif method == "session/set_model":
        log_event({{"method": "session/set_model", "id": req_id, "modelId": msg.get("params", {{}}).get("modelId")}})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"ok": True}}}})
    elif method == "session/prompt":
        params = msg.get("params", {{}})
        sid = params.get("sessionId")
        items = params.get("prompt", [])
        text = items[0].get("text") if items else ""
        log_event({{"method": "session/prompt", "id": req_id, "sessionId": sid, "text": text}})
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": sid,
                "update": {{
                    "sessionUpdate": "agent_message_chunk",
                    "content": {{"type": "text", "text": f"reply:{{PID}}:{{sid}}:{{text}}"}}
                }}
            }}
        }})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})
"#,
        log_path = log_path.to_string_lossy()
    )
}

fn read_jsonl_events(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

async fn collect_stream(
    system_prompt: &str,
    full_prompt: &str,
    model: Option<&str>,
    working_dir: Option<&str>,
    settings: &AppSettings,
    session_req: Option<&AcpSessionRequest>,
) -> String {
    let (tx, mut rx) = mpsc::channel(32);
    stream_antigravity_acp_with_session(
        system_prompt,
        full_prompt,
        model,
        working_dir,
        &[],
        settings,
        session_req,
        &tx,
    )
    .await
    .expect("stream_antigravity_acp_with_session should succeed");
    drop(tx);
    let mut out = String::new();
    while let Some(item) = rx.recv().await {
        out.push_str(&item.unwrap());
    }
    out
}

#[tokio::test]
async fn test_acp_pool_reuses_warm_process_pid_across_sequential_calls() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-warm-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-agy-warm.py");
    let log_path = dir.join("events.jsonl");
    write_mock_script(&script_path, &warm_mock_script(&log_path));

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        antigravity_permission_mode: "default".to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    let out1 = collect_stream("Sys", "First turn", None, Some(&wd), &settings, None).await;
    let out2 = collect_stream("Sys", "Second turn", None, Some(&wd), &settings, None).await;

    assert!(out1.contains("First turn"));
    assert!(out2.contains("Second turn"));

    let events = read_jsonl_events(&log_path);
    let inits: Vec<&Value> = events
        .iter()
        .filter(|e| e["method"] == "initialize")
        .collect();
    let prompts: Vec<&Value> = events
        .iter()
        .filter(|e| e["method"] == "session/prompt")
        .collect();
    assert_eq!(inits.len(), 1, "expected exactly one initialize across sequential turns");
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[0]["pid"], prompts[1]["pid"],
        "expected same warm process PID to be reused"
    );

    evict_pool_for_bin(&script_path).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_acp_pool_reuses_session_and_sends_only_delta_prompt() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-sess-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-agy-sess.py");
    let log_path = dir.join("events.jsonl");
    write_mock_script(&script_path, &warm_mock_script(&log_path));

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        antigravity_permission_mode: "accept-edits".to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    let key = build_acp_session_key("dm:bot-1", Some("pro"), "You are helpful.", Some(&wd), &settings);

    let req1 = AcpSessionRequest {
        key: key.clone(),
        history_turns: vec![AcpHistoryTurn {
            id: "m1".into(),
            formatted: "Hello bot".into(),
            is_self_assistant: false,
        }],
        delta_suffix: None,
    };
    let out1 = collect_stream(
        "You are helpful.",
        "Hello bot",
        Some("pro"),
        Some(&wd),
        &settings,
        Some(&req1),
    )
    .await;
    assert!(out1.contains("Hello bot"));

    // Follow-up turn appends assistant's own reply + new user turn
    let req2 = AcpSessionRequest {
        key: key.clone(),
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "Hello bot".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "r1".into(),
                formatted: "Assistant: Hi there!".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "What is 2 + 2?".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let out2 = collect_stream(
        "You are helpful.",
        "User: Hello bot\n\nAssistant: Hi there!\n\nUser: What is 2 + 2?",
        Some("pro"),
        Some(&wd),
        &settings,
        Some(&req2),
    )
    .await;
    assert!(out2.contains("What is 2 + 2?"));

    let events = read_jsonl_events(&log_path);
    let inits: Vec<&Value> = events.iter().filter(|e| e["method"] == "initialize").collect();
    let session_news: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/new").collect();
    let set_modes: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/set_mode").collect();
    let set_models: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/set_model").collect();
    let prompts: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/prompt").collect();

    assert_eq!(inits.len(), 1);
    assert_eq!(session_news.len(), 1, "expected session/new to be skipped on follow-up turn");
    assert_eq!(set_modes.len(), 1, "expected session/set_mode to be skipped on follow-up turn");
    assert_eq!(set_models.len(), 1, "expected session/set_model to be skipped on follow-up turn");
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0]["pid"], prompts[1]["pid"]);
    assert_eq!(prompts[0]["sessionId"], prompts[1]["sessionId"]);
    assert_eq!(prompts[0]["text"], "Hello bot");
    assert_eq!(
        prompts[1]["text"], "What is 2 + 2?",
        "expected only delta turn to be sent to reused session"
    );

    evict_pool_for_bin(&script_path).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_acp_pool_invalidates_session_on_prefix_model_or_system_prompt_change() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-inval-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-agy-inval.py");
    let log_path = dir.join("events.jsonl");
    write_mock_script(&script_path, &warm_mock_script(&log_path));

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    // Turn 1: baseline session
    let key1 = build_acp_session_key("dm:bot-x", Some("flash"), "Sys A", Some(&wd), &settings);
    let req1 = AcpSessionRequest {
        key: key1.clone(),
        history_turns: vec![AcpHistoryTurn {
            id: "m1".into(),
            formatted: "Original question".into(),
            is_self_assistant: false,
        }],
        delta_suffix: None,
    };
    collect_stream("Sys A", "Original question", Some("flash"), Some(&wd), &settings, Some(&req1)).await;

    // Turn 2: edited prefix (m1 content changed) -> must invalidate & send full prompt
    let req2 = AcpSessionRequest {
        key: key1.clone(),
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "EDITED question".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Follow up".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let full2 = "User: EDITED question\n\nUser: Follow up";
    collect_stream("Sys A", full2, Some("flash"), Some(&wd), &settings, Some(&req2)).await;

    // Turn 3: model changed (flash -> pro) -> must invalidate & send full prompt
    let key3 = build_acp_session_key("dm:bot-x", Some("pro"), "Sys A", Some(&wd), &settings);
    let req3 = AcpSessionRequest {
        key: key3,
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "EDITED question".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Follow up".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "m3".into(),
                formatted: "Ask pro".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let full3 = "User: EDITED question\n\nUser: Follow up\n\nUser: Ask pro";
    collect_stream("Sys A", full3, Some("pro"), Some(&wd), &settings, Some(&req3)).await;

    // Turn 4: system prompt changed (Sys A -> Sys B) -> must invalidate & send full prompt
    let key4 = build_acp_session_key("dm:bot-x", Some("pro"), "Sys B", Some(&wd), &settings);
    let req4 = AcpSessionRequest {
        key: key4,
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "EDITED question".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Follow up".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "m3".into(),
                formatted: "Ask pro".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "m4".into(),
                formatted: "New sys prompt".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let full4 = "User: EDITED question\n\nUser: Follow up\n\nUser: Ask pro\n\nUser: New sys prompt";
    collect_stream("Sys B", full4, Some("pro"), Some(&wd), &settings, Some(&req4)).await;

    let events = read_jsonl_events(&log_path);
    let inits: Vec<&Value> = events.iter().filter(|e| e["method"] == "initialize").collect();
    let session_news: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/new").collect();
    let prompts: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/prompt").collect();

    assert_eq!(inits.len(), 1, "warm process should still be reused across session invalidations");
    assert_eq!(session_news.len(), 4, "each invalidation should trigger a fresh session/new");
    assert_eq!(prompts.len(), 4);
    assert_ne!(prompts[0]["sessionId"], prompts[1]["sessionId"]);
    assert_ne!(prompts[1]["sessionId"], prompts[2]["sessionId"]);
    assert_ne!(prompts[2]["sessionId"], prompts[3]["sessionId"]);
    assert_eq!(prompts[1]["text"], full2);
    assert_eq!(prompts[2]["text"], full3);
    assert_eq!(prompts[3]["text"], full4);
    assert_eq!(session_news[3]["sysAppend"], "Sys B");

    evict_pool_for_bin(&script_path).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_acp_pool_respawns_crashed_worker_and_retries_with_full_prompt() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-crash-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-agy-crash.py");
    let log_path = dir.join("events.jsonl");

    // Crashes on the 2nd prompt received by the same process BEFORE streaming any chunks.
    // The freshly spawned replacement worker receives prompt #1 (full_prompt) and succeeds.
    let crash_script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys

LOG_PATH = {log_path:?}
PID = os.getpid()
prompt_count = 0

def log_event(event):
    event["pid"] = PID
    with open(LOG_PATH, "a") as f:
        f.write(json.dumps(event) + "\n")

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        log_event({{"method": "initialize"}})
        send({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{
                    "_meta": {{"antigravity": {{"systemPrompt": {{"append": True}}}}}}
                }}
            }}
        }})
    elif method == "session/new":
        sid = f"sess-{{PID}}"
        log_event({{"method": "session/new", "sessionId": sid}})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"sessionId": sid}}}})
    elif method == "session/prompt":
        prompt_count += 1
        params = msg.get("params", {{}})
        sid = params.get("sessionId")
        items = params.get("prompt", [])
        text = items[0].get("text") if items else ""
        log_event({{"method": "session/prompt", "sessionId": sid, "text": text, "attempt": prompt_count}})
        if prompt_count >= 2:
            sys.stderr.write("simulated crash on reused worker\n")
            sys.stderr.flush()
            sys.exit(1)
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": sid,
                "update": {{
                    "sessionUpdate": "agent_message_chunk",
                    "content": {{"type": "text", "text": f"ok:{{PID}}:{{text}}"}}
                }}
            }}
        }})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})
"#,
        log_path = log_path.to_string_lossy()
    );
    write_mock_script(&script_path, &crash_script);

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    let key = build_acp_session_key("dm:bot-crash", None, "Sys", Some(&wd), &settings);
    let req1 = AcpSessionRequest {
        key: key.clone(),
        history_turns: vec![AcpHistoryTurn {
            id: "m1".into(),
            formatted: "Turn 1".into(),
            is_self_assistant: false,
        }],
        delta_suffix: None,
    };
    let out1 = collect_stream("Sys", "Turn 1", None, Some(&wd), &settings, Some(&req1)).await;
    assert!(out1.contains("Turn 1"));

    // Turn 2 hits reused worker (sends delta "Turn 2"), worker crashes before chunks ->
    // pool transparently spawns fresh worker and retries with FULL prompt!
    let req2 = AcpSessionRequest {
        key: key.clone(),
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "Turn 1".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "r1".into(),
                formatted: "Assistant: ok".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Turn 2".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let full_prompt_2 = "User: Turn 1\n\nAssistant: ok\n\nUser: Turn 2";
    let out2 = collect_stream(
        "Sys",
        full_prompt_2,
        None,
        Some(&wd),
        &settings,
        Some(&req2),
    )
    .await;
    assert!(out2.contains(full_prompt_2));

    let events = read_jsonl_events(&log_path);
    let inits: Vec<&Value> = events.iter().filter(|e| e["method"] == "initialize").collect();
    let prompts: Vec<&Value> = events.iter().filter(|e| e["method"] == "session/prompt").collect();
    assert_eq!(inits.len(), 2, "expected fresh worker to spawn after crash");
    assert_ne!(inits[0]["pid"], inits[1]["pid"]);
    assert_eq!(prompts.len(), 3, "turn 1 + crashed delta attempt + fresh full_prompt retry");
    assert_eq!(prompts[1]["text"], "Turn 2");
    assert_eq!(prompts[2]["text"], full_prompt_2);
    assert_eq!(prompts[2]["pid"], inits[1]["pid"]);

    evict_pool_for_bin(&script_path).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_acp_pool_runs_concurrent_turns_in_parallel() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-conc-{}", uuid::Uuid::new_v4()));
    let barrier_dir = dir.join("barrier");
    std::fs::create_dir_all(&barrier_dir).unwrap();
    let script_path = dir.join("mock-agy-conc.py");

    // Each process writes its PID to barrier_dir on session/prompt and waits up to 2s
    // for a second distinct PID to enter concurrently before replying.
    let conc_script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys, time

BARRIER_DIR = {barrier_dir:?}
PID = os.getpid()

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"protocolVersion": 1}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"sessionId": f"sess-{{PID}}"}}}})
    elif method == "session/prompt":
        params = msg.get("params", {{}})
        sid = params.get("sessionId")
        items = params.get("prompt", [])
        text = items[0].get("text") if items else ""
        marker = os.path.join(BARRIER_DIR, f"pid-{{PID}}")
        with open(marker, "w") as f:
            f.write(text)
        saw_peer = False
        deadline = time.monotonic() + 2.0
        while time.monotonic() < deadline:
            if len(os.listdir(BARRIER_DIR)) >= 2:
                saw_peer = True
                break
            time.sleep(0.02)
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": sid,
                "update": {{
                    "sessionUpdate": "agent_message_chunk",
                    "content": {{"type": "text", "text": f"pid={{PID}}|parallel={{saw_peer}}|{{text}}"}}
                }}
            }}
        }})
        send({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})
"#,
        barrier_dir = barrier_dir.to_string_lossy()
    );
    write_mock_script(&script_path, &conc_script);

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    let (out_a, out_b) = tokio::join!(
        collect_stream("Sys", "Task A", None, Some(&wd), &settings, None),
        collect_stream("Sys", "Task B", None, Some(&wd), &settings, None),
    );

    assert!(
        out_a.contains("parallel=True"),
        "Turn A did not overlap concurrently with Turn B: {out_a}"
    );
    assert!(
        out_b.contains("parallel=True"),
        "Turn B did not overlap concurrently with Turn A: {out_b}"
    );
    let pid_a = out_a.split('|').next().unwrap();
    let pid_b = out_b.split('|').next().unwrap();
    assert_ne!(pid_a, pid_b, "concurrent turns must use distinct worker processes");

    evict_pool_for_bin(&script_path).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_acp_pool_keeps_two_idle_workers_and_prunes_expired_ones() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-prune-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-agy-warm.py");
    let log_path = dir.join("events.jsonl");
    write_mock_script(&script_path, &warm_mock_script(&log_path));
    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        antigravity_permission_mode: "default".to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    tokio::join!(
        collect_stream("Sys", "Task A", None, Some(&wd), &settings, None),
        collect_stream("Sys", "Task B", None, Some(&wd), &settings, None),
        collect_stream("Sys", "Task C", None, Some(&wd), &settings, None),
    );
    let pids: Vec<u32> = read_jsonl_events(&log_path)
        .iter()
        .filter(|e| e["method"] == "initialize")
        .map(|e| e["pid"].as_u64().unwrap() as u32)
        .collect();
    assert_eq!(pids.len(), 3);

    {
        let mut pool = acp_pool().lock().await;
        let ours: Vec<_> = pool
            .idle
            .iter_mut()
            .filter(|entry| entry.key.bin_path == script_path)
            .collect();
        assert_eq!(ours.len(), 2);
        for entry in ours {
            entry.worker.last_used = Instant::now().checked_sub(IDLE_ACP_WORKER_TTL).unwrap();
        }
    }
    assert!(prune_idle_acp_workers().await >= 2);
    assert!(acp_pool()
        .lock()
        .await
        .idle
        .iter()
        .all(|entry| entry.key.bin_path != script_path));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        for pid in pids {
            while crate::process_tree::start_time(pid).await.is_some() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    })
    .await
    .expect("expired workers should be killed");
    let _ = std::fs::remove_dir_all(&dir);
}

fn make_test_acp_delta_fixture() -> (CachedAcpSession, AcpSessionRequest) {
    let first_turn = AcpHistoryTurn {
        id: "m1".into(),
        formatted: "Hello".into(),
        is_self_assistant: false,
    };
    let fp = fingerprint_history_turns(std::slice::from_ref(&first_turn));
    let cached = CachedAcpSession {
        session_id: "sess-1".into(),
        last_seen_message_id: "m1".into(),
        prefix_fingerprint: fp,
        last_used: Instant::now(),
        turn_count: 1,
        estimated_tokens: 100,
    };
    let req = AcpSessionRequest {
        key: AcpSessionKey {
            scope: "dm:bot-1".into(),
            model: "pro".into(),
            system_prompt_hash: "h".into(),
            cwd: "/tmp".into(),
            perm_mode: "default".into(),
            agent: String::new(),
            minimal_customizations: false,
        },
        history_turns: vec![
            first_turn,
            AcpHistoryTurn {
                id: "r1".into(),
                formatted: "Assistant: Hi".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Next question".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    (cached, req)
}

#[test]
fn test_acp_session_rotates_on_turn_count_threshold() {
    let (mut cached, req) = make_test_acp_delta_fixture();
    cached.turn_count = ACP_SESSION_MAX_TURNS - 1;
    assert_eq!(
        compute_delta_prompt(&cached, &req).as_deref(),
        Some("Next question"),
        "session below turn limit should reuse via delta prompt"
    );

    cached.turn_count = ACP_SESSION_MAX_TURNS;
    assert_eq!(
        compute_delta_prompt(&cached, &req),
        None,
        "session at turn limit must rotate to a fresh session"
    );
}

#[test]
fn test_acp_session_rotates_on_estimated_tokens_threshold() {
    let (mut cached, req) = make_test_acp_delta_fixture();
    cached.estimated_tokens = ACP_SESSION_MAX_ESTIMATED_TOKENS - 1;
    assert_eq!(
        compute_delta_prompt(&cached, &req).as_deref(),
        Some("Next question"),
        "session below token limit should reuse via delta prompt"
    );

    cached.estimated_tokens = ACP_SESSION_MAX_ESTIMATED_TOKENS;
    assert_eq!(
        compute_delta_prompt(&cached, &req),
        None,
        "session at token limit must rotate to a fresh session"
    );
}

#[tokio::test]
async fn test_evict_acp_sessions_by_scope_prefix() {
    let _guard = pool_test_guard().lock().await;
    let dir = std::env::temp_dir().join(format!("roger-acp-evict-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-agy-evict.py");
    let log_path = dir.join("events.jsonl");
    write_mock_script(&script_path, &warm_mock_script(&log_path));

    let settings = AppSettings {
        antigravity_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();

    // Populate warm worker with multiple DM and thread scopes.
    let scopes = [
        "dm:bot-1",
        "dm:bot-2",
        "thread:t1:bot-a",
        "thread:t1:bot-b",
        "thread:t2:bot-a",
    ];
    for (i, scope) in scopes.iter().enumerate() {
        let key = build_acp_session_key(*scope, Some("pro"), "Sys", Some(&wd), &settings);
        let req = AcpSessionRequest {
            key,
            history_turns: vec![AcpHistoryTurn {
                id: format!("m{i}"),
                formatted: format!("Turn for {scope}"),
                is_self_assistant: false,
            }],
            delta_suffix: None,
        };
        let _ = collect_stream(
            "Sys",
            &format!("Turn for {scope}"),
            Some("pro"),
            Some(&wd),
            &settings,
            Some(&req),
        )
        .await;
    }

    // Exact DM eviction removes only dm:bot-1.
    let evicted_dm = evict_acp_sessions_by_scope_prefix("dm:bot-1").await;
    assert_eq!(evicted_dm, 1);

    // Thread prefix eviction removes both bots in thread t1, leaving t2 and dm:bot-2 intact.
    let evicted_thread = evict_acp_sessions_by_scope_prefix("thread:t1:").await;
    assert_eq!(evicted_thread, 2);

    // Verify remaining scopes in the idle worker.
    {
        let pool = acp_pool().lock().await;
        let remaining_scopes: HashSet<String> = pool
            .idle
            .iter()
            .filter(|entry| entry.key.bin_path == script_path)
            .flat_map(|entry| entry.worker.sessions.keys().map(|k| k.scope.clone()))
            .collect();
        assert!(!remaining_scopes.contains("dm:bot-1"));
        assert!(!remaining_scopes.contains("thread:t1:bot-a"));
        assert!(!remaining_scopes.contains("thread:t1:bot-b"));
        assert!(remaining_scopes.contains("dm:bot-2"));
        assert!(remaining_scopes.contains("thread:t2:bot-a"));
    }

    // Re-evicting already-evicted scopes returns 0.
    assert_eq!(evict_acp_sessions_by_scope_prefix("dm:bot-1").await, 0);
    assert_eq!(evict_acp_sessions_by_scope_prefix("thread:t1:").await, 0);

    evict_pool_for_bin(&script_path).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_acp_agent_and_minimal_customizations_args_and_key_isolation() {
    let base_pool = AcpPoolKey {
        bin_path: PathBuf::from("agy"),
        cwd: PathBuf::from("/tmp"),
        perm_mode: "default".into(),
        skip_permissions: false,
        agent: String::new(),
        minimal_customizations: false,
        sorted_extra_dirs: vec![],
    };
    let base_args: Vec<String> = build_acp_spawn_args(&base_pool)
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(base_args, vec!["acp"]);

    let agent_pool = AcpPoolKey {
        agent: "lean-coder".into(),
        ..base_pool.clone()
    };
    let agent_args: Vec<String> = build_acp_spawn_args(&agent_pool)
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(agent_args, vec!["acp", "--agent", "lean-coder"]);
    assert_ne!(base_pool, agent_pool);

    let minimal_pool = AcpPoolKey {
        minimal_customizations: true,
        ..base_pool.clone()
    };
    let minimal_args: Vec<String> = build_acp_spawn_args(&minimal_pool)
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        minimal_args,
        vec!["acp", "--include-default-customizations=false"]
    );
    assert_ne!(base_pool, minimal_pool);
    assert_ne!(agent_pool, minimal_pool);

    let both_pool = AcpPoolKey {
        agent: "lean-coder".into(),
        minimal_customizations: true,
        ..base_pool.clone()
    };
    let both_args: Vec<String> = build_acp_spawn_args(&both_pool)
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        both_args,
        vec![
            "acp",
            "--agent",
            "lean-coder",
            "--include-default-customizations=false",
        ]
    );

    // Session keys must also isolate when agent or minimal_customizations change.
    let mut s_default = AppSettings::default();
    let k_default = build_acp_session_key("dm:bot-1", Some("pro"), "Sys", Some("/tmp"), &s_default);

    s_default.antigravity_agent = "  lean-coder  ".into();
    let k_agent = build_acp_session_key("dm:bot-1", Some("pro"), "Sys", Some("/tmp"), &s_default);
    assert_ne!(k_default, k_agent);
    assert_eq!(k_agent.agent, "lean-coder");

    s_default.antigravity_minimal_customizations = true;
    let k_both = build_acp_session_key("dm:bot-1", Some("pro"), "Sys", Some("/tmp"), &s_default);
    assert_ne!(k_agent, k_both);
    assert!(k_both.minimal_customizations);
}

#[test]
fn test_build_claude_code_args_with_resume_modes() {
    let settings = AppSettings::default();

    // Stateless mode emits --no-session-persistence and never --resume
    let stateless = build_claude_code_args_with_resume(
        "Be brief",
        Some("sonnet"),
        &[],
        &settings,
        Some("sess-ignored"),
        true,
    );
    assert!(stateless.iter().any(|a| a == "--no-session-persistence"));
    assert!(!stateless.iter().any(|a| a == "--resume"));

    // Persistent fresh session omits --no-session-persistence and --resume
    let persistent_fresh = build_claude_code_args_with_resume(
        "Be brief",
        Some("sonnet"),
        &[],
        &settings,
        None,
        false,
    );
    assert!(!persistent_fresh.iter().any(|a| a == "--no-session-persistence"));
    assert!(!persistent_fresh.iter().any(|a| a == "--resume"));

    // Persistent resumed session omits --no-session-persistence and emits --resume <sid>
    let resumed = build_claude_code_args_with_resume(
        "Be brief",
        Some("sonnet"),
        &[],
        &settings,
        Some("  sess-abc-123  "),
        false,
    );
    assert!(!resumed.iter().any(|a| a == "--no-session-persistence"));
    assert!(resumed.windows(2).any(|w| w == ["--resume", "sess-abc-123"]));

    // Blank resume id is treated as fresh persistent session
    let blank_resume = build_claude_code_args_with_resume(
        "Be brief",
        Some("sonnet"),
        &[],
        &settings,
        Some("   "),
        false,
    );
    assert!(!blank_resume.iter().any(|a| a == "--no-session-persistence"));
    assert!(!blank_resume.iter().any(|a| a == "--resume"));
}

#[test]
fn test_extract_claude_session_id() {
    assert_eq!(
        extract_claude_session_id(&json!({"type": "result", "session_id": "sess-42"})),
        Some("sess-42".to_string())
    );
    assert_eq!(
        extract_claude_session_id(&json!({"type": "system", "session_id": "  sess-trim  "})),
        Some("sess-trim".to_string())
    );
    assert_eq!(
        extract_claude_session_id(&json!({"type": "result", "session_id": "   "})),
        None
    );
    assert_eq!(
        extract_claude_session_id(&json!({"type": "result"})),
        None
    );
}

#[test]
fn test_claude_session_rotates_on_turn_and_token_thresholds() {
    let first_turn = AcpHistoryTurn {
        id: "c1".into(),
        formatted: "Hello Claude".into(),
        is_self_assistant: false,
    };
    let fp = fingerprint_history_turns(std::slice::from_ref(&first_turn));
    let mut cached = CachedClaudeSession {
        session_id: "claude-sess-1".into(),
        last_seen_message_id: "c1".into(),
        prefix_fingerprint: fp,
        model: "sonnet".into(),
        system_prompt_hash: hash_acp_text("Sys"),
        cwd: "/tmp".into(),
        minimal_mode: false,
        permission_mode: "default".into(),
        turn_count: CLAUDE_SESSION_MAX_TURNS - 1,
        live_tokens: CLAUDE_SESSION_MAX_TOKENS - 1,
    };
    let req = ClaudeSessionRequest {
        scope: "dm:claude-rot".into(),
        history_turns: vec![
            first_turn,
            AcpHistoryTurn {
                id: "r1".into(),
                formatted: "Assistant: Hi".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "c2".into(),
                formatted: "Next question".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };

    assert_eq!(
        compute_claude_delta_prompt(&cached, &req).as_deref(),
        Some("Next question")
    );

    cached.turn_count = CLAUDE_SESSION_MAX_TURNS;
    assert_eq!(compute_claude_delta_prompt(&cached, &req), None);

    cached.turn_count = 1;
    cached.live_tokens = CLAUDE_SESSION_MAX_TOKENS;
    assert_eq!(compute_claude_delta_prompt(&cached, &req), None);
}

#[tokio::test]
async fn test_claude_session_resume_retry_telemetry_and_eviction() {
    let dir = std::env::temp_dir().join(format!(
        "roger-claude-sess-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock-claude-sess.py");
    let log_path = dir.join("claude-events.jsonl");
    let fail_flag_path = dir.join("fail-next-resume");

    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys

LOG_PATH = {log_path:?}
FAIL_FLAG = {fail_flag:?}
prompt = sys.stdin.read()
args = sys.argv[1:]
resume_sid = None
if "--resume" in args:
    idx = args.index("--resume")
    if idx + 1 < len(args):
        resume_sid = args[idx + 1]
no_persist = "--no-session-persistence" in args

with open(LOG_PATH, "a") as f:
    f.write(json.dumps({{
        "resume": resume_sid,
        "no_persist": no_persist,
        "prompt": prompt,
    }}) + "\n")

if resume_sid and os.path.exists(FAIL_FLAG):
    os.remove(FAIL_FLAG)
    sys.stderr.write("session expired\n")
    sys.exit(1)

sid = resume_sid if resume_sid else f"csess-{{os.getpid()}}"
tokens = 2400 if resume_sid else 1200
print(json.dumps({{"type": "system", "session_id": sid}}), flush=True)
print(json.dumps({{
    "type": "stream_event",
    "event": {{"type": "content_block_delta", "delta": {{"type": "text_delta", "text": f"reply:{{sid}}:{{prompt}}"}}}}
}}), flush=True)
print(json.dumps({{
    "type": "result",
    "is_error": False,
    "session_id": sid,
    "usage": {{"input_tokens": tokens, "cache_read_input_tokens": 300}}
}}), flush=True)
"#,
        log_path = log_path.to_string_lossy(),
        fail_flag = fail_flag_path.to_string_lossy(),
    );
    write_mock_script(&script_path, &script);

    let settings = AppSettings {
        claude_cli_path: script_path.to_string_lossy().to_string(),
        ..Default::default()
    };
    let wd = dir.to_string_lossy().to_string();
    let scope = format!("dm:claude-test-{}", uuid::Uuid::new_v4());

    // Turn 1: fresh persistent session
    let req1 = ClaudeSessionRequest {
        scope: scope.clone(),
        history_turns: vec![AcpHistoryTurn {
            id: "m1".into(),
            formatted: "Hello".into(),
            is_self_assistant: false,
        }],
        delta_suffix: None,
    };
    let (tx1, mut rx1) = mpsc::channel(16);
    stream_claude_code_with_session(
        "Sys",
        "Hello",
        Some("sonnet"),
        Some(&wd),
        &[],
        &settings,
        Some(&req1),
        &tx1,
    )
    .await
    .unwrap();
    drop(tx1);
    let mut out1 = String::new();
    while let Some(item) = rx1.recv().await {
        out1.push_str(&item.unwrap());
    }
    assert!(out1.contains("Hello"));

    let usage1 = get_scope_context_usage(&scope).await;
    assert_eq!(usage1.active_tokens, 1500);
    assert_eq!(usage1.source, "claude_live");
    assert_eq!(usage1.turns, 1);

    // Turn 2: cache hit -> --resume with delta prompt only
    let req2 = ClaudeSessionRequest {
        scope: scope.clone(),
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "Hello".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "r1".into(),
                formatted: "Assistant: Hi".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Follow up".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let (tx2, mut rx2) = mpsc::channel(16);
    stream_claude_code_with_session(
        "Sys",
        "User: Hello\n\nAssistant: Hi\n\nUser: Follow up",
        Some("sonnet"),
        Some(&wd),
        &[],
        &settings,
        Some(&req2),
        &tx2,
    )
    .await
    .unwrap();
    drop(tx2);
    let mut out2 = String::new();
    while let Some(item) = rx2.recv().await {
        out2.push_str(&item.unwrap());
    }
    assert!(out2.contains("Follow up"));

    let usage2 = get_scope_context_usage(&scope).await;
    assert_eq!(usage2.active_tokens, 2700);
    assert_eq!(usage2.source, "claude_live");
    assert_eq!(usage2.turns, 2);

    // Turn 3: resumed call fails with zero emitted chunks -> evicts & retries fresh with full_prompt
    std::fs::write(&fail_flag_path, "1").unwrap();
    let req3 = ClaudeSessionRequest {
        scope: scope.clone(),
        history_turns: vec![
            AcpHistoryTurn {
                id: "m1".into(),
                formatted: "Hello".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "r1".into(),
                formatted: "Assistant: Hi".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "m2".into(),
                formatted: "Follow up".into(),
                is_self_assistant: false,
            },
            AcpHistoryTurn {
                id: "r2".into(),
                formatted: "Assistant: Sure".into(),
                is_self_assistant: true,
            },
            AcpHistoryTurn {
                id: "m3".into(),
                formatted: "Third turn".into(),
                is_self_assistant: false,
            },
        ],
        delta_suffix: None,
    };
    let full3 = "User: Hello\n\nUser: Follow up\n\nUser: Third turn";
    let (tx3, mut rx3) = mpsc::channel(16);
    stream_claude_code_with_session(
        "Sys",
        full3,
        Some("sonnet"),
        Some(&wd),
        &[],
        &settings,
        Some(&req3),
        &tx3,
    )
    .await
    .unwrap();
    drop(tx3);
    let mut out3 = String::new();
    while let Some(item) = rx3.recv().await {
        out3.push_str(&item.unwrap());
    }
    assert!(out3.contains(full3));

    let events = read_jsonl_events(&log_path);
    assert_eq!(events.len(), 4, "turn1 + turn2 resume + turn3 failed resume + turn3 fresh retry");
    assert_eq!(events[0]["no_persist"], false);
    assert!(events[0]["resume"].is_null());
    assert_eq!(events[0]["prompt"], "Hello");
    assert!(events[1]["resume"].as_str().unwrap().starts_with("csess-"));
    assert_eq!(events[1]["prompt"], "Follow up");
    assert_eq!(events[2]["resume"], events[1]["resume"]);
    assert_eq!(events[2]["prompt"], "Third turn");
    assert!(events[3]["resume"].is_null());
    assert_eq!(events[3]["prompt"], full3);

    // Eviction clears both CLAUDE_SESSIONS and LIVE_SCOPE_USAGE
    let evicted = evict_acp_sessions_by_scope_prefix(&scope).await;
    assert_eq!(evicted, 1);
    let usage_after = get_scope_context_usage(&scope).await;
    assert_eq!(usage_after.active_tokens, 0);
    assert_eq!(usage_after.source, "none");
    assert_eq!(usage_after.turns, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_scope_context_usage_prefix_max_and_eviction() {
    let prefix = format!("thread:usage-{}:", uuid::Uuid::new_v4());
    let bot_a = format!("{prefix}bot-a");
    let bot_b = format!("{prefix}bot-b");

    let empty = get_scope_context_usage(&prefix).await;
    assert_eq!(empty.active_tokens, 0);
    assert_eq!(empty.source, "none");
    assert_eq!(empty.turns, 0);

    record_live_scope_usage(&bot_a, 1800, "acp_estimated", 2).await;
    record_live_scope_usage(&bot_b, 9200, "claude_live", 4).await;

    let best = get_scope_context_usage(&prefix).await;
    assert_eq!(best.active_tokens, 9200);
    assert_eq!(best.source, "claude_live");
    assert_eq!(best.turns, 4);

    let exact_a = get_scope_context_usage(&bot_a).await;
    assert_eq!(exact_a.active_tokens, 1800);
    assert_eq!(exact_a.source, "acp_estimated");
    assert_eq!(exact_a.turns, 2);

    let _ = evict_acp_sessions_by_scope_prefix(&prefix).await;
    let cleared = get_scope_context_usage(&prefix).await;
    assert_eq!(cleared.active_tokens, 0);
    assert_eq!(cleared.source, "none");
    assert_eq!(cleared.turns, 0);
}

#[test]
fn test_match_acp_available_model_neon_hydrogen_and_legacy_aliases() {
    let resp = json!({
        "result": {
            "models": {
                "currentModelId": "other-default",
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-4-hydrogen", "name": "Gemini 4 Hydrogen" }
                ]
            }
        }
    });
    assert_eq!(
        match_acp_available_model(&resp, "neon").as_deref(),
        Some("gemini-4-neon-high")
    );
    assert_eq!(
        match_acp_available_model(&resp, "hydrogen").as_deref(),
        Some("gemini-4-hydrogen")
    );
    assert_eq!(
        match_acp_available_model(&resp, "pro").as_deref(),
        Some("gemini-4-neon-high")
    );
    assert_eq!(
        match_acp_available_model(&resp, "flash").as_deref(),
        Some("gemini-4-hydrogen")
    );
    assert_eq!(
        match_acp_available_model(&resp, "flash_lite").as_deref(),
        Some("gemini-4-hydrogen")
    );

    let helium_resp = json!({
        "result": {
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-4-helium-high", "name": "Gemini 4 Helium (High)" },
                    { "modelId": "gemini-4-helium-low", "name": "Gemini 4 Helium (Low)" }
                ]
            }
        }
    });
    assert_eq!(
        match_acp_available_model(&helium_resp, "helium-low").as_deref(),
        Some("gemini-4-helium-low")
    );
    assert_eq!(
        match_acp_available_model(&helium_resp, "flash").as_deref(),
        Some("gemini-4-helium-low")
    );

    let helium_high_only = json!({
        "result": {
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-4-helium-high", "name": "Gemini 4 Helium (High)" }
                ]
            }
        }
    });
    assert_eq!(
        match_acp_available_model(&helium_high_only, "helium-low").as_deref(),
        Some("gemini-4-helium-high")
    );
}

#[test]
fn test_parse_acp_modes_from_session_result_and_claude_defaults() {
    let resp = json!({
        "result": {
            "modes": {
                "currentModeId": "default",
                "availableModes": [
                    { "id": "default", "name": "Default", "description": "Ask first." },
                    { "id": "accept-edits", "name": "Accept edits", "description": "Auto edits." },
                    { "id": "auto", "name": "Auto", "description": "Auto safe." },
                    { "id": "auto", "name": "Duplicate ignored", "description": "dup" },
                    { "id": "plan", "name": "Plan", "description": "Plan first." }
                ]
            }
        }
    });
    let modes = parse_acp_modes_from_session_result(&resp);
    let ids: Vec<&str> = modes.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["default", "accept-edits", "auto", "plan", "bypass"]);
    assert_eq!(modes.last().unwrap().name, "Turbo");

    let fallback = parse_acp_modes_from_session_result(&json!({ "result": {} }));
    assert_eq!(fallback.len(), 5);
    assert_eq!(fallback.last().unwrap().id, "bypass");

    let claude = list_claude_code_models(&AppSettings::default());
    let claude_ids: Vec<&str> = claude
        .permission_modes
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(
        claude_ids,
        vec![
            "default",
            "acceptEdits",
            "auto",
            "plan",
            "dontAsk",
            "bypassPermissions"
        ]
    );
}

#[test]
fn test_split_claude_model_and_effort_and_static_models_order() {
    assert_eq!(
        split_claude_model_and_effort("fable-xhigh"),
        ("fable".to_string(), Some("xhigh".to_string()))
    );
    assert_eq!(
        split_claude_model_and_effort("opus-max"),
        ("opus".to_string(), Some("max".to_string()))
    );
    assert_eq!(
        split_claude_model_and_effort("sonnet"),
        ("sonnet".to_string(), None)
    );
    assert_eq!(
        split_claude_model_and_effort("opus-orchestrator-high"),
        ("opus".to_string(), Some("high".to_string()))
    );
    assert!(is_frontier_claude_model(Some("fable-high")));
    assert!(is_frontier_claude_model(Some("opus-xhigh")));

    let group = list_claude_code_models(&AppSettings::default());
    let ids: Vec<&str> = group.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids[0], "fable-low");
    assert_eq!(ids[4], "fable-max");
    assert_eq!(ids[5], "opus-low");
    assert_eq!(ids[10], "sonnet-low");
    assert_eq!(ids[15], "haiku-low");
    assert_eq!(ids.len(), 20);
}

#[test]
fn test_parse_claude_acp_models_from_session_result() {
    let resp = json!({
        "result": {
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "opus",
                    "options": [
                        { "value": "default", "name": "Default (recommended)" },
                        {
                            "value": "opus",
                            "name": "Opus 5.6",
                            "_meta": { "jetbrains": { "air": { "reasoningEfforts": { "values": ["low", "medium", "high", "xhigh", "max"], "recommended": "medium" } } } }
                        },
                        {
                            "value": "fable",
                            "name": "Fable 5.2",
                            "_meta": { "jetbrains": { "air": { "reasoningEfforts": { "values": ["low", "medium", "high", "xhigh", "max"], "recommended": "medium" } } } }
                        },
                        {
                            "value": "sonnet",
                            "name": "Sonnet 5.6",
                            "_meta": { "jetbrains": { "air": { "reasoningEfforts": { "values": ["low", "medium", "high", "xhigh", "max"], "recommended": "medium" } } } }
                        },
                        {
                            "value": "haiku",
                            "name": "Haiku 5.5",
                            "_meta": { "jetbrains": { "air": { "reasoningEfforts": { "values": ["low", "medium", "high"], "recommended": "medium" } } } }
                        }
                    ]
                }
            ]
        }
    });

    // Default settings (`claude_model: "sonnet-high"`) select Sonnet 5.6 (High)
    let (current, models, _) =
        parse_claude_acp_models_from_session_result(&resp, &AppSettings::default()).unwrap();
    assert_eq!(current.as_deref(), Some("sonnet-high"));
    assert_eq!(models[0].id, "fable-low");
    assert_eq!(models[0].name, "Claude Fable 5.2 (Low)");
    assert_eq!(models[5].id, "opus-low");
    assert_eq!(models[5].name, "Claude Opus 5.6 (Low)");
    assert_eq!(models[10].id, "sonnet-low");
    assert_eq!(models[10].name, "Claude Sonnet 5.6 (Low)");
    assert_eq!(models[15].id, "haiku-low");
    assert_eq!(models.len(), 18);

    // Empty `claude_model` falls back to ACP session currentValue (`opus-medium`)
    let empty_settings = AppSettings {
        claude_model: String::new(),
        ..Default::default()
    };
    let (empty_current, _, _) =
        parse_claude_acp_models_from_session_result(&resp, &empty_settings).unwrap();
    assert_eq!(empty_current.as_deref(), Some("opus-medium"));

    // Explicit versioned ID maps to its alias tier cleanly
    let versioned_settings = AppSettings {
        claude_model: "claude-opus-5-6-high".to_string(),
        ..Default::default()
    };
    let (versioned_current, _, _) =
        parse_claude_acp_models_from_session_result(&resp, &versioned_settings).unwrap();
    assert_eq!(versioned_current.as_deref(), Some("opus-high"));

    let custom_settings = AppSettings {
        claude_model: "sonnet".to_string(),
        ..Default::default()
    };
    let (custom_current, _, _) =
        parse_claude_acp_models_from_session_result(&resp, &custom_settings).unwrap();
    assert_eq!(custom_current.as_deref(), Some("sonnet-medium"));
}

#[test]
fn test_resolve_claude_code_executable_env_skips_windows_batch_shims() {
    let mut s = AppSettings::default();
    let dir = std::env::temp_dir().join(format!("roger-claude-shim-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let cmd_shim = dir.join("claude.cmd");
    let bat_shim = dir.join("claude.BAT");
    let native_bin = dir.join("claude");
    std::fs::write(&cmd_shim, "@echo off\n").unwrap();
    std::fs::write(&bat_shim, "@echo off\n").unwrap();
    std::fs::write(&native_bin, "#!/bin/sh\n").unwrap();

    s.claude_cli_path = cmd_shim.to_string_lossy().to_string();
    let resolved_cmd = super::cli::resolve_claude_code_executable_env(&s);
    assert!(
        resolved_cmd.as_deref() != Some(cmd_shim.as_path()),
        "should skip .cmd shim"
    );

    s.claude_cli_path = bat_shim.to_string_lossy().to_string();
    let resolved_bat = super::cli::resolve_claude_code_executable_env(&s);
    assert!(
        resolved_bat.as_deref() != Some(bat_shim.as_path()),
        "should skip .bat shim"
    );

    s.claude_cli_path = native_bin.to_string_lossy().to_string();
    assert_eq!(
        super::cli::resolve_claude_code_executable_env(&s).as_deref(),
        Some(native_bin.as_path())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_parse_claude_acp_quota_pools_and_rate_limit_info() {
    let future = (Utc::now() + chrono::Duration::hours(4)).to_rfc3339();
    let future_week = (Utc::now() + chrono::Duration::days(5)).to_rfc3339();
    let quota_resp = json!({
        "result": {
            "pools": [
                {
                    "poolId": "plan",
                    "label": "Plan usage",
                    "state": "available",
                    "meters": [
                        {
                            "meterId": "five_hour",
                            "label": "5-hour limit",
                            "usedPercent": 12.0,
                            "window": "PT5H",
                            "resetsAt": future,
                            "status": "ok"
                        },
                        {
                            "meterId": "seven_day",
                            "label": "Weekly limit",
                            "usedPercent": 25.0,
                            "window": "P7D",
                            "resetsAt": future_week,
                            "status": "ok"
                        }
                    ]
                },
                {
                    "poolId": "extra_usage",
                    "label": "Extra usage",
                    "state": "available",
                    "meters": [
                        { "meterId": "monthly_cap", "label": "Monthly spend limit", "status": "ok" }
                    ]
                }
            ]
        }
    });

    let parsed = parse_claude_acp_quota_pools(&quota_resp).unwrap();
    assert!(parsed.available);
    assert_eq!(parsed.groups.len(), 1);
    assert_eq!(parsed.groups[0].name, "Claude");
    assert_eq!(parsed.groups[0].buckets.len(), 2);
    assert_eq!(parsed.groups[0].buckets[0].id, "claude-5h");
    assert_eq!(parsed.groups[0].buckets[0].used_pct, 12.0);
    assert_eq!(parsed.groups[0].buckets[1].id, "claude-weekly");
    assert_eq!(parsed.groups[0].buckets[1].used_pct, 25.0);

    let future_ts = (Utc::now() + chrono::Duration::hours(3)).timestamp();
    let rl_info = json!({
        "status": "allowed",
        "rateLimitType": "five_hour",
        "resetsAt": future_ts,
        "unifiedWindows": {
            "five_hour": { "utilization": 0.18, "resetsAt": future_ts, "status": "allowed" },
            "seven_day": { "utilization": 0.42, "resetsAt": future_ts + 86400, "status": "allowed" }
        }
    });
    let from_rl = parse_claude_rate_limit_info(&rl_info).unwrap();
    assert_eq!(from_rl.groups[0].buckets.len(), 2);
    assert_eq!(from_rl.groups[0].buckets[0].id, "claude-weekly");
    assert!((from_rl.groups[0].buckets[0].used_pct - 42.0).abs() < 0.01);
    assert_eq!(from_rl.groups[0].buckets[1].id, "claude-5h");
    assert!((from_rl.groups[0].buckets[1].used_pct - 18.0).abs() < 0.01);
}
