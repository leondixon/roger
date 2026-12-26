use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::acp_transport::strip_integration_credentials;
use crate::runtime::providers;
use crate::models::{AgentConfig, AppSettings};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;

const UPDATE_CHECK_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const VERSION_CMD_TIMEOUT: Duration = Duration::from_secs(4);
const UPDATE_CMD_TIMEOUT: Duration = Duration::from_secs(180);

const ANTIGRAVITY_RELEASES_URL: &str = "https://antigravity.google/api/releases.json";
const CLAUDE_ACP_NPM_PKG: &str = "@agentclientprotocol/claude-agent-acp";
const CLAUDE_ACP_NPM_URL: &str =
    "https://registry.npmjs.org/@agentclientprotocol/claude-agent-acp/latest";
const CLAUDE_CLI_NPM_URL: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code/latest";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentComponentUpdate {
    pub name: String,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentUpdateInfo {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub attached: bool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub components: Vec<AgentComponentUpdate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentUpdatesStatusResponse {
    pub agents: Vec<AgentUpdateInfo>,
    pub checked_at: String,
    pub cached: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateAgentsReq {
    #[serde(default)]
    pub agent_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentUpdateOutcome {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub success: bool,
    pub previous_version: Option<String>,
    pub new_version: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateAgentsResponse {
    pub outcomes: Vec<AgentUpdateOutcome>,
    pub status: AgentUpdatesStatusResponse,
}

#[derive(Clone)]
struct CachedUpdateStatus {
    fetched_at: Instant,
    response: AgentUpdatesStatusResponse,
}

#[derive(Clone)]
pub struct AgentUpdateService {
    cache: Arc<Mutex<Option<CachedUpdateStatus>>>,
    update_lock: Arc<Mutex<()>>,
    http: reqwest::Client,
}

impl Default for AgentUpdateService {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentUpdateService {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(HTTP_TIMEOUT)
            .user_agent("roger-desktop/1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            cache: Arc::new(Mutex::new(None)),
            update_lock: Arc::new(Mutex::new(())),
            http,
        }
    }

    pub async fn check_updates(
        &self,
        registry: &AgentRegistry,
        settings: &AppSettings,
        force_refresh: bool,
    ) -> AgentUpdatesStatusResponse {
        if !force_refresh {
            let guard = self.cache.lock().await;
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed() < UPDATE_CHECK_CACHE_TTL {
                    let mut resp = cached.response.clone();
                    resp.cached = true;
                    return resp;
                }
            }
        }

        let claude_cfg = registry.get("claude");
        let agy_cfg = registry.get("agy");

        let (claude_info, agy_info) = tokio::join!(
            self.check_claude(claude_cfg.as_ref(), settings),
            self.check_antigravity(agy_cfg.as_ref(), settings)
        );

        let response = AgentUpdatesStatusResponse {
            agents: vec![claude_info, agy_info],
            checked_at: Utc::now().to_rfc3339(),
            cached: false,
        };

        let mut guard = self.cache.lock().await;
        *guard = Some(CachedUpdateStatus {
            fetched_at: Instant::now(),
            response: response.clone(),
        });
        response
    }

    pub async fn invalidate_cache(&self) {
        let mut guard = self.cache.lock().await;
        *guard = None;
    }

    pub async fn run_updates(
        &self,
        registry: &AgentRegistry,
        settings: &AppSettings,
        requested_ids: &[String],
    ) -> (Vec<AgentUpdateOutcome>, Vec<String>, AgentUpdatesStatusResponse) {
        let _guard = self.update_lock.lock().await;

        // Always inspect fresh current state before deciding what needs updating.
        let current = self.check_updates(registry, settings, true).await;

        let filter: Vec<String> = requested_ids
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let targets: Vec<AgentUpdateInfo> = current
            .agents
            .into_iter()
            .filter(|agent| {
                if !agent.attached {
                    return false;
                }
                if filter.is_empty() {
                    agent.update_available
                } else {
                    filter.iter().any(|id| id == &agent.id)
                }
            })
            .collect();

        let mut outcomes = Vec::new();
        let mut updated_ids = Vec::new();

        for target in targets {
            let outcome = match target.id.as_str() {
                "agy" => self.update_antigravity(&target, settings).await,
                "claude" => {
                    let cfg = registry.get("claude");
                    self.update_claude(&target, cfg.as_ref(), settings).await
                }
                _ => continue,
            };
            if outcome.success {
                updated_ids.push(outcome.id.clone());
            }
            outcomes.push(outcome);
        }

        self.invalidate_cache().await;
        let fresh_status = self.check_updates(registry, settings, true).await;
        (outcomes, updated_ids, fresh_status)
    }

    async fn check_antigravity(
        &self,
        cfg: Option<&AgentConfig>,
        settings: &AppSettings,
    ) -> AgentUpdateInfo {
        let enabled = cfg.map(|c| c.enabled).unwrap_or(false);
        let resolved = cfg.and_then(|c| AgentRegistry::resolve_command(c, settings));
        let Some(bin) = (enabled).then_some(resolved).flatten() else {
            return AgentUpdateInfo {
                id: "agy".to_string(),
                name: "Antigravity".to_string(),
                brand: "gemini".to_string(),
                attached: false,
                installed_version: None,
                latest_version: None,
                update_available: false,
                components: vec![],
                error: None,
            };
        };

        let (installed_res, latest_res) = tokio::join!(
            run_version_cmd(&bin),
            fetch_antigravity_latest_version(&self.http)
        );

        let installed = installed_res.ok().and_then(|v| extract_semver(&v));
        let (latest, error) = match latest_res {
            Ok(v) => (extract_semver(&v), None),
            Err(e) => (None, Some(e)),
        };

        let update_available = match (&installed, &latest) {
            (Some(inst), Some(lat)) => is_newer_version(inst, lat),
            _ => false,
        };

        let component = AgentComponentUpdate {
            name: "agy".to_string(),
            installed_version: installed.clone(),
            latest_version: latest.clone(),
            update_available,
        };

        AgentUpdateInfo {
            id: "agy".to_string(),
            name: "Antigravity".to_string(),
            brand: "gemini".to_string(),
            attached: true,
            installed_version: installed,
            latest_version: latest,
            update_available,
            components: vec![component],
            error,
        }
    }

    async fn check_claude(
        &self,
        cfg: Option<&AgentConfig>,
        settings: &AppSettings,
    ) -> AgentUpdateInfo {
        let enabled = cfg.map(|c| c.enabled).unwrap_or(false);
        let resolved_agent = cfg.and_then(|c| AgentRegistry::resolve_command(c, settings));
        let claude_cli_bin = providers::resolve_claude_cli(settings);

        let attached = enabled && (resolved_agent.is_some() || claude_cli_bin.is_some());
        if !attached {
            return AgentUpdateInfo {
                id: "claude".to_string(),
                name: "Claude Code".to_string(),
                brand: "claude".to_string(),
                attached: false,
                installed_version: None,
                latest_version: None,
                update_available: false,
                components: vec![],
                error: None,
            };
        }

        let uses_acp_pkg = cfg
            .map(|c| {
                c.args.iter().any(|a| a.contains("claude-agent-acp"))
                    || c.command.contains("claude-agent-acp")
            })
            .unwrap_or(false);

        let acp_installed = if uses_acp_pkg {
            find_installed_claude_acp_version(cfg)
        } else {
            None
        };

        let acp_latest_fut = async {
            if uses_acp_pkg {
                Some(fetch_npm_latest_version(&self.http, CLAUDE_ACP_NPM_URL).await)
            } else {
                None
            }
        };

        let cli_check_fut = async {
            let Some(bin) = claude_cli_bin.as_ref() else {
                return None;
            };
            let (inst_res, lat_res) = tokio::join!(
                run_version_cmd(bin),
                fetch_npm_latest_version(&self.http, CLAUDE_CLI_NPM_URL)
            );
            Some((inst_res, lat_res))
        };

        let (acp_latest_opt, cli_check_opt) = tokio::join!(acp_latest_fut, cli_check_fut);

        let mut components = Vec::new();
        let mut errors = Vec::new();

        if let Some(acp_res) = acp_latest_opt {
            let latest = match acp_res {
                Ok(v) => extract_semver(&v),
                Err(e) => {
                    errors.push(format!("claude-agent-acp: {e}"));
                    None
                }
            };
            let update_available = match (&acp_installed, &latest) {
                (Some(inst), Some(lat)) => is_newer_version(inst, lat),
                _ => false,
            };
            components.push(AgentComponentUpdate {
                name: "claude-agent-acp".to_string(),
                installed_version: acp_installed,
                latest_version: latest,
                update_available,
            });
        }

        if let Some((inst_res, lat_res)) = cli_check_opt {
            let installed = inst_res.ok().and_then(|v| extract_semver(&v));
            let latest = match lat_res {
                Ok(v) => extract_semver(&v),
                Err(e) => {
                    errors.push(format!("claude: {e}"));
                    None
                }
            };
            let update_available = match (&installed, &latest) {
                (Some(inst), Some(lat)) => is_newer_version(inst, lat),
                _ => false,
            };
            components.push(AgentComponentUpdate {
                name: "claude".to_string(),
                installed_version: installed,
                latest_version: latest,
                update_available,
            });
        }

        let update_available = components.iter().any(|c| c.update_available);

        // Pick primary displayed version pair: prefer an outdated component (CLI first, then ACP),
        // otherwise prefer CLI then ACP.
        let primary = components
            .iter()
            .find(|c| c.update_available && c.name == "claude")
            .or_else(|| components.iter().find(|c| c.update_available))
            .or_else(|| components.iter().find(|c| c.name == "claude" && c.installed_version.is_some()))
            .or_else(|| components.iter().find(|c| c.installed_version.is_some()))
            .or_else(|| components.first());

        AgentUpdateInfo {
            id: "claude".to_string(),
            name: "Claude Code".to_string(),
            brand: "claude".to_string(),
            attached: true,
            installed_version: primary.and_then(|c| c.installed_version.clone()),
            latest_version: primary.and_then(|c| c.latest_version.clone()),
            update_available,
            components,
            error: if errors.is_empty() {
                None
            } else {
                Some(errors.join("; "))
            },
        }
    }

    async fn update_antigravity(
        &self,
        info: &AgentUpdateInfo,
        settings: &AppSettings,
    ) -> AgentUpdateOutcome {
        let Some(bin) = providers::resolve_antigravity_cli(settings) else {
            return AgentUpdateOutcome {
                id: "agy".to_string(),
                name: "Antigravity".to_string(),
                brand: "gemini".to_string(),
                success: false,
                previous_version: info.installed_version.clone(),
                new_version: info.installed_version.clone(),
                detail: "Antigravity CLI (`agy`) not found.".to_string(),
            };
        };

        let prev = info.installed_version.clone();
        match run_update_cmd(&bin, &["update"]).await {
            Ok(msg) => {
                let new_ver = run_version_cmd(&bin)
                    .await
                    .ok()
                    .and_then(|v| extract_semver(&v))
                    .or_else(|| prev.clone());
                let detail = if msg.is_empty() {
                    "Updated Antigravity CLI".to_string()
                } else {
                    msg
                };
                AgentUpdateOutcome {
                    id: "agy".to_string(),
                    name: "Antigravity".to_string(),
                    brand: "gemini".to_string(),
                    success: true,
                    previous_version: prev,
                    new_version: new_ver,
                    detail,
                }
            }
            Err(err) => AgentUpdateOutcome {
                id: "agy".to_string(),
                name: "Antigravity".to_string(),
                brand: "gemini".to_string(),
                success: false,
                previous_version: prev.clone(),
                new_version: prev,
                detail: err,
            },
        }
    }

    async fn update_claude(
        &self,
        info: &AgentUpdateInfo,
        cfg: Option<&AgentConfig>,
        settings: &AppSettings,
    ) -> AgentUpdateOutcome {
        let prev = info.installed_version.clone();
        let acp_outdated = info
            .components
            .iter()
            .any(|c| c.name == "claude-agent-acp" && c.update_available);
        let cli_outdated = info
            .components
            .iter()
            .any(|c| c.name == "claude" && c.update_available);
        // If the user explicitly forced updating Claude when neither component is flagged outdated,
        // try updating whichever are present.
        let force_all = !acp_outdated && !cli_outdated;

        let mut notes = Vec::new();
        let mut failures = Vec::new();

        if acp_outdated || force_all {
            if let Some(cache_dir) = find_npx_cache_dir_for_claude_acp(cfg) {
                match resolve_npm_binary(cfg, settings) {
                    Some(npm_bin) => {
                        let prefix = cache_dir.to_string_lossy().to_string();
                        let args = [
                            "install",
                            "--prefix",
                            &prefix,
                            "--no-audit",
                            "--no-fund",
                            "@agentclientprotocol/claude-agent-acp@latest",
                        ];
                        match run_update_cmd(&npm_bin, &args).await {
                            Ok(_) => {
                                let ver = read_claude_acp_pkg_version(&cache_dir);
                                notes.push(match ver {
                                    Some(v) => format!("Updated claude-agent-acp to {v}"),
                                    None => "Updated claude-agent-acp".to_string(),
                                });
                            }
                            Err(e) => failures.push(format!("claude-agent-acp update failed: {e}")),
                        }
                    }
                    None => failures.push("Could not locate `npm` to update claude-agent-acp".to_string()),
                }
            } else if cfg.map(|c| c.command.contains("bunx")).unwrap_or(false) {
                if let Some(bunx_bin) = cfg.and_then(|c| AgentRegistry::resolve_command(c, settings)) {
                    match run_update_cmd(
                        &bunx_bin,
                        &["--bun", "@agentclientprotocol/claude-agent-acp@latest", "--version"],
                    )
                    .await
                    {
                        Ok(_) => notes.push("Refreshed claude-agent-acp via bunx".to_string()),
                        Err(e) => failures.push(format!("bunx claude-agent-acp refresh failed: {e}")),
                    }
                }
            } else if acp_outdated {
                failures.push(
                    "Unable to locate cached claude-agent-acp package to update in place".to_string(),
                );
            }
        }

        if cli_outdated || force_all {
            if let Some(claude_bin) = providers::resolve_claude_cli(settings) {
                match run_update_cmd(&claude_bin, &["update"]).await {
                    Ok(msg) => {
                        let ver = run_version_cmd(&claude_bin)
                            .await
                            .ok()
                            .and_then(|v| extract_semver(&v));
                        notes.push(match ver {
                            Some(v) => format!("Updated Claude Code CLI to {v}"),
                            None if !msg.is_empty() => msg,
                            None => "Updated Claude Code CLI".to_string(),
                        });
                    }
                    Err(e) => failures.push(format!("claude update failed: {e}")),
                }
            } else if cli_outdated {
                failures.push("Claude Code CLI (`claude`) not found.".to_string());
            }
        }

        let new_ver = if let Some(claude_bin) = providers::resolve_claude_cli(settings) {
            run_version_cmd(&claude_bin)
                .await
                .ok()
                .and_then(|v| extract_semver(&v))
                .or_else(|| find_installed_claude_acp_version(cfg))
        } else {
            find_installed_claude_acp_version(cfg)
        };

        let detail = if !failures.is_empty() {
            if notes.is_empty() {
                failures.join("; ")
            } else {
                format!("{}; {}", notes.join("; "), failures.join("; "))
            }
        } else if !notes.is_empty() {
            notes.join(" · ")
        } else {
            "Claude Code is already up to date".to_string()
        };

        AgentUpdateOutcome {
            id: "claude".to_string(),
            name: "Claude Code".to_string(),
            brand: "claude".to_string(),
            success: failures.is_empty(),
            previous_version: prev,
            new_version: new_ver,
            detail,
        }
    }
}

async fn fetch_antigravity_latest_version(client: &reqwest::Client) -> Result<String, String> {
    let resp = client
        .get(ANTIGRAVITY_RELEASES_URL)
        .send()
        .await
        .map_err(|e| format!("Failed to reach Antigravity release feed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Antigravity release feed returned HTTP {}",
            resp.status()
        ));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid Antigravity release JSON: {e}"))?;
    body.pointer("/latest/cli/version")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Antigravity release feed missing latest.cli.version".to_string())
}

async fn fetch_npm_latest_version(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Failed to reach npm registry: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("npm registry returned HTTP {}", resp.status()));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid npm registry JSON: {e}"))?;
    body.get("version")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "npm registry response missing version".to_string())
}

async fn run_version_cmd(bin: &Path) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(VERSION_CMD_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "Timed out checking version".to_string())?
        .map_err(|e| format!("Failed to spawn {}: {e}", bin.display()))?;
    if out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let text = if !stdout.is_empty() { stdout } else { stderr };
        Ok(text.lines().next().unwrap_or("").trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("exited with status {}", out.status)
        } else {
            stderr
        })
    }
}

async fn run_update_cmd(bin: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(UPDATE_CMD_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("Timed out running `{} {}`", bin.display(), args.join(" ")))?
        .map_err(|e| format!("Failed to run {}: {e}", bin.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        let line = stdout
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("")
            .trim()
            .to_string();
        Ok(line)
    } else {
        let msg = if !stderr.is_empty() {
            stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or(&stderr)
                .trim()
                .to_string()
        } else if !stdout.is_empty() {
            stdout
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or(&stdout)
                .trim()
                .to_string()
        } else {
            format!("Update command exited with status {}", out.status)
        };
        Err(msg)
    }
}

fn npm_cache_root() -> Option<PathBuf> {
    if let Ok(custom) = env::var("npm_config_cache") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    dirs::home_dir().map(|h| h.join(".npm"))
}

pub(crate) fn npx_package_hash(pkg_spec: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA512, pkg_spec.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in digest.as_ref().iter().take(8) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", byte);
    }
    hex
}

fn claude_acp_pkg_spec(cfg: Option<&AgentConfig>) -> String {
    if let Some(c) = cfg {
        if let Some(arg) = c
            .args
            .iter()
            .find(|a| a.contains("claude-agent-acp"))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            return arg.to_string();
        }
    }
    CLAUDE_ACP_NPM_PKG.to_string()
}

pub(crate) fn find_npx_cache_dir_in(npx_root: &Path, pkg_spec: &str) -> Option<PathBuf> {
    if !npx_root.is_dir() {
        return None;
    }

    // 1. Check the exact npx deterministic hash directory first.
    let exact = npx_root.join(npx_package_hash(pkg_spec));
    if read_claude_acp_pkg_version(&exact).is_some() {
        return Some(exact);
    }

    // 2. Fallback: scan _npx/*/package.json for @agentclientprotocol/claude-agent-acp.
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let Ok(entries) = fs::read_dir(npx_root) else {
        return None;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let pkg_json = dir.join("package.json");
        let Ok(content) = fs::read_to_string(&pkg_json) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&content) else {
            continue;
        };
        let has_dep = parsed
            .pointer("/dependencies/@agentclientprotocol~1claude-agent-acp")
            .is_some();
        if !has_dep {
            continue;
        }
        if read_claude_acp_pkg_version(&dir).is_none() {
            continue;
        }
        let mtime = fs::metadata(&pkg_json)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
            best = Some((mtime, dir));
        }
    }
    best.map(|(_, d)| d)
}

fn find_npx_cache_dir_for_claude_acp(cfg: Option<&AgentConfig>) -> Option<PathBuf> {
    let cache_root = npm_cache_root()?;
    let npx_root = cache_root.join("_npx");
    let spec = claude_acp_pkg_spec(cfg);
    find_npx_cache_dir_in(&npx_root, &spec)
}

pub(crate) fn read_claude_acp_pkg_version(cache_dir: &Path) -> Option<String> {
    let pkg_path = cache_dir
        .join("node_modules")
        .join("@agentclientprotocol")
        .join("claude-agent-acp")
        .join("package.json");
    let raw = fs::read_to_string(pkg_path).ok()?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    parsed
        .get("version")
        .and_then(Value::as_str)
        .and_then(extract_semver)
}

fn find_installed_claude_acp_version(cfg: Option<&AgentConfig>) -> Option<String> {
    if let Some(dir) = find_npx_cache_dir_for_claude_acp(cfg) {
        if let Some(ver) = read_claude_acp_pkg_version(&dir) {
            return Some(ver);
        }
    }
    None
}

fn resolve_npm_binary(cfg: Option<&AgentConfig>, settings: &AppSettings) -> Option<PathBuf> {
    if let Some(c) = cfg {
        if let Some(resolved) = AgentRegistry::resolve_command(c, settings) {
            if let Some(parent) = resolved.parent() {
                let sibling = parent.join("npm");
                if sibling.is_file() {
                    return Some(sibling);
                }
            }
        }
    }
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let cand = dir.join("npm");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let mut fallbacks = vec![
        PathBuf::from("/opt/homebrew/bin/npm"),
        PathBuf::from("/usr/local/bin/npm"),
    ];
    if let Some(home) = dirs::home_dir() {
        fallbacks.push(home.join(".nvm/current/bin/npm"));
        fallbacks.push(home.join(".volta/bin/npm"));
    }
    fallbacks.into_iter().find(|p| p.is_file())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Semver {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

impl Ord for Semver {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                // A normal release has higher precedence than a pre-release of the same version.
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for Semver {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let a_parts: Vec<&str> = a.split('.').collect();
    let b_parts: Vec<&str> = b.split('.').collect();
    for (ap, bp) in a_parts.iter().zip(b_parts.iter()) {
        let ord = match (ap.parse::<u64>(), bp.parse::<u64>()) {
            (Ok(an), Ok(bn)) => an.cmp(&bn),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => ap.cmp(bp),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a_parts.len().cmp(&b_parts.len())
}

pub(crate) fn extract_semver(raw: &str) -> Option<String> {
    for token in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';')) {
        let candidate = token.trim().trim_start_matches(['v', 'V']);
        if parse_semver(candidate).is_some() {
            return Some(candidate.to_string());
        }
    }
    None
}

fn parse_semver(s: &str) -> Option<Semver> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    // Strip optional build metadata (+...)
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Semver {
        major,
        minor,
        patch,
        pre,
    })
}

pub(crate) fn is_newer_version(installed: &str, latest: &str) -> bool {
    match (parse_semver(installed), parse_semver(latest)) {
        (Some(inst), Some(lat)) => lat > inst,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_semver_from_cli_outputs() {
        assert_eq!(
            extract_semver("2.1.348 (Claude Code)"),
            Some("2.1.348".to_string())
        );
        assert_eq!(extract_semver("1.5.32"), Some("1.5.32".to_string()));
        assert_eq!(extract_semver("v0.118.0"), Some("0.118.0".to_string()));
        assert_eq!(
            extract_semver("agy version 1.5.33-rc.1 (darwin/arm64)"),
            Some("1.5.33-rc.1".to_string())
        );
        assert_eq!(extract_semver("not a version"), None);
    }

    #[test]
    fn test_is_newer_version_semver_comparison() {
        assert!(is_newer_version("1.5.30", "1.5.32"));
        assert!(is_newer_version("0.117.0", "0.118.0"));
        assert!(is_newer_version("2.1.9", "2.1.10"));
        assert!(is_newer_version("1.5.32-rc.1", "1.5.32"));
        assert!(is_newer_version("1.5.32-rc.1", "1.5.32-rc.2"));

        assert!(!is_newer_version("1.5.32", "1.5.30"));
        assert!(!is_newer_version("1.5.32", "1.5.32"));
        assert!(!is_newer_version("1.5.32", "1.5.32-rc.1"));
        assert!(!is_newer_version("bad", "1.5.32"));
    }

    #[test]
    fn test_npx_package_hash_matches_npm_cli() {
        // Verified against `node -e 'crypto.createHash("sha512").update("@agentclientprotocol/claude-agent-acp").digest("hex").slice(0,16)'`
        assert_eq!(npx_package_hash(CLAUDE_ACP_NPM_PKG), "d820eb7d96bc2600");
    }

    #[test]
    fn test_find_npx_cache_dir_and_read_version() {
        let root = env::temp_dir().join(format!("roger-npx-test-{}", uuid::Uuid::new_v4()));
        let hashed = root.join(npx_package_hash(CLAUDE_ACP_NPM_PKG));
        let pkg_dir = hashed
            .join("node_modules")
            .join("@agentclientprotocol")
            .join("claude-agent-acp");
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(
            hashed.join("package.json"),
            r#"{"dependencies":{"@agentclientprotocol/claude-agent-acp":"^0.117.0"}}"#,
        )
        .unwrap();
        fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"@agentclientprotocol/claude-agent-acp","version":"0.117.0"}"#,
        )
        .unwrap();

        let found = find_npx_cache_dir_in(&root, CLAUDE_ACP_NPM_PKG).unwrap();
        assert_eq!(found, hashed);
        assert_eq!(
            read_claude_acp_pkg_version(&found),
            Some("0.117.0".to_string())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_find_npx_cache_dir_fallback_scan() {
        let root =
            env::temp_dir().join(format!("roger-npx-fallback-{}", uuid::Uuid::new_v4()));
        let other = root.join("abcdef0123456789");
        let pkg_dir = other
            .join("node_modules")
            .join("@agentclientprotocol")
            .join("claude-agent-acp");
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(
            other.join("package.json"),
            r#"{"dependencies":{"@agentclientprotocol/claude-agent-acp":"^0.116.0"}}"#,
        )
        .unwrap();
        fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"@agentclientprotocol/claude-agent-acp","version":"0.116.0"}"#,
        )
        .unwrap();

        let found = find_npx_cache_dir_in(&root, CLAUDE_ACP_NPM_PKG).unwrap();
        assert_eq!(found, other);
        assert_eq!(
            read_claude_acp_pkg_version(&found),
            Some("0.116.0".to_string())
        );

        let _ = fs::remove_dir_all(&root);
    }
}
