use super::antigravity::{
    compute_delta_from_history, fingerprint_history_turns, resolve_acp_working_dir, AcpHistoryTurn,
    ACP_IDLE_TIMEOUT_SECS,
};
use super::cli::{
    claude_command, default_claude_permission_modes, resolve_claude_acp_command,
    resolve_claude_cli, run_version_check, validate_explicit_working_dir,
};
use super::usage::{parse_claude_rate_limit_info, record_claude_usage};
use crate::build_team::lead_model;
use crate::provider_limits;
use roger_backend_models::worker_types::AgentProblemKind;
use roger_backend_models::models::{
    AppSettings, IntegrationCheck, ProviderModelOption, ProviderModelsGroup,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, Mutex};

// ============================================================================
// Claude Code Integration (headless `claude -p`, billed to the signed-in Claude subscription)
// ============================================================================

pub(super) const CLAUDE_MODEL_ALIASES: [(&str, &str); 4] = [
    ("fable", "Claude Fable 5.2"),
    ("opus", "Claude Opus 5.6"),
    ("sonnet", "Claude Sonnet 5.6"),
    ("haiku", "Claude Haiku 5.5"),
];

pub(super) const CLAUDE_DEFAULT_EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub fn split_claude_model_and_effort(raw: &str) -> (String, Option<String>) {
    split_model_suffix(&lead_model(raw))
}

fn split_model_suffix(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    let without_prefix = trimmed.strip_prefix("claude:").unwrap_or(trimmed).trim();
    for suffix in ["-minimal", "-low", "-medium", "-high", "-xhigh", "-max"] {
        if without_prefix.len() > suffix.len()
            && without_prefix[without_prefix.len() - suffix.len()..]
                .eq_ignore_ascii_case(suffix)
        {
            let base = without_prefix[..without_prefix.len() - suffix.len()].trim();
            if !base.is_empty() {
                let eff = suffix.trim_start_matches('-').to_string();
                return (base.to_string(), Some(eff));
            }
        }
    }
    (without_prefix.to_string(), None)
}

pub(super) fn format_effort_display_name(eff: &str) -> &'static str {
    match eff.trim().to_ascii_lowercase().as_str() {
        "minimal" | "min" => "Minimal",
        "low" => "Low",
        "medium" | "med" => "Medium",
        "high" => "High",
        "xhigh" | "extrahigh" => "Extra High",
        "max" | "maximum" => "Maximum",
        _ => "Medium",
    }
}

pub(super) fn normalize_claude_display_name(raw_name: &str, alias: &str) -> String {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return match alias {
            "fable" => "Claude Fable 5.2".to_string(),
            "opus" => "Claude Opus 5.6".to_string(),
            "sonnet" => "Claude Sonnet 5.6".to_string(),
            "haiku" => "Claude Haiku 5.5".to_string(),
            other => other.to_string(),
        };
    }
    if trimmed.to_ascii_lowercase().starts_with("claude ") {
        trimmed.to_string()
    } else {
        format!("Claude {trimmed}")
    }
}


pub async fn claude_auth_status(bin: &Path) -> Result<Value, String> {
    let mut cmd = claude_command(bin);
    cmd.args(["auth", "status"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(8), cmd.output())
        .await
        .map_err(|_| "Timed out after 8s running `claude auth status`".to_string())?
        .map_err(|e| format!("Failed to run `claude auth status`: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str::<Value>(stdout.trim()).map_err(|_| {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.is_empty() {
            format!("Unexpected `claude auth status` output: {}", stdout.trim())
        } else {
            stderr
        }
    })
}

pub async fn check_claude_code(settings: &AppSettings) -> IntegrationCheck {
    let unavailable = |problem: AgentProblemKind, detail: String, binary_path: Option<String>| IntegrationCheck {
        id: "claude_code".to_string(),
        name: "Claude Code".to_string(),
        available: false,
        active_transport: "none".to_string(),
        version: None,
        detail,
        binary_path,
        problem: Some(problem),
    };

    let Some(bin) = resolve_claude_cli(settings) else {
        return unavailable(
            AgentProblemKind::NotInstalled,
            "Claude Code CLI (`claude`) not found. Install it and run `claude auth login` to use your Claude subscription.".to_string(),
            None,
        );
    };
    let bin_str = bin.to_string_lossy().to_string();

    let version = match run_version_check(&bin).await {
        Ok(v) => v,
        Err(e) => {
            return unavailable(
                AgentProblemKind::FailedToRun,
                format!("Found `claude` at {} but it failed to run: {e}", bin.display()),
                Some(bin_str),
            )
        }
    };

    if resolve_claude_acp_command().is_none() {
        return unavailable(
            AgentProblemKind::NodeMissing,
            "Claude Code needs Node.js to run: neither `npx` nor `bunx` was found.".to_string(),
            Some(bin_str),
        );
    }

    let status = match claude_auth_status(&bin).await {
        Ok(s) => s,
        Err(e) => return unavailable(AgentProblemKind::FailedToRun, e, Some(bin_str)),
    };
    if !status.get("loggedIn").and_then(Value::as_bool).unwrap_or(false) {
        return unavailable(
            AgentProblemKind::SignedOut,
            "Claude Code is not signed in. Run `claude auth login` with your Claude subscription account.".to_string(),
            Some(bin_str),
        );
    }

    let auth_method = status
        .get("authMethod")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let detail = if auth_method.contains("oauth") {
        "Signed in with your Claude subscription (claude -p)".to_string()
    } else {
        format!("Signed in via {auth_method} — usage may not bill to your Claude subscription")
    };

    IntegrationCheck {
        id: "claude_code".to_string(),
        name: "Claude Code".to_string(),
        available: true,
        active_transport: "cli".to_string(),
        version: Some(version),
        detail,
        binary_path: Some(bin_str),
        problem: None,
    }
}


pub fn list_claude_code_models(settings: &AppSettings) -> ProviderModelsGroup {
    let configured = settings.claude_model.trim();
    let (configured_base, configured_effort) = if configured.is_empty() {
        (String::new(), None)
    } else {
        split_claude_model_and_effort(configured)
    };
    let target_default_base = if configured_base.is_empty() {
        "sonnet"
    } else {
        configured_base.as_str()
    };
    let target_default_effort = configured_effort.as_deref().unwrap_or("high");

    let mut models: Vec<ProviderModelOption> = Vec::new();
    for (alias, base_name) in CLAUDE_MODEL_ALIASES {
        for eff in CLAUDE_DEFAULT_EFFORT_LEVELS {
            let id = format!("{alias}-{eff}");
            let is_default = target_default_base.eq_ignore_ascii_case(alias)
                && target_default_effort.eq_ignore_ascii_case(eff);
            models.push(ProviderModelOption {
                id,
                name: format!("{base_name} ({})", format_effort_display_name(eff)),
                provider: "claude_code".to_string(),
                is_default,
            });
        }
    }
    if !configured.is_empty() && !models.iter().any(|m| m.is_default) {
        models.push(ProviderModelOption {
            id: configured.to_string(),
            name: configured.to_string(),
            provider: "claude_code".to_string(),
            is_default: true,
        });
    }
    let current_model_id = models
        .iter()
        .find(|m| m.is_default)
        .map(|m| m.id.clone())
        .or_else(|| (!configured.is_empty()).then(|| configured.to_string()));
    ProviderModelsGroup {
        provider: "claude_code".to_string(),
        available: resolve_claude_cli(settings).is_some(),
        source: "static".to_string(),
        current_model_id,
        models,
        permission_modes: default_claude_permission_modes(),
        error: None,
    }
}

const CLAUDE_MINIMAL_SYSTEM_PROMPT: &str = "\
You are a direct, shell-first coding agent working inside the current workspace with only the Bash tool. \
Decide for yourself how to inspect files, search code, make edits, run builds or tests, and verify your work using standard shell commands. \
Keep tool calls focused and efficient: read only what you need, prefer clean atomic edits, and verify changes before reporting results. \
Be concise, accurate, and grounded in actual command output. Never claim a file, command, or test succeeded without checking it.";

pub fn is_frontier_claude_model(model: Option<&str>) -> bool {
    let Some(raw) = model else {
        return false;
    };
    let (base, _) = split_claude_model_and_effort(raw);
    let normalized = base.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    normalized.contains("opus") || normalized.contains("fable")
}

const CLAUDE_AUTOCOMPACT_TOKENS: &str = "160000";
pub(super) const CLAUDE_SESSION_MAX_TURNS: u32 = 20;
pub(super) const CLAUDE_SESSION_MAX_TOKENS: usize = 160_000;

#[derive(Debug, Clone)]
pub struct ClaudeSessionRequest {
    pub scope: String,
    pub history_turns: Vec<AcpHistoryTurn>,
    pub delta_suffix: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct CachedClaudeSession {
    pub(super) session_id: String,
    pub(super) last_seen_message_id: String,
    pub(super) prefix_fingerprint: String,
    pub(super) model: String,
    pub(super) system_prompt_hash: String,
    pub(super) cwd: String,
    pub(super) minimal_mode: bool,
    pub(super) permission_mode: String,
    pub(super) turn_count: u32,
    pub(super) live_tokens: usize,
}

static CLAUDE_SESSIONS: OnceLock<Mutex<HashMap<String, CachedClaudeSession>>> = OnceLock::new();

pub(super) fn claude_sessions() -> &'static Mutex<HashMap<String, CachedClaudeSession>> {
    CLAUDE_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ScopeContextUsage {
    pub active_tokens: usize,
    pub source: String,
    pub turns: u32,
}

static LIVE_SCOPE_USAGE: OnceLock<Mutex<HashMap<String, ScopeContextUsage>>> = OnceLock::new();

pub(super) fn live_scope_usage() -> &'static Mutex<HashMap<String, ScopeContextUsage>> {
    LIVE_SCOPE_USAGE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) async fn record_live_scope_usage(scope: &str, active_tokens: usize, source: &str, turns: u32) {
    let mut map = live_scope_usage().lock().await;
    map.insert(
        scope.to_string(),
        ScopeContextUsage {
            active_tokens,
            source: source.to_string(),
            turns,
        },
    );
}

pub async fn get_scope_context_usage(prefix: &str) -> ScopeContextUsage {
    let map = live_scope_usage().lock().await;
    map.iter()
        .filter(|(k, _)| k.as_str() == prefix || k.starts_with(prefix))
        .max_by_key(|(_, v)| v.active_tokens)
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| ScopeContextUsage {
            active_tokens: 0,
            source: "none".to_string(),
            turns: 0,
        })
}

pub fn extract_claude_session_id(v: &Value) -> Option<String> {
    v.get("session_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn build_claude_code_args_with_resume(
    system_prompt: &str,
    model: Option<&str>,
    extra_dirs: &[String],
    settings: &AppSettings,
    resume_session_id: Option<&str>,
    stateless: bool,
) -> Vec<String> {
    let mut args: Vec<String> = vec!["-p".to_string()];
    if stateless {
        args.push("--no-session-persistence".to_string());
    } else if let Some(sid) = resume_session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--resume".to_string());
        args.push(sid.to_string());
    }
    args.extend(
        [
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--autocompact",
            CLAUDE_AUTOCOMPACT_TOKENS,
        ]
        .iter()
        .map(|s| s.to_string()),
    );

    let (wire_model, parsed_effort) = match model.map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) => {
            let (base, eff) = split_claude_model_and_effort(m);
            (Some(base), eff)
        }
        None => (None, None),
    };

    if settings.claude_minimal_mode && is_frontier_claude_model(wire_model.as_deref()) {
        let trimmed = system_prompt.trim();
        let combined = if trimmed.is_empty() {
            CLAUDE_MINIMAL_SYSTEM_PROMPT.to_string()
        } else {
            format!("{CLAUDE_MINIMAL_SYSTEM_PROMPT}\n\n{trimmed}")
        };
        args.push("--system-prompt".to_string());
        args.push(combined);
        args.push("--tools".to_string());
        args.push("Bash".to_string());
        args.push("--safe-mode".to_string());
        args.push("--strict-mcp-config".to_string());
        args.push("--effort".to_string());
        args.push(parsed_effort.clone().unwrap_or_else(|| "high".to_string()));
    } else {
        args.push("--exclude-dynamic-system-prompt-sections".to_string());
        if !system_prompt.trim().is_empty() {
            args.push("--append-system-prompt".to_string());
            args.push(system_prompt.to_string());
        }
        if let Some(eff) = parsed_effort {
            args.push("--effort".to_string());
            args.push(eff);
        }
    }
    if let Some(m) = wire_model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        args.push("--model".to_string());
        args.push(m.to_string());
    }

    let mode = roger_backend_models::models::normalize_claude_permission_mode(&settings.claude_permission_mode);
    let bypass_blocked = mode == "bypassPermissions" && settings.execution_mode == "Off";
    if mode != "default" && !bypass_blocked {
        args.push("--permission-mode".to_string());
        args.push(mode);
    }

    for dir in extra_dirs.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        args.push("--add-dir".to_string());
        args.push(dir.to_string());
    }
    args
}

#[cfg(test)]
pub fn build_claude_code_args(
    system_prompt: &str,
    model: Option<&str>,
    extra_dirs: &[String],
    settings: &AppSettings,
) -> Vec<String> {
    build_claude_code_args_with_resume(system_prompt, model, extra_dirs, settings, None, true)
}

/// Extracts total input token count (`input_tokens + cache_read_input_tokens +
/// cache_creation_input_tokens`) from a Claude Code `stream-json` `type == "result"` event.
/// Returns `None` if the event is not a result, lacks usage data, or totals zero.
pub fn extract_claude_result_input_tokens(v: &Value) -> Option<usize> {
    if v.get("type").and_then(Value::as_str) != Some("result") {
        return None;
    }
    let usage = v.get("usage")?.as_object()?;
    let input = usage.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
    let cache_read = usage
        .get("cache_read_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_creation = usage
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = input
        .saturating_add(cache_read)
        .saturating_add(cache_creation);
    if total == 0 {
        None
    } else {
        usize::try_from(total).ok()
    }
}

/// Maps one `stream-json` line to text for the chat stream. `streamed_partials` tracks whether
/// partial deltas arrived, so the full `assistant` message that follows is not emitted twice.
pub fn claude_stream_line_text(
    v: &Value,
    streamed_partials: &mut bool,
    emitted_any: bool,
) -> Result<Option<String>, String> {
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "stream_event" => {
            let Some(event) = v.get("event") else {
                return Ok(None);
            };
            match event.get("type").and_then(Value::as_str) {
                Some("content_block_start") => {
                    let block = event.get("content_block");
                    match block.and_then(|b| b.get("type")).and_then(Value::as_str) {
                        Some("tool_use") => {
                            *streamed_partials = true;
                            let name = block
                                .and_then(|b| b.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("tool");
                            Ok(Some(format!("\n_[Using tool: {name}]_\n")))
                        }
                        Some("text") if emitted_any => Ok(Some("\n\n".to_string())),
                        _ => Ok(None),
                    }
                }
                Some("content_block_delta") => {
                    let text = event
                        .get("delta")
                        .filter(|d| d.get("type").and_then(Value::as_str) == Some("text_delta"))
                        .and_then(|d| d.get("text"))
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty());
                    if text.is_some() {
                        *streamed_partials = true;
                    }
                    Ok(text.map(str::to_string))
                }
                _ => Ok(None),
            }
        }
        "assistant" if !*streamed_partials => {
            let mut out = String::new();
            for block in v
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                        if !text.is_empty() && (emitted_any || !out.is_empty()) {
                            out.push_str("\n\n");
                        }
                        out.push_str(text);
                    }
                    Some("tool_use") => {
                        let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                        out.push_str(&format!("\n_[Using tool: {name}]_\n"));
                    }
                    _ => {}
                }
            }
            Ok((!out.is_empty()).then_some(out))
        }
        "result" => {
            if v.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
                let msg = v
                    .get("result")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Claude Code returned an error");
                return Err(msg.to_string());
            }
            if emitted_any {
                return Ok(None);
            }
            Ok(v.get("result")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_string))
        }
        _ => Ok(None),
    }
}

pub(super) fn compute_claude_delta_prompt(
    cached: &CachedClaudeSession,
    req: &ClaudeSessionRequest,
) -> Option<String> {
    if cached.turn_count >= CLAUDE_SESSION_MAX_TURNS
        || cached.live_tokens >= CLAUDE_SESSION_MAX_TOKENS
    {
        return None;
    }
    compute_delta_from_history(
        &cached.last_seen_message_id,
        &cached.prefix_fingerprint,
        &req.history_turns,
        req.delta_suffix.as_deref(),
    )
}

struct ClaudeRunResult {
    session_id: Option<String>,
    live_tokens: Option<usize>,
    client_cancelled: bool,
}

struct ClaudeRunError {
    err: String,
    emitted_any: bool,
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
async fn run_claude_code_once(
    bin: &Path,
    cwd: &Path,
    system_prompt: &str,
    prompt: &str,
    model: Option<&str>,
    extra_dirs: &[String],
    settings: &AppSettings,
    resume_session_id: Option<&str>,
    stateless: bool,
    tx: &mpsc::Sender<Result<String, String>>,
) -> Result<ClaudeRunResult, ClaudeRunError> {
    let mut cmd = claude_command(bin);
    cmd.args(build_claude_code_args_with_resume(
        system_prompt,
        model,
        extra_dirs,
        settings,
        resume_session_id,
        stateless,
    ))
    .current_dir(cwd)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| ClaudeRunError {
        err: format!("Failed to spawn Claude Code CLI ({}): {e}", bin.display()),
        emitted_any: false,
    })?;

    let mut stdin = child.stdin.take().ok_or_else(|| ClaudeRunError {
        err: "Failed to capture Claude Code stdin".to_string(),
        emitted_any: false,
    })?;
    stdin
        .write_all(prompt.as_bytes())
        .await
        .map_err(|e| ClaudeRunError {
            err: format!("Failed writing prompt to Claude Code: {e}"),
            emitted_any: false,
        })?;
    drop(stdin);

    let stdout = child.stdout.take().ok_or_else(|| ClaudeRunError {
        err: "Failed to capture Claude Code stdout".to_string(),
        emitted_any: false,
    })?;
    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(se) = stderr {
            let mut reader = BufReader::new(se).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(&line);
            }
        }
        buf
    });

    let idle = Duration::from_secs(ACP_IDLE_TIMEOUT_SECS);
    let mut lines = BufReader::new(stdout).lines();
    let mut streamed_partials = false;
    let mut emitted_any = false;
    let mut turn_error: Option<String> = None;
    let mut captured_session_id: Option<String> = None;
    let mut captured_live_tokens: Option<usize> = None;

    loop {
        let line = match tokio::time::timeout(idle, lines.next_line()).await {
            Ok(Ok(Some(l))) => l,
            Ok(Ok(None)) => break,
            Ok(Err(e)) => {
                return Err(ClaudeRunError {
                    err: format!("Failed reading Claude Code output: {e}"),
                    emitted_any,
                });
            }
            Err(_) => {
                let _ = child.kill().await;
                return Err(ClaudeRunError {
                    err: format!(
                        "Claude Code produced no output for {ACP_IDLE_TIMEOUT_SECS} seconds"
                    ),
                    emitted_any,
                });
            }
        };
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) == Some("rate_limit_event") {
            if let Some(info) = v.get("rate_limit_info") {
                provider_limits::hold_cli_observation(provider_limits::observe_claude_rate_limit(
                    info,
                ));
                if let Some(parsed_usage) = parse_claude_rate_limit_info(info) {
                    record_claude_usage(parsed_usage).await;
                }
            }
        }
        if let Some(sid) = extract_claude_session_id(&v) {
            captured_session_id = Some(sid);
        }
        if let Some(tokens) = extract_claude_result_input_tokens(&v) {
            captured_live_tokens = Some(tokens);
        }
        match claude_stream_line_text(&v, &mut streamed_partials, emitted_any) {
            Ok(Some(text)) => {
                emitted_any = true;
                if tx.send(Ok(text)).await.is_err() {
                    let _ = child.kill().await;
                    return Ok(ClaudeRunResult {
                        session_id: captured_session_id,
                        live_tokens: captured_live_tokens,
                        client_cancelled: true,
                    });
                }
            }
            Ok(None) => {}
            Err(e) => turn_error = Some(e),
        }
    }

    let status = child.wait().await.map_err(|e| ClaudeRunError {
        err: format!("Failed waiting on Claude Code CLI: {e}"),
        emitted_any,
    })?;
    let stderr_text = stderr_task.await.unwrap_or_default();

    if let Some(err) = turn_error {
        return Err(ClaudeRunError { err, emitted_any });
    }
    if !status.success() {
        let stderr_text = stderr_text.trim();
        let err = if stderr_text.is_empty() {
            format!("Claude Code exited with status {status}")
        } else {
            format!("Claude Code exited with status {status}: {stderr_text}")
        };
        return Err(ClaudeRunError { err, emitted_any });
    }
    Ok(ClaudeRunResult {
        session_id: captured_session_id,
        live_tokens: captured_live_tokens,
        client_cancelled: false,
    })
}

fn effective_claude_permission_mode(settings: &AppSettings) -> String {
    let mode = roger_backend_models::models::normalize_claude_permission_mode(&settings.claude_permission_mode);
    let bypass_blocked = mode == "bypassPermissions" && settings.execution_mode == "Off";
    if mode != "default" && !bypass_blocked {
        mode
    } else {
        "default".to_string()
    }
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub async fn stream_claude_code_with_session(
    system_prompt: &str,
    full_prompt: &str,
    model: Option<&str>,
    working_dir: Option<&str>,
    extra_dirs: &[String],
    settings: &AppSettings,
    session_req: Option<&ClaudeSessionRequest>,
    tx: &mpsc::Sender<Result<String, String>>,
) -> Result<(), String> {
    let Some(bin) = resolve_claude_cli(settings) else {
        return Err(
            "Claude Code CLI (`claude`) not found. Install it and run `claude auth login`, or set its path in Settings → AI Models."
                .to_string(),
        );
    };
    validate_explicit_working_dir(working_dir)?;
    let cwd = resolve_acp_working_dir(working_dir, settings);

    let Some(req) = session_req else {
        return run_claude_code_once(
            &bin,
            &cwd,
            system_prompt,
            full_prompt,
            model,
            extra_dirs,
            settings,
            None,
            true,
            tx,
        )
        .await
        .map(|_| ())
        .map_err(|e| e.err);
    };

    let model_key = model.map(str::trim).unwrap_or("").to_string();
    let system_prompt_hash = super::antigravity::hash_acp_text(system_prompt.trim());
    let cwd_str = cwd.to_string_lossy().to_string();
    let minimal_mode = settings.claude_minimal_mode;
    let permission_mode = effective_claude_permission_mode(settings);

    let resume_match: Option<(String, String)> = {
        let sessions = claude_sessions().lock().await;
        sessions.get(&req.scope).and_then(|cached| {
            if cached.model == model_key
                && cached.system_prompt_hash == system_prompt_hash
                && cached.cwd == cwd_str
                && cached.minimal_mode == minimal_mode
                && cached.permission_mode == permission_mode
            {
                compute_claude_delta_prompt(cached, req)
                    .map(|delta| (cached.session_id.clone(), delta))
            } else {
                None
            }
        })
    };

    let run_res = if let Some((sid, delta_prompt)) = resume_match {
        match run_claude_code_once(
            &bin,
            &cwd,
            system_prompt,
            &delta_prompt,
            model,
            extra_dirs,
            settings,
            Some(&sid),
            false,
            tx,
        )
        .await
        {
            Ok(res) => res,
            Err(first_err) if !first_err.emitted_any => {
                claude_sessions().lock().await.remove(&req.scope);
                run_claude_code_once(
                    &bin,
                    &cwd,
                    system_prompt,
                    full_prompt,
                    model,
                    extra_dirs,
                    settings,
                    None,
                    false,
                    tx,
                )
                .await
                .map_err(|e| e.err)?
            }
            Err(first_err) => return Err(first_err.err),
        }
    } else {
        run_claude_code_once(
            &bin,
            &cwd,
            system_prompt,
            full_prompt,
            model,
            extra_dirs,
            settings,
            None,
            false,
            tx,
        )
        .await
        .map_err(|e| e.err)?
    };

    if run_res.client_cancelled {
        return Ok(());
    }

    let mut recorded_turns: u32 = 1;
    if let Some(sid) = run_res.session_id {
        if let Some(last_turn) = req.history_turns.last() {
            let fp = fingerprint_history_turns(&req.history_turns);
            let mut sessions = claude_sessions().lock().await;
            let (turn_count, live_tokens) = match sessions.get(&req.scope) {
                Some(prev) if prev.session_id == sid => (
                    prev.turn_count.saturating_add(1),
                    run_res.live_tokens.unwrap_or(prev.live_tokens),
                ),
                _ => (1, run_res.live_tokens.unwrap_or(0)),
            };
            sessions.insert(
                req.scope.clone(),
                CachedClaudeSession {
                    session_id: sid,
                    last_seen_message_id: last_turn.id.clone(),
                    prefix_fingerprint: fp,
                    model: model_key,
                    system_prompt_hash,
                    cwd: cwd_str,
                    minimal_mode,
                    permission_mode,
                    turn_count,
                    live_tokens,
                },
            );
            recorded_turns = turn_count;
        }
    }

    if let Some(tokens) = run_res.live_tokens {
        record_live_scope_usage(&req.scope, tokens, "claude_live", recorded_turns).await;
    }

    Ok(())
}

#[cfg(test)]
pub async fn stream_claude_code(
    system_prompt: &str,
    prompt: &str,
    model: Option<&str>,
    working_dir: Option<&str>,
    extra_dirs: &[String],
    settings: &AppSettings,
    tx: &mpsc::Sender<Result<String, String>>,
) -> Result<(), String> {
    stream_claude_code_with_session(
        system_prompt,
        prompt,
        model,
        working_dir,
        extra_dirs,
        settings,
        None,
        tx,
    )
    .await
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, reason = "test setup")]
mod problem_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    async fn problem_of(script: Option<&str>) -> Option<AgentProblemKind> {
        let dir = std::env::temp_dir().join(format!("roger_claude_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("claude-under-test");
        if let Some(body) = script {
            std::fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let settings = AppSettings {
            claude_cli_path: bin.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let check = check_claude_code(&settings).await;
        std::fs::remove_dir_all(&dir).unwrap();
        check.problem
    }

    #[tokio::test]
    async fn each_way_claude_can_be_unavailable_is_told_apart() {
        assert_eq!(problem_of(None).await, Some(AgentProblemKind::NotInstalled));
        assert_eq!(
            problem_of(Some("exit 1")).await,
            Some(AgentProblemKind::FailedToRun)
        );
        let status = |logged_in: bool| {
            format!("[ \"$1\" = --version ] && echo 1.0.0 || echo '{{\"loggedIn\":{logged_in}}}'")
        };
        let without_node = resolve_claude_acp_command().is_none();
        let expect = |kind| Some(if without_node { AgentProblemKind::NodeMissing } else { kind });
        assert_eq!(
            problem_of(Some(&status(false))).await,
            expect(AgentProblemKind::SignedOut)
        );
        if !without_node {
            assert_eq!(problem_of(Some(&status(true))).await, None);
        }
    }
}
