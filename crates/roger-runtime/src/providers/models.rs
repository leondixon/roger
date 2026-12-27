use super::claude::{
    format_effort_display_name, list_claude_code_models, normalize_claude_display_name,
    split_claude_model_and_effort, CLAUDE_DEFAULT_EFFORT_LEVELS, CLAUDE_MODEL_ALIASES,
};
use super::cli::{
    apply_claude_acp_env, default_antigravity_permission_modes, default_claude_permission_modes,
    read_acp_response, resolve_antigravity_cli, resolve_claude_acp_command, resolve_claude_cli,
    send_jsonrpc,
};
use roger_backend_models::models::{
    AppSettings, IntegrationsModelsResponse, ProviderModelOption, ProviderModelsGroup,
    ProviderPermissionModeOption,
};
use crate::acp_transport::strip_integration_credentials;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::env;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::RwLock;

// ============================================================================
// Live Model Discovery (Antigravity ACP + Anthropic API + Claude Code CLI)
// ============================================================================

const MODELS_CACHE_TTL: Duration = Duration::from_secs(300);

fn models_cache() -> &'static RwLock<Option<(Instant, IntegrationsModelsResponse)>> {
    static CACHE: OnceLock<RwLock<Option<(Instant, IntegrationsModelsResponse)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

pub fn parse_acp_models_from_session_result(
    session_resp: &Value,
    provider: &str,
) -> (Option<String>, Vec<ProviderModelOption>) {
    let models_obj = session_resp.get("result").and_then(|r| r.get("models"));
    let current_model_id = models_obj
        .and_then(|m| m.get("currentModelId"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = models_obj
        .and_then(|m| m.get("availableModels"))
        .and_then(|a| a.as_array())
    {
        for item in arr {
            let id = match item.get("modelId").and_then(|v| v.as_str()) {
                Some(s) if !s.trim().is_empty() => s.trim().to_string(),
                _ => continue,
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            // Antigravity's orchestrator ids are offered as their own tier, not as plain models.
            if provider == "antigravity"
                && (id.to_ascii_lowercase().contains("orchestrator")
                    || name.to_ascii_lowercase().contains("orchestrator"))
            {
                continue;
            }
            let is_default = current_model_id
                .as_deref()
                .map(|cur| cur.eq_ignore_ascii_case(&id))
                .unwrap_or(false);
            out.push(ProviderModelOption {
                id,
                name,
                provider: provider.to_string(),
                is_default,
            });
        }
    }
    (current_model_id, out)
}

pub(super) fn parse_acp_modes_from_session_result(session_resp: &Value) -> Vec<ProviderPermissionModeOption> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(arr) = session_resp
        .pointer("/result/modes/availableModes")
        .and_then(|a| a.as_array())
    {
        for item in arr {
            let id = match item.get("id").and_then(|v| v.as_str()) {
                Some(s) if !s.trim().is_empty() => s.trim().to_string(),
                _ => continue,
            };
            let key = id.to_ascii_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            let description = item
                .get("description")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            out.push(ProviderPermissionModeOption {
                id,
                name,
                description,
            });
        }
    }

    if out.is_empty() {
        return default_antigravity_permission_modes();
    }

    if !out
        .iter()
        .any(|m| m.id.eq_ignore_ascii_case("bypass") || m.id.eq_ignore_ascii_case("turbo"))
    {
        out.push(ProviderPermissionModeOption {
            id: "bypass".to_string(),
            name: "Turbo".to_string(),
            description: "Auto-approve all edits and commands without asking.".to_string(),
        });
    }

    out
}

fn unavailable_antigravity_models_group(error: String) -> ProviderModelsGroup {
    ProviderModelsGroup {
        provider: "antigravity".to_string(),
        available: false,
        source: "unavailable".to_string(),
        current_model_id: None,
        models: vec![],
        permission_modes: default_antigravity_permission_modes(),
        error: Some(error),
    }
}

pub async fn list_antigravity_acp_models(settings: &AppSettings) -> ProviderModelsGroup {
    let bin = match resolve_antigravity_cli(settings) {
        Some(b) => b,
        None => {
            return unavailable_antigravity_models_group(
                "Antigravity CLI (`agy`) not found in PATH. Install `agy` to pull live ACP models."
                    .to_string(),
            );
        }
    };

    let cwd_str = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".".to_string());

    let mut cmd = Command::new(&bin);
    strip_integration_credentials(cmd.as_std_mut());
    let mut child = match cmd
        .arg("acp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return unavailable_antigravity_models_group(format!(
                "Failed to launch `agy acp`: {e}"
            ));
        }
    };

    let mut stdin = match child.stdin.take() {
        Some(s) => s,
        None => {
            let _ = child.kill().await;
            return unavailable_antigravity_models_group(
                "Failed to open `agy acp` stdin".to_string(),
            );
        }
    };
    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill().await;
            return unavailable_antigravity_models_group(
                "Failed to open `agy acp` stdout".to_string(),
            );
        }
    };

    let mut lines = BufReader::new(stdout).lines();

    let init_ok = send_jsonrpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false
                },
                "clientInfo": { "name": "roger", "version": "1.0.0" }
            }
        }),
    )
    .await;

    if let Err(e) = init_ok {
        let _ = child.kill().await;
        return unavailable_antigravity_models_group(format!("ACP initialize write failed: {e}"));
    }

    match read_acp_response(&mut lines, 1, Duration::from_secs(10)).await {
        Ok(resp) if resp.get("error").is_none() => {}
        Ok(resp) => {
            let msg = resp
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("ACP initialize failed");
            let _ = child.kill().await;
            return unavailable_antigravity_models_group(format!("ACP initialize failed: {msg}"));
        }
        Err(e) => {
            let _ = child.kill().await;
            return unavailable_antigravity_models_group(e);
        }
    }

    if let Err(e) = send_jsonrpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {
                "cwd": cwd_str,
                "mcpServers": []
            }
        }),
    )
    .await
    {
        let _ = child.kill().await;
        return unavailable_antigravity_models_group(format!("ACP session/new write failed: {e}"));
    }

    let session_resp = read_acp_response(&mut lines, 2, Duration::from_secs(15)).await;
    let _ = child.kill().await;
    let _ = child.wait().await;

    match session_resp {
        Ok(resp) => {
            if let Some(err) = resp.get("error") {
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("ACP session/new failed");
                return unavailable_antigravity_models_group(format!(
                    "ACP session/new failed: {msg}. Ensure you are signed in via `agy acp --login`."
                ));
            }
            let (current_model_id, models) =
                parse_acp_models_from_session_result(&resp, "antigravity");
            let permission_modes = parse_acp_modes_from_session_result(&resp);
            ProviderModelsGroup {
                provider: "antigravity".to_string(),
                available: true,
                source: "acp".to_string(),
                current_model_id,
                models,
                permission_modes,
                error: None,
            }
        }
        Err(e) => unavailable_antigravity_models_group(e),
    }
}


pub fn parse_claude_acp_models_from_session_result(
    session_resp: &Value,
    settings: &AppSettings,
) -> Option<(
    Option<String>,
    Vec<ProviderModelOption>,
    Vec<ProviderPermissionModeOption>,
)> {
    let config_options = session_resp
        .pointer("/result/configOptions")
        .and_then(Value::as_array)?;
    let model_opt = config_options
        .iter()
        .find(|o| o.get("id").and_then(Value::as_str) == Some("model"))?;
    let raw_options = model_opt.get("options").and_then(Value::as_array)?;

    let session_effort_levels: Vec<String> = config_options
        .iter()
        .find(|o| o.get("id").and_then(Value::as_str) == Some("effort"))
        .and_then(|o| o.get("options"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("value").and_then(Value::as_str))
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty() && s != "default")
                .collect()
        })
        .unwrap_or_default();

    let session_current_model = model_opt
        .get("currentValue")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "default");

    let configured = settings.claude_model.trim();
    let (configured_base, configured_effort) = if configured.is_empty() {
        (String::new(), None)
    } else {
        split_claude_model_and_effort(configured)
    };
    let target_default_base = if !configured_base.is_empty() {
        let lower = configured_base.to_ascii_lowercase();
        if lower.starts_with("claude-") {
            ["fable", "opus", "sonnet", "haiku"]
                .iter()
                .find(|tier| lower.contains(*tier))
                .map(|tier| tier.to_string())
                .unwrap_or(lower)
        } else {
            lower
        }
    } else {
        session_current_model.unwrap_or_else(|| "opus".to_string())
    };
    let target_default_effort = configured_effort
        .as_deref()
        .map(|s| s.to_ascii_lowercase());

    let mut by_alias: HashMap<String, &Value> = HashMap::new();
    for item in raw_options {
        if let Some(val) = item.get("value").and_then(Value::as_str) {
            let key = val.trim().to_ascii_lowercase();
            if !key.is_empty() && key != "default" {
                by_alias.entry(key).or_insert(item);
            }
        }
    }

    let mut models = Vec::new();
    for (alias, fallback_name) in CLAUDE_MODEL_ALIASES {
        let Some(item) = by_alias.get(alias).copied() else {
            continue;
        };
        let raw_name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(fallback_name);
        let display_name = normalize_claude_display_name(raw_name, alias);

        let mut efforts: Vec<String> = item
            .pointer("/_meta/jetbrains/air/reasoningEfforts/values")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty() && s != "default")
                    .collect()
            })
            .unwrap_or_default();

        if efforts.is_empty() {
            efforts = if !session_effort_levels.is_empty() {
                session_effort_levels.clone()
            } else {
                CLAUDE_DEFAULT_EFFORT_LEVELS
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            };
        }

        let recommended = item
            .pointer("/_meta/jetbrains/air/reasoningEfforts/recommended")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "medium".to_string());
        let preferred_effort = target_default_effort
            .as_deref()
            .unwrap_or(recommended.as_str());

        for eff in &efforts {
            let id = format!("{alias}-{eff}");
            let is_default = target_default_base.eq_ignore_ascii_case(alias)
                && preferred_effort.eq_ignore_ascii_case(eff);
            models.push(ProviderModelOption {
                id,
                name: format!("{display_name} ({})", format_effort_display_name(eff)),
                provider: "claude_code".to_string(),
                is_default,
            });
        }
    }

    if models.is_empty() {
        return None;
    }

    if !models.iter().any(|m| m.is_default) {
        let idx = models
            .iter()
            .position(|m| m.id.starts_with(&format!("{target_default_base}-")))
            .unwrap_or(0);
        if let Some(slot) = models.get_mut(idx) {
            slot.is_default = true;
        }
    }

    let current_model_id = models
        .iter()
        .find(|m| m.is_default)
        .map(|m| m.id.clone());

    let mut permission_modes = Vec::new();
    if let Some(arr) = session_resp
        .pointer("/result/modes/availableModes")
        .and_then(Value::as_array)
    {
        let mut seen = HashSet::new();
        for item in arr {
            let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !seen.insert(id.to_ascii_lowercase()) {
                continue;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            permission_modes.push(ProviderPermissionModeOption {
                id,
                name,
                description,
            });
        }
    }
    if permission_modes.is_empty() {
        permission_modes = default_claude_permission_modes();
    }

    Some((current_model_id, models, permission_modes))
}

pub async fn list_claude_acp_models(settings: &AppSettings) -> ProviderModelsGroup {
    if resolve_claude_cli(settings).is_none() {
        return list_claude_code_models(settings);
    }
    let Some((bin, args)) = resolve_claude_acp_command() else {
        return list_claude_code_models(settings);
    };

    let cwd_str = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".".to_string());

    let mut cmd = Command::new(&bin);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    apply_claude_acp_env(&mut cmd, settings);

    let Ok(mut child) = cmd.spawn() else {
        return list_claude_code_models(settings);
    };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill().await;
        return list_claude_code_models(settings);
    };

    let mut lines = BufReader::new(stdout).lines();

    let init_ok = send_jsonrpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                    "_meta": {
                        "jetbrains": {
                            "air": {
                                "reasoningEfforts": true,
                                "recommendedConfigValue": true
                            }
                        }
                    }
                },
                "clientInfo": { "name": "roger", "version": "1.0.0" }
            }
        }),
    )
    .await;

    if init_ok.is_err()
        || !matches!(
            read_acp_response(&mut lines, 1, Duration::from_secs(10)).await,
            Ok(resp) if resp.get("error").is_none()
        )
    {
        let _ = child.kill().await;
        return list_claude_code_models(settings);
    }

    if send_jsonrpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {
                "cwd": cwd_str,
                "mcpServers": []
            }
        }),
    )
    .await
    .is_err()
    {
        let _ = child.kill().await;
        return list_claude_code_models(settings);
    }

    let session_resp = read_acp_response(&mut lines, 2, Duration::from_secs(12)).await;
    let _ = child.kill().await;
    let _ = child.wait().await;

    if let Ok(resp) = session_resp {
        if resp.get("error").is_none() {
            if let Some((current_model_id, models, permission_modes)) =
                parse_claude_acp_models_from_session_result(&resp, settings)
            {
                return ProviderModelsGroup {
                    provider: "claude_code".to_string(),
                    available: true,
                    source: "acp".to_string(),
                    current_model_id,
                    models,
                    permission_modes,
                    error: None,
                };
            }
        }
    }

    list_claude_code_models(settings)
}

pub async fn fetch_all_integration_models(
    settings: &AppSettings,
    force_refresh: bool,
) -> IntegrationsModelsResponse {
    if !force_refresh {
        let guard = models_cache().read().await;
        if let Some((ts, cached)) = guard.as_ref() {
            if ts.elapsed() < MODELS_CACHE_TTL {
                return cached.clone();
            }
        }
    }

    let (antigravity, claude_code) = tokio::join!(
        list_antigravity_acp_models(settings),
        list_claude_acp_models(settings)
    );

    let res = IntegrationsModelsResponse {
        antigravity,
        claude_code,
        fetched_at: Utc::now().to_rfc3339(),
    };

    let mut guard = models_cache().write().await;
    *guard = Some((Instant::now(), res.clone()));
    res
}

