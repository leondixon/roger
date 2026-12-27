use super::cli::{
    apply_claude_acp_env, read_acp_response, resolve_antigravity_cli, resolve_claude_acp_command,
    resolve_claude_cli, send_jsonrpc,
};
use roger_backend_models::models::{
    AntigravityQuotaBucket, AntigravityQuotaGroup, AntigravityUsageResponse, AppSettings,
};
use crate::acp_transport::strip_integration_credentials;
use crate::provider_limits::ClaudeUsageUpdate;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::env;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::RwLock;

const USAGE_CACHE_TTL: Duration = Duration::from_secs(60);

fn usage_cache() -> &'static RwLock<Option<(Instant, AntigravityUsageResponse)>> {
    static CACHE: OnceLock<RwLock<Option<(Instant, AntigravityUsageResponse)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

pub fn parse_antigravity_usage_json(raw: &str) -> Result<AntigravityUsageResponse, String> {
    let parsed: Value =
        serde_json::from_str(raw.trim()).map_err(|e| format!("Invalid usage JSON: {e}"))?;

    if let Some(status) = parsed.get("status").and_then(|v| v.as_str()) {
        if !status.eq_ignore_ascii_case("SUCCESS") {
            let msg = parsed
                .get("response")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Antigravity usage returned status {status}"));
            return Err(msg);
        }
    }

    let data = parsed
        .get("command")
        .and_then(|c| c.get("data"))
        .ok_or_else(|| "Missing command.data in Antigravity usage output".to_string())?;

    let description = data
        .get("description")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut groups = Vec::new();
    if let Some(raw_groups) = data.get("groups").and_then(|v| v.as_array()) {
        for g in raw_groups {
            let g_name = g
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Models".to_string());
            let g_desc = g
                .get("description")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            let mut buckets = Vec::new();
            if let Some(raw_buckets) = g.get("buckets").and_then(|v| v.as_array()) {
                for b in raw_buckets {
                    let id = b
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    let name = b
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_else(|| id.clone());
                    let window = b
                        .get("window")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    let remaining_fraction = b
                        .get("remaining_fraction")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .clamp(0.0, 1.0);
                    let remaining_pct = (remaining_fraction * 100.0).clamp(0.0, 100.0);
                    let used_pct = ((1.0 - remaining_fraction) * 100.0).clamp(0.0, 100.0);
                    let reset_time = b
                        .get("reset_time")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty() && !s.starts_with("1970-01-01"));
                    let b_desc = b
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());

                    buckets.push(AntigravityQuotaBucket {
                        id,
                        name,
                        window,
                        remaining_fraction,
                        remaining_pct,
                        used_pct,
                        reset_time,
                        description: b_desc,
                    });
                }
            }

            groups.push(AntigravityQuotaGroup {
                name: g_name,
                description: g_desc,
                buckets,
            });
        }
    }

    Ok(AntigravityUsageResponse {
        available: true,
        description,
        groups,
        fetched_at: Utc::now().to_rfc3339(),
        error: None,
    })
}

pub async fn antigravity_usage_age() -> Option<Duration> {
    usage_cache().read().await.as_ref().map(|(ts, _)| ts.elapsed())
}

/// why: the flag is true only for a fresh read, so a cached snapshot never clears a newer limit.
pub async fn fetch_antigravity_usage(
    settings: &AppSettings,
    force_refresh: bool,
) -> (AntigravityUsageResponse, bool) {
    if !force_refresh {
        let guard = usage_cache().read().await;
        if let Some((ts, cached)) = guard.as_ref() {
            if ts.elapsed() < USAGE_CACHE_TTL {
                return (cached.clone(), false);
            }
        }
    }
    let fetched = read_antigravity_usage(settings).await;
    let fresh = fetched.available;
    (fetched, fresh)
}

async fn read_antigravity_usage(settings: &AppSettings) -> AntigravityUsageResponse {

    let make_err = |msg: String| AntigravityUsageResponse {
        available: false,
        description: None,
        groups: vec![],
        fetched_at: Utc::now().to_rfc3339(),
        error: Some(msg),
    };

    // why: unit tests must not query the real account; they point the CLI path at a stand-in.
    #[cfg(any(test, feature = "test-support"))]
    if !std::path::Path::new(settings.antigravity_cli_path.trim()).is_file() {
        return make_err("Antigravity usage is off in tests".to_string());
    }

    let Some(bin) = resolve_antigravity_cli(settings) else {
        return make_err(
            "Antigravity CLI (`agy`) not found. Install it and run `agy acp --login`."
                .to_string(),
        );
    };

    let mut cmd = Command::new(&bin);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.args(["usage", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let out = match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return make_err(format!("Failed to run `agy usage --json`: {e}")),
        Err(_) => return make_err("Timed out after 10s fetching Antigravity usage".to_string()),
    };

    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();

    if !out.status.success() {
        let detail = if !stderr.is_empty() {
            stderr
        } else {
            stdout.trim().to_string()
        };
        return make_err(if detail.is_empty() {
            format!("`agy usage --json` exited with status {}", out.status)
        } else {
            detail
        });
    }

    match parse_antigravity_usage_json(&stdout) {
        Ok(res) => {
            let mut guard = usage_cache().write().await;
            *guard = Some((Instant::now(), res.clone()));
            res
        }
        Err(e) => make_err(e),
    }
}

// ============================================================================
// Claude Code ACP Quota / Usage
// ============================================================================

fn claude_usage_cache() -> &'static RwLock<Option<(Instant, AntigravityUsageResponse)>> {
    static CACHE: OnceLock<RwLock<Option<(Instant, AntigravityUsageResponse)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

fn is_reset_time_expired(reset_time: Option<&str>) -> bool {
    let Some(raw) = reset_time.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc) <= Utc::now())
        .unwrap_or(false)
}

pub fn prune_expired_usage(usage: &AntigravityUsageResponse) -> Option<AntigravityUsageResponse> {
    if !usage.available {
        return None;
    }
    let mut groups = Vec::new();
    for g in &usage.groups {
        let buckets: Vec<AntigravityQuotaBucket> = g
            .buckets
            .iter()
            .filter(|b| !is_reset_time_expired(b.reset_time.as_deref()))
            .cloned()
            .collect();
        if !buckets.is_empty() {
            groups.push(AntigravityQuotaGroup {
                name: g.name.clone(),
                description: g.description.clone(),
                buckets,
            });
        }
    }
    if groups.is_empty() {
        return None;
    }
    Some(AntigravityUsageResponse {
        available: true,
        description: usage.description.clone(),
        groups,
        fetched_at: usage.fetched_at.clone(),
        error: None,
    })
}

pub async fn record_claude_usage(usage: AntigravityUsageResponse) {
    if !usage.available || usage.groups.is_empty() {
        return;
    }
    let mut guard = claude_usage_cache().write().await;
    *guard = Some((Instant::now(), usage));
}

pub fn overlay_claude_usage(
    mut base: AntigravityUsageResponse,
    partial: AntigravityUsageResponse,
) -> AntigravityUsageResponse {
    for incoming in partial.groups {
        let Some(group) = base.groups.iter_mut().find(|g| g.name == incoming.name) else {
            base.groups.push(incoming);
            continue;
        };
        for bucket in incoming.buckets {
            match group.buckets.iter_mut().find(|b| b.id == bucket.id) {
                Some(held) => *held = bucket,
                None => group.buckets.push(bucket),
            }
        }
    }
    base.fetched_at = partial.fetched_at;
    base
}

pub async fn get_cached_claude_usage(max_age: Option<Duration>) -> Option<AntigravityUsageResponse> {
    let guard = claude_usage_cache().read().await;
    let (ts, cached) = guard.as_ref()?;
    if let Some(ttl) = max_age {
        if ts.elapsed() >= ttl {
            return None;
        }
    }
    prune_expired_usage(cached)
}

fn make_claude_quota_bucket(
    id: String,
    name: String,
    window: String,
    used_pct: f64,
    reset_time: Option<String>,
) -> AntigravityQuotaBucket {
    let used = used_pct.clamp(0.0, 100.0);
    let remaining_pct = (100.0 - used).clamp(0.0, 100.0);
    let remaining_fraction = (remaining_pct / 100.0).clamp(0.0, 1.0);
    AntigravityQuotaBucket {
        id,
        name,
        window,
        remaining_fraction,
        remaining_pct,
        used_pct: used,
        reset_time,
        description: None,
    }
}

pub fn parse_claude_acp_quota_pools(value: &Value) -> Option<AntigravityUsageResponse> {
    let pools = value
        .get("pools")
        .or_else(|| value.pointer("/result/pools"))
        .or_else(|| value.pointer("/params/pools"))
        .and_then(Value::as_array)?;

    let mut buckets = Vec::new();
    let mut seen_ids = HashSet::new();

    for pool in pools {
        let pool_id = pool
            .get("poolId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let pool_label = pool
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let Some(meters) = pool.get("meters").and_then(Value::as_array) else {
            continue;
        };

        for meter in meters {
            let Some(used_pct) = meter.get("usedPercent").and_then(Value::as_f64) else {
                continue;
            };
            if !used_pct.is_finite() {
                continue;
            }
            let reset_time = meter
                .get("resetsAt")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.starts_with("1970-01-01"));
            if is_reset_time_expired(reset_time.as_deref()) {
                continue;
            }

            let meter_id = meter
                .get("meterId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let meter_label = meter
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let raw_window = meter
                .get("window")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();

            if pool_id == "plan" {
                let (id, name, window) =
                    if meter_id == "seven_day" || raw_window.eq_ignore_ascii_case("P7D") {
                        (
                            "claude-weekly".to_string(),
                            "Weekly limit".to_string(),
                            "weekly".to_string(),
                        )
                    } else if meter_id == "five_hour" || raw_window.eq_ignore_ascii_case("PT5H") {
                        (
                            "claude-5h".to_string(),
                            "5-hour limit".to_string(),
                            "5h".to_string(),
                        )
                    } else {
                        let fallback_name = if !meter_label.is_empty() {
                            meter_label.to_string()
                        } else {
                            meter_id.to_string()
                        };
                        (
                            format!("claude-{meter_id}"),
                            fallback_name,
                            raw_window.to_string(),
                        )
                    };
                if seen_ids.insert(id.clone()) {
                    buckets.push(make_claude_quota_bucket(
                        id,
                        name,
                        window,
                        used_pct,
                        reset_time,
                    ));
                }
            } else if pool_id.starts_with("seven_day_") {
                let id = format!("claude-model-{pool_id}");
                let name = if !pool_label.is_empty() {
                    pool_label.to_string()
                } else {
                    pool_id.to_string()
                };
                if seen_ids.insert(id.clone()) {
                    buckets.push(make_claude_quota_bucket(
                        id,
                        name,
                        "model_weekly".to_string(),
                        used_pct,
                        reset_time,
                    ));
                }
            } else if pool_id == "extra_usage" {
                let id = "claude-extra-usage".to_string();
                let name = if !meter_label.is_empty() {
                    meter_label.to_string()
                } else {
                    "Extra usage".to_string()
                };
                if seen_ids.insert(id.clone()) {
                    buckets.push(make_claude_quota_bucket(
                        id,
                        name,
                        "monthly".to_string(),
                        used_pct,
                        reset_time,
                    ));
                }
            }
        }
    }

    if buckets.is_empty() {
        return None;
    }

    Some(AntigravityUsageResponse {
        available: true,
        description: Some("Claude Code subscription limits".to_string()),
        groups: vec![AntigravityQuotaGroup {
            name: "Claude".to_string(),
            description: Some("Claude Code subscription".to_string()),
            buckets,
        }],
        fetched_at: Utc::now().to_rfc3339(),
        error: None,
    })
}

fn unix_secs_to_rfc3339(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    chrono::DateTime::<Utc>::from_timestamp(secs, 0).map(|dt| dt.to_rfc3339())
}

pub fn parse_claude_rate_limit_info(info: &Value) -> Option<AntigravityUsageResponse> {
    let mut buckets = Vec::new();
    let mut seen_ids = HashSet::new();

    let mut push_window = |win_type: &str, util: f64, resets_at: Option<i64>| {
        if !util.is_finite() {
            return;
        }
        // rate_limit_event utilization is a 0..1 fraction (e.g. 0.12 = 12%); guard against 0..100 values
        let used_pct = if util <= 1.0 { util * 100.0 } else { util };
        let reset_time = resets_at.and_then(unix_secs_to_rfc3339);
        if is_reset_time_expired(reset_time.as_deref()) {
            return;
        }
        let (id, name, window) = match win_type {
            "seven_day" | "seven_day_overage_included" => (
                "claude-weekly".to_string(),
                "Weekly limit".to_string(),
                "weekly".to_string(),
            ),
            "five_hour" => (
                "claude-5h".to_string(),
                "5-hour limit".to_string(),
                "5h".to_string(),
            ),
            "seven_day_opus" => (
                "claude-model-seven_day_opus".to_string(),
                "Opus weekly".to_string(),
                "model_weekly".to_string(),
            ),
            "seven_day_sonnet" => (
                "claude-model-seven_day_sonnet".to_string(),
                "Sonnet weekly".to_string(),
                "model_weekly".to_string(),
            ),
            "seven_day_fable" => (
                "claude-model-seven_day_fable".to_string(),
                "Fable weekly".to_string(),
                "model_weekly".to_string(),
            ),
            _ => return,
        };
        if seen_ids.insert(id.clone()) {
            buckets.push(make_claude_quota_bucket(
                id,
                name,
                window,
                used_pct,
                reset_time,
            ));
        }
    };

    if let Some(unified) = info.get("unifiedWindows").and_then(Value::as_object) {
        for key in [
            "seven_day",
            "seven_day_overage_included",
            "five_hour",
            "seven_day_opus",
            "seven_day_sonnet",
            "seven_day_fable",
        ] {
            if let Some(entry) = unified.get(key) {
                if let Some(util) = entry.get("utilization").and_then(Value::as_f64) {
                    let resets = entry.get("resetsAt").and_then(Value::as_i64);
                    push_window(key, util, resets);
                }
            }
        }
    }

    if let (Some(kind), Some(util)) = (
        info.get("rateLimitType").and_then(Value::as_str),
        info.get("utilization").and_then(Value::as_f64),
    ) {
        let resets = info.get("resetsAt").and_then(Value::as_i64);
        push_window(kind, util, resets);
    }

    if buckets.is_empty() {
        return None;
    }

    Some(AntigravityUsageResponse {
        available: true,
        description: Some("Claude Code subscription limits".to_string()),
        groups: vec![AntigravityQuotaGroup {
            name: "Claude".to_string(),
            description: Some("Claude Code subscription".to_string()),
            buckets,
        }],
        fetched_at: Utc::now().to_rfc3339(),
        error: None,
    })
}

pub async fn probe_claude_acp_usage(settings: &AppSettings) -> Result<ClaudeUsageUpdate, String> {
    // why: unit tests must not start the real Claude adapter.
    if cfg!(any(test, feature = "test-support")) {
        return Err("Claude usage probing is off in tests".to_string());
    }
    if resolve_claude_cli(settings).is_none() {
        return Err("Claude Code CLI (`claude`) not found. Install it and run `claude auth login`.".to_string());
    }
    let Some((bin, args)) = resolve_claude_acp_command() else {
        return Err("Claude ACP runner (`npx` or `bunx`) not found in PATH.".to_string());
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

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn Claude ACP: {e}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Claude ACP stdin unavailable".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Claude ACP stdout unavailable".to_string())?;
    let mut lines = BufReader::new(stdout).lines();

    send_jsonrpc(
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
    .await?;

    let init_resp = read_acp_response(&mut lines, 1, Duration::from_secs(10)).await?;
    if let Some(err) = init_resp.get("error") {
        let _ = child.kill().await;
        return Err(format!("Claude ACP initialize failed: {err}"));
    }

    send_jsonrpc(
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
    .await?;

    let session_resp = read_acp_response(&mut lines, 2, Duration::from_secs(10)).await?;
    if let Some(err) = session_resp.get("error") {
        let _ = child.kill().await;
        return Err(format!("Claude ACP session/new failed: {err}"));
    }

    send_jsonrpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "quota/status",
            "params": {}
        }),
    )
    .await?;

    let quota_resp = read_acp_response(&mut lines, 3, Duration::from_secs(8)).await;
    let _ = child.kill().await;
    let _ = child.wait().await;

    let resp = quota_resp?;
    if let Some(err) = resp.get("error") {
        return Err(format!("Claude ACP quota/status failed: {err}"));
    }
    Ok(ClaudeUsageUpdate::from_pools(&resp))
}

