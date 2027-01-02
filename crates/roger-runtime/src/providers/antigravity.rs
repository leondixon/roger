use super::claude::record_live_scope_usage;
use super::cli::{
    jsonrpc_id_matches, read_acp_response, resolve_antigravity_cli, run_version_check,
    validate_explicit_working_dir,
};
use roger_backend_models::worker_types::AgentProblemKind;
use roger_backend_models::models::{AppSettings, IntegrationCheck};
use crate::acp_transport::strip_integration_credentials;
use crate::agent_registry::default_agents;
use crate::engine_probe::{probe_session, ProbeError};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex};

pub(super) const ACP_IDLE_TIMEOUT_SECS: u64 = 300;


pub(super) async fn check_antigravity_acp(
    settings: &AppSettings,
) -> Result<IntegrationCheck, (AgentProblemKind, String)> {
    let Some(bin) = resolve_antigravity_cli(settings) else {
        return Err((
            AgentProblemKind::NotInstalled,
            "Antigravity CLI (`agy`) not found. Install it and run `agy acp --login` to use your subscription."
                .to_string(),
        ));
    };

    let agent = default_agents()
        .into_iter()
        .find(|a| a.id == "agy")
        .ok_or_else(|| {
            (
                AgentProblemKind::Unknown,
                "Built-in Antigravity agent is missing".to_string(),
            )
        })?;
    let session = probe_session(&agent, settings).await.map_err(|e| match e {
        ProbeError::AuthRequired => (
            AgentProblemKind::SignedOut,
            "Antigravity is signed out. Run `agy acp --login` to authenticate your subscription."
                .to_string(),
        ),
        ProbeError::Failed(msg) => (
            AgentProblemKind::FailedToRun,
            format!("Antigravity ACP error: {msg}"),
        ),
        ProbeError::NotInstalled | ProbeError::NeedsRuntime | ProbeError::CommandMissing => (
            AgentProblemKind::FailedToRun,
            format!("Antigravity CLI could not be run: {}", bin.display()),
        ),
    })?;

    let version = match session.agent_version {
        Some(v) => Some(v),
        None => run_version_check(&bin).await.ok(),
    };

    Ok(IntegrationCheck {
        id: "antigravity".to_string(),
        name: "Antigravity".to_string(),
        available: true,
        active_transport: "acp".to_string(),
        version,
        detail: "Antigravity ACP ready (subscription via agy acp)".to_string(),
        binary_path: Some(bin.to_string_lossy().to_string()),
        problem: None,
    })
}


pub async fn check_antigravity(settings: &AppSettings) -> IntegrationCheck {
    match check_antigravity_acp(settings).await {
        Ok(c) => c,
        Err((problem, detail)) => IntegrationCheck {
            id: "antigravity".to_string(),
            name: "Antigravity".to_string(),
            available: false,
            active_transport: "none".to_string(),
            version: None,
            detail,
            binary_path: resolve_antigravity_cli(settings).map(|p| p.to_string_lossy().to_string()),
            problem: Some(problem),
        },
    }
}

fn find_matching_acp_model_id(arr: &[Value], desired: &str) -> Option<String> {
    let desired_trimmed = desired.trim();
    if desired_trimmed.is_empty() {
        return None;
    }
    let desired_lower = desired_trimmed.to_lowercase();
    arr.iter()
        .filter_map(|item| item.get("modelId").and_then(|id| id.as_str()))
        .find(|id| id.eq_ignore_ascii_case(desired_trimmed))
        .or_else(|| {
            arr.iter()
                .find(|item| {
                    item.get("name")
                        .and_then(|n| n.as_str())
                        .map(|n| n.eq_ignore_ascii_case(desired_trimmed))
                        .unwrap_or(false)
                })
                .and_then(|item| item.get("modelId").and_then(|id| id.as_str()))
        })
        .or_else(|| {
            arr.iter()
                .filter_map(|item| item.get("modelId").and_then(|id| id.as_str()))
                .find(|id| id.to_lowercase().contains(&desired_lower))
        })
        .or_else(|| {
            arr.iter()
                .find(|item| {
                    item.get("name")
                        .and_then(|n| n.as_str())
                        .map(|n| n.to_lowercase().contains(&desired_lower))
                        .unwrap_or(false)
                })
                .and_then(|item| item.get("modelId").and_then(|id| id.as_str()))
        })
        .map(str::to_string)
}

pub(super) fn match_acp_available_model(session_resp: &Value, desired: &str) -> Option<String> {
    let desired_trimmed = desired.trim();
    if desired_trimmed.is_empty() {
        return None;
    }
    let models_obj = session_resp.get("result").and_then(|r| r.get("models"))?;
    let arr = models_obj
        .get("availableModels")
        .and_then(|a| a.as_array())?;
    if arr.is_empty() {
        return None;
    }

    let desired_lower = desired_trimmed.to_lowercase();
    let matched = find_matching_acp_model_id(arr, desired_trimmed).or_else(|| {
        match desired_lower.as_str() {
            "pro" => find_matching_acp_model_id(arr, "neon"),
            "flash" | "flash_lite" | "flash-lite" => find_matching_acp_model_id(arr, "helium-low")
                .or_else(|| find_matching_acp_model_id(arr, "helium"))
                .or_else(|| find_matching_acp_model_id(arr, "hydrogen")),
            "helium-low" | "gemini-helium-low" | "gemini-4-helium-low" => {
                find_matching_acp_model_id(arr, "helium-low")
                    .or_else(|| find_matching_acp_model_id(arr, "helium-medium"))
                    .or_else(|| find_matching_acp_model_id(arr, "helium"))
                    .or_else(|| find_matching_acp_model_id(arr, "hydrogen"))
            }
            "helium-medium" | "gemini-helium-medium" | "gemini-4-helium-medium" => {
                find_matching_acp_model_id(arr, "helium-medium")
                    .or_else(|| find_matching_acp_model_id(arr, "helium-high"))
                    .or_else(|| find_matching_acp_model_id(arr, "helium"))
            }
            "helium-high" | "gemini-helium-high" | "gemini-4-helium-high" => {
                find_matching_acp_model_id(arr, "helium-high")
                    .or_else(|| find_matching_acp_model_id(arr, "helium-medium"))
                    .or_else(|| find_matching_acp_model_id(arr, "helium"))
            }
            "neon-medium" | "gemini-neon-medium" | "gemini-4-neon-medium" => {
                find_matching_acp_model_id(arr, "neon-medium")
                    .or_else(|| find_matching_acp_model_id(arr, "neon-high"))
                    .or_else(|| find_matching_acp_model_id(arr, "neon"))
            }
            "neon-high" | "gemini-neon-high" | "gemini-4-neon-high" => {
                find_matching_acp_model_id(arr, "neon-high")
                    .or_else(|| find_matching_acp_model_id(arr, "neon"))
            }
            "neon-xhigh" | "gemini-neon-xhigh" | "gemini-4-neon-xhigh" => {
                find_matching_acp_model_id(arr, "neon-xhigh")
                    .or_else(|| find_matching_acp_model_id(arr, "neon-high"))
                    .or_else(|| find_matching_acp_model_id(arr, "neon"))
            }
            _ => None,
        }
    })?;

    if let Some(cur) = models_obj
        .get("currentModelId")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if cur.eq_ignore_ascii_case(&matched) {
            return None;
        }
    }

    Some(matched)
}

fn extract_acp_chunk_texts(content: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(obj) = content.as_object() {
        if let Some(text) = obj.get("text").and_then(|t| t.as_str()) {
            if !text.is_empty() {
                out.push(text.to_string());
            }
        }
    } else if let Some(arr) = content.as_array() {
        for item in arr {
            if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                if !text.is_empty() {
                    out.push(text.to_string());
                }
            }
        }
    }
    out
}

async fn send_acp_jsonrpc(
    stdin: &mut tokio::process::ChildStdin,
    payload: &Value,
) -> Result<(), String> {
    let mut line = serde_json::to_string(payload).map_err(|e| format!("JSON encode error: {e}"))?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Failed writing to `agy acp` stdin: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("Failed flushing `agy acp` stdin: {e}"))?;
    Ok(())
}

// ============================================================================
// Warm `agy acp` Process Pool & Reusable Sessions
// ============================================================================

const MAX_IDLE_ACP_WORKERS: usize = 2;
pub(super) const IDLE_ACP_WORKER_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_SESSIONS_PER_WORKER: usize = 32;
pub(super) const ACP_SESSION_MAX_TURNS: u32 = 20;
pub(super) const ACP_SESSION_MAX_ESTIMATED_TOKENS: usize = 160_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct AcpPoolKey {
    pub(super) bin_path: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) perm_mode: String,
    pub(super) skip_permissions: bool,
    pub(super) agent: String,
    pub(super) minimal_customizations: bool,
    pub(super) sorted_extra_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AcpSessionKey {
    pub scope: String,
    pub model: String,
    pub system_prompt_hash: String,
    pub cwd: String,
    pub perm_mode: String,
    pub agent: String,
    pub minimal_customizations: bool,
}

pub use roger_backend_models::llm::AcpHistoryTurn;

#[derive(Debug, Clone)]
pub struct AcpSessionRequest {
    pub key: AcpSessionKey,
    pub history_turns: Vec<AcpHistoryTurn>,
    pub delta_suffix: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct CachedAcpSession {
    pub(super) session_id: String,
    pub(super) last_seen_message_id: String,
    pub(super) prefix_fingerprint: String,
    pub(super) last_used: Instant,
    pub(super) turn_count: u32,
    pub(super) estimated_tokens: usize,
}

pub(super) struct AcpWorker {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stderr_lines: Arc<std::sync::Mutex<VecDeque<String>>>,
    supports_sys_append: bool,
    next_rpc_id: u64,
    pub(super) last_used: Instant,
    pub(super) sessions: HashMap<AcpSessionKey, CachedAcpSession>,
}

impl AcpWorker {
    fn alloc_rpc_id(&mut self) -> u64 {
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        id
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn clear_stderr(&self) {
        if let Ok(mut guard) = self.stderr_lines.lock() {
            guard.clear();
        }
    }

    fn recent_stderr(&self) -> String {
        self.stderr_lines
            .lock()
            .map(|guard| guard.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    async fn record_session(
        &mut self,
        key: AcpSessionKey,
        session_id: String,
        last_seen_message_id: String,
        prefix_fingerprint: String,
        prompt_chars: usize,
        response_chars: usize,
    ) {
        let scope = key.scope.clone();
        let turn_tokens = (prompt_chars + response_chars) / 4;
        let (turn_count, estimated_tokens) = match self.sessions.get(&key) {
            Some(prev) if prev.session_id == session_id => (
                prev.turn_count.saturating_add(1),
                prev.estimated_tokens.saturating_add(turn_tokens),
            ),
            _ => (1, turn_tokens),
        };
        // Evict stale entries for the same scope (e.g., after model/system-prompt switch).
        self.sessions
            .retain(|k, _| k == &key || k.scope != key.scope);
        self.sessions.insert(
            key,
            CachedAcpSession {
                session_id,
                last_seen_message_id,
                prefix_fingerprint,
                last_used: Instant::now(),
                turn_count,
                estimated_tokens,
            },
        );
        while self.sessions.len() > MAX_SESSIONS_PER_WORKER {
            if let Some(oldest_key) = self
                .sessions
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            {
                self.sessions.remove(&oldest_key);
            } else {
                break;
            }
        }
        record_live_scope_usage(&scope, estimated_tokens, "acp_estimated", turn_count).await;
    }
}

pub(super) struct IdleAcpWorker {
    pub(super) key: AcpPoolKey,
    pub(super) worker: AcpWorker,
}

#[derive(Default)]
pub(super) struct AcpPool {
    pub(super) idle: Vec<IdleAcpWorker>,
}

impl AcpPool {
    fn prune_expired_and_dead(&mut self) -> Vec<AcpWorker> {
        let mut evicted = Vec::new();
        let mut i = 0;
        while i < self.idle.len() {
            let expired = self.idle[i].worker.last_used.elapsed() >= IDLE_ACP_WORKER_TTL;
            let dead = !self.idle[i].worker.is_alive();
            if expired || dead {
                evicted.push(self.idle.swap_remove(i).worker);
            } else {
                i += 1;
            }
        }
        evicted
    }

    fn lease(
        &mut self,
        pool_key: &AcpPoolKey,
        session_key: Option<&AcpSessionKey>,
    ) -> (Option<AcpWorker>, Vec<AcpWorker>) {
        let evicted = self.prune_expired_and_dead();

        if let Some(sk) = session_key {
            if let Some(idx) = self
                .idle
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.key == *pool_key && entry.worker.sessions.contains_key(sk))
                .max_by_key(|(_, entry)| entry.worker.last_used)
                .map(|(idx, _)| idx)
            {
                return (Some(self.idle.swap_remove(idx).worker), evicted);
            }
        }

        if let Some(idx) = self
            .idle
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.key == *pool_key)
            .max_by_key(|(_, entry)| entry.worker.last_used)
            .map(|(idx, _)| idx)
        {
            return (Some(self.idle.swap_remove(idx).worker), evicted);
        }

        (None, evicted)
    }

    fn release(&mut self, pool_key: AcpPoolKey, mut worker: AcpWorker) -> Vec<AcpWorker> {
        let mut evicted = self.prune_expired_and_dead();
        if !worker.is_alive() {
            evicted.push(worker);
            return evicted;
        }
        worker.last_used = Instant::now();
        self.idle.push(IdleAcpWorker {
            key: pool_key,
            worker,
        });

        while self.idle.len() > MAX_IDLE_ACP_WORKERS {
            if let Some((oldest_idx, _)) = self
                .idle
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.worker.last_used)
            {
                evicted.push(self.idle.swap_remove(oldest_idx).worker);
            } else {
                break;
            }
        }
        evicted
    }
}

pub(super) fn acp_pool() -> &'static Mutex<AcpPool> {
    static POOL: OnceLock<Mutex<AcpPool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(AcpPool::default()))
}

#[cfg(test)]
pub async fn evict_acp_sessions_by_scope_prefix(prefix: &str) -> usize {
    let mut evicted = 0usize;
    {
        let mut pool = acp_pool().lock().await;
        for entry in &mut pool.idle {
            let before = entry.worker.sessions.len();
            entry
                .worker
                .sessions
                .retain(|k, _| !(k.scope == prefix || k.scope.starts_with(prefix)));
            evicted += before - entry.worker.sessions.len();
        }
    }
    {
        let mut sessions = super::claude::claude_sessions().lock().await;
        let before = sessions.len();
        sessions.retain(|k, _| !(k == prefix || k.starts_with(prefix)));
        evicted += before - sessions.len();
    }
    {
        let mut usage = super::claude::live_scope_usage().lock().await;
        usage.retain(|k, _| !(k == prefix || k.starts_with(prefix)));
    }
    evicted
}

/// Drops idle prewarmed `agy acp` workers (e.g. after updating `agy`) so subsequent turns
/// spawn the newly updated binary.
pub async fn evict_idle_acp_workers() -> usize {
    let mut pool = acp_pool().lock().await;
    let count = pool.idle.len();
    pool.idle.clear();
    count
}

pub async fn prune_idle_acp_workers() -> usize {
    let evicted = acp_pool().lock().await.prune_expired_and_dead();
    evicted.len()
}

pub fn hash_acp_text(input: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, input.as_bytes());
    let mut hex = String::with_capacity(digest.as_ref().len() * 2);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", byte);
    }
    hex
}

pub fn resolve_acp_working_dir(working_dir: Option<&str>, settings: &AppSettings) -> PathBuf {
    if let Some(explicit) = working_dir.map(str::trim).filter(|s| !s.is_empty()) {
        PathBuf::from(explicit)
    } else if !settings.antigravity_working_dir.trim().is_empty()
        && Path::new(settings.antigravity_working_dir.trim()).is_dir()
    {
        PathBuf::from(settings.antigravity_working_dir.trim())
    } else {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
    }
}

#[cfg(test)]
pub fn build_acp_session_key(
    scope: impl Into<String>,
    model_override: Option<&str>,
    system_prompt: &str,
    working_dir: Option<&str>,
    settings: &AppSettings,
) -> AcpSessionKey {
    let cwd = resolve_acp_working_dir(working_dir, settings)
        .to_string_lossy()
        .to_string();
    let perm_mode =
        roger_backend_models::models::normalize_antigravity_permission_mode(&settings.antigravity_permission_mode);
    let model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(settings.antigravity_model.trim())
        .to_string();
    AcpSessionKey {
        scope: scope.into(),
        model,
        system_prompt_hash: hash_acp_text(system_prompt.trim()),
        cwd,
        perm_mode,
        agent: settings.antigravity_agent.trim().to_string(),
        minimal_customizations: settings.antigravity_minimal_customizations,
    }
}

pub(super) fn fingerprint_history_turns(turns: &[AcpHistoryTurn]) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    for t in turns {
        let id_bytes = t.id.as_bytes();
        ctx.update(&(id_bytes.len() as u64).to_le_bytes());
        ctx.update(id_bytes);
        ctx.update(&[u8::from(t.is_self_assistant)]);
        let fmt_bytes = t.formatted.as_bytes();
        ctx.update(&(fmt_bytes.len() as u64).to_le_bytes());
        ctx.update(fmt_bytes);
    }
    let digest = ctx.finish();
    let mut hex = String::with_capacity(digest.as_ref().len() * 2);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", byte);
    }
    hex
}

pub(super) fn compute_delta_from_history(
    last_seen_message_id: &str,
    prefix_fingerprint: &str,
    history_turns: &[AcpHistoryTurn],
    delta_suffix: Option<&str>,
) -> Option<String> {
    if last_seen_message_id.is_empty() || history_turns.is_empty() {
        return None;
    }
    let idx = history_turns
        .iter()
        .rposition(|t| t.id == last_seen_message_id)?;

    let prefix_fp = fingerprint_history_turns(&history_turns[..=idx]);
    if prefix_fp != prefix_fingerprint {
        return None;
    }

    // Skip leading self-assistant reply produced by the prior turn (already in live session context).
    // Empty tail (e.g. regenerate) or no non-self delta turns returns None -> fresh session.
    let tail = &history_turns[idx + 1..];
    let delta_turns: Vec<&AcpHistoryTurn> =
        tail.iter().skip_while(|t| t.is_self_assistant).collect();
    if delta_turns.is_empty() {
        return None;
    }

    let mut parts: Vec<&str> = delta_turns
        .iter()
        .map(|t| t.formatted.as_str().trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    if let Some(suffix) = delta_suffix.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(suffix);
    }
    Some(parts.join("\n\n"))
}

pub(super) fn compute_delta_prompt(cached: &CachedAcpSession, req: &AcpSessionRequest) -> Option<String> {
    if cached.turn_count >= ACP_SESSION_MAX_TURNS
        || cached.estimated_tokens >= ACP_SESSION_MAX_ESTIMATED_TOKENS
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

async fn kill_acp_worker(mut worker: AcpWorker) {
    drop(worker.stdin);
    let _ = worker.child.kill().await;
    let _ = tokio::time::timeout(Duration::from_secs(1), worker.child.wait()).await;
}

async fn lease_acp_worker(
    pool_key: &AcpPoolKey,
    session_key: Option<&AcpSessionKey>,
) -> Option<AcpWorker> {
    let (worker, evicted) = {
        let mut pool = acp_pool().lock().await;
        pool.lease(pool_key, session_key)
    };
    drop(evicted);
    worker
}

async fn release_acp_worker(pool_key: AcpPoolKey, worker: AcpWorker) {
    let evicted = {
        let mut pool = acp_pool().lock().await;
        pool.release(pool_key, worker)
    };
    drop(evicted);
}

pub(super) fn build_acp_spawn_args(pool_key: &AcpPoolKey) -> Vec<std::ffi::OsString> {
    let mut args = vec![std::ffi::OsString::from("acp")];
    if pool_key.skip_permissions {
        args.push(std::ffi::OsString::from("--dangerously-skip-permissions"));
    }
    if !pool_key.agent.is_empty() {
        args.push(std::ffi::OsString::from("--agent"));
        args.push(std::ffi::OsString::from(&pool_key.agent));
    }
    if pool_key.minimal_customizations {
        args.push(std::ffi::OsString::from(
            "--include-default-customizations=false",
        ));
    }
    for dir in &pool_key.sorted_extra_dirs {
        args.push(std::ffi::OsString::from("--add-dir"));
        args.push(dir.as_os_str().to_os_string());
    }
    args
}

async fn spawn_acp_worker(pool_key: &AcpPoolKey) -> Result<AcpWorker, String> {
    let mut cmd = Command::new(&pool_key.bin_path);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.args(build_acp_spawn_args(pool_key));
    cmd.current_dir(&pool_key.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Failed to spawn `agy acp` ({}): {e}",
            pool_key.bin_path.display()
        )
    })?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Failed to capture `agy acp` stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to capture `agy acp` stdout".to_string())?;
    let stderr = child.stderr.take();

    let stderr_lines = Arc::new(std::sync::Mutex::new(VecDeque::with_capacity(64)));
    let stderr_sink = Arc::clone(&stderr_lines);
    if let Some(se) = stderr {
        tokio::spawn(async move {
            let mut reader = BufReader::new(se).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(mut guard) = stderr_sink.lock() {
                    if guard.len() >= 64 {
                        guard.pop_front();
                    }
                    guard.push_back(line);
                }
            }
        });
    }

    let mut lines = BufReader::new(stdout).lines();

    // 1. initialize (once per warm worker lifetime)
    send_acp_jsonrpc(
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

    let init_resp = match read_acp_response(&mut lines, 1, Duration::from_secs(15)).await {
        Ok(v) => v,
        Err(e) => {
            let _ = child.kill().await;
            return Err(e);
        }
    };
    if let Some(err) = init_resp.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("ACP initialize failed");
        let _ = child.kill().await;
        return Err(format!("ACP initialize failed: {msg}"));
    }

    let supports_sys_append = init_resp
        .pointer("/result/agentCapabilities/_meta/antigravity/systemPrompt/append")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    Ok(AcpWorker {
        child,
        stdin,
        lines,
        stderr_lines,
        supports_sys_append,
        next_rpc_id: 2,
        last_used: Instant::now(),
        sessions: HashMap::new(),
    })
}

enum AcpTurnOutcome {
    Completed {
        worker: Box<AcpWorker>,
        session_id: String,
        prompt_chars: usize,
        response_chars: usize,
    },
    ClientCancelled,
    Failed {
        err: String,
        emitted_any_chunk: bool,
        reused_session: bool,
        retryable: bool,
    },
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
async fn run_acp_turn(
    mut worker: AcpWorker,
    pool_key: &AcpPoolKey,
    system_prompt: &str,
    full_prompt: &str,
    desired_model: &str,
    execution_mode_off: bool,
    session_request: Option<&AcpSessionRequest>,
    allow_cached_session: bool,
    tx: &mpsc::Sender<Result<String, String>>,
) -> AcpTurnOutcome {
    worker.clear_stderr();

    let mut reused_session = false;
    let cached_match = if allow_cached_session {
        session_request.and_then(|req| {
            worker.sessions.get(&req.key).and_then(|cached| {
                compute_delta_prompt(cached, req)
                    .map(|delta| (cached.session_id.clone(), delta))
            })
        })
    } else {
        None
    };

    let (session_id, prompt_to_send) = if let Some((sid, delta_prompt)) = cached_match {
        reused_session = true;
        (sid, delta_prompt)
    } else {
        if let Some(req) = session_request {
            worker.sessions.retain(|k, _| k.scope != req.key.scope);
        }

        let sys_trimmed = system_prompt.trim();
        let cwd_str = pool_key.cwd.to_string_lossy().to_string();

        // 2. session/new (with native systemPrompt.append when advertised by agy acp)
        let mut session_params = json!({
            "cwd": cwd_str,
            "mcpServers": []
        });
        if worker.supports_sys_append && !sys_trimmed.is_empty() {
            session_params["_meta"] = json!({
                "antigravity": {
                    "systemPrompt": {
                        "append": sys_trimmed
                    }
                }
            });
        }
        let session_new_id = worker.alloc_rpc_id();
        if let Err(err) = send_acp_jsonrpc(
            &mut worker.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": session_new_id,
                "method": "session/new",
                "params": session_params
            }),
        )
        .await
        {
            kill_acp_worker(worker).await;
            return AcpTurnOutcome::Failed {
                err,
                emitted_any_chunk: false,
                reused_session: false,
                retryable: true,
            };
        }

        let session_resp =
            match read_acp_response(&mut worker.lines, session_new_id, Duration::from_secs(15))
                .await
            {
                Ok(v) => v,
                Err(err) => {
                    let stderr_text = worker.recent_stderr();
                    kill_acp_worker(worker).await;
                    let detail = stderr_text.trim();
                    let full_err = if detail.is_empty() {
                        err
                    } else {
                        format!("{err}: {detail}")
                    };
                    return AcpTurnOutcome::Failed {
                        err: full_err,
                        emitted_any_chunk: false,
                        reused_session: false,
                        retryable: true,
                    };
                }
            };

        if let Some(err) = session_resp.get("error") {
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("ACP session/new failed");
            kill_acp_worker(worker).await;
            return AcpTurnOutcome::Failed {
                err: format!(
                    "ACP session/new failed: {msg}. Ensure you are signed in via `agy acp --login`."
                ),
                emitted_any_chunk: false,
                reused_session: false,
                retryable: true,
            };
        }

        let Some(session_id) = session_resp
            .get("result")
            .and_then(|r| r.get("sessionId"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            kill_acp_worker(worker).await;
            return AcpTurnOutcome::Failed {
                err: "ACP session/new did not return a sessionId".to_string(),
                emitted_any_chunk: false,
                reused_session: false,
                retryable: true,
            };
        };

        // 2b. Best-effort session/set_mode (mirrors Claude Code --permission-mode)
        if matches!(pool_key.perm_mode.as_str(), "accept-edits" | "auto" | "plan") {
            let set_mode_id = worker.alloc_rpc_id();
            if send_acp_jsonrpc(
                &mut worker.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": set_mode_id,
                    "method": "session/set_mode",
                    "params": {
                        "sessionId": session_id,
                        "modeId": pool_key.perm_mode
                    }
                }),
            )
            .await
            .is_ok()
            {
                let _ =
                    read_acp_response(&mut worker.lines, set_mode_id, Duration::from_secs(5)).await;
            }
        }

        // 2c. Best-effort session/set_model
        if let Some(model_id) = match_acp_available_model(&session_resp, desired_model) {
            let set_model_id = worker.alloc_rpc_id();
            if send_acp_jsonrpc(
                &mut worker.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": set_model_id,
                    "method": "session/set_model",
                    "params": {
                        "sessionId": session_id,
                        "modelId": model_id
                    }
                }),
            )
            .await
            .is_ok()
            {
                let _ =
                    read_acp_response(&mut worker.lines, set_model_id, Duration::from_secs(5))
                        .await;
            }
        }

        let combined_prompt = if worker.supports_sys_append || sys_trimmed.is_empty() {
            full_prompt.trim().to_string()
        } else {
            format!("{}\n\n{}", sys_trimmed, full_prompt.trim())
        };
        (session_id, combined_prompt)
    };

    // 3. session/prompt
    let prompt_rpc_id = worker.alloc_rpc_id();
    if let Err(err) = send_acp_jsonrpc(
        &mut worker.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": prompt_rpc_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": prompt_to_send }]
            }
        }),
    )
    .await
    {
        kill_acp_worker(worker).await;
        return AcpTurnOutcome::Failed {
            err,
            emitted_any_chunk: false,
            reused_session,
            retryable: true,
        };
    }

    let mut prompt_err: Option<String> = None;
    let mut safeguard_blocked = false;
    let mut timed_out = false;
    let mut got_prompt_response = false;
    let mut emitted_any_chunk = false;
    let mut response_chars: usize = 0;
    let mut response_text = String::new();
    let mut in_thinking_block = false;
    let mut seen_tool_calls: HashSet<String> = HashSet::new();
    let mut idle_deadline =
        tokio::time::Instant::now() + Duration::from_secs(ACP_IDLE_TIMEOUT_SECS);

    loop {
        let line_opt = tokio::select! {
            _ = tx.closed() => {
                kill_acp_worker(worker).await;
                return AcpTurnOutcome::ClientCancelled;
            }
            res = worker.lines.next_line() => {
                match res {
                    Ok(opt) => opt,
                    Err(e) => {
                        prompt_err = Some(format!("ACP stdout read error: {e}"));
                        break;
                    }
                }
            }
            _ = tokio::time::sleep_until(idle_deadline) => {
                timed_out = true;
                prompt_err = Some(format!(
                    "Timed out waiting for Antigravity ACP activity (idle {ACP_IDLE_TIMEOUT_SECS}s)"
                ));
                break;
            }
        };

        let Some(line) = line_opt else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        idle_deadline = tokio::time::Instant::now() + Duration::from_secs(ACP_IDLE_TIMEOUT_SECS);
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if jsonrpc_id_matches(&v, prompt_rpc_id) && v.get("method").is_none() {
            got_prompt_response = true;
            if let Some(err) = v.get("error") {
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("ACP session/prompt failed");
                prompt_err = Some(msg.to_string());
            } else if v
                .pointer("/result/stopReason")
                .and_then(Value::as_str)
                == Some("refusal")
            {
                let explanation = crate::engine_errors::extract_refusal_explanation(
                    v.get("result").unwrap_or(&Value::Null),
                    &response_text,
                );
                safeguard_blocked = true;
                prompt_err = Some(crate::engine_errors::safeguard_blocked_error(
                    explanation.as_deref(),
                ));
            }
            break;
        }

        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
        if method == "session/update" {
            let update_sid = v
                .get("params")
                .and_then(|p| p.get("sessionId"))
                .and_then(|s| s.as_str());
            if let Some(sid) = update_sid {
                if sid != session_id {
                    continue;
                }
            }
            if let Some(update) = v.get("params").and_then(|p| p.get("update")) {
                let kind = update
                    .get("sessionUpdate")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                match kind {
                    "agent_message_chunk" => {
                        in_thinking_block = false;
                        if let Some(content) = update.get("content") {
                            for text in extract_acp_chunk_texts(content) {
                                emitted_any_chunk = true;
                                response_chars = response_chars.saturating_add(text.len());
                                response_text.push_str(&text);
                                if tx.send(Ok(text)).await.is_err() {
                                    kill_acp_worker(worker).await;
                                    return AcpTurnOutcome::ClientCancelled;
                                }
                            }
                        }
                    }
                    "agent_thought_chunk" => {
                        if !in_thinking_block {
                            in_thinking_block = true;
                            emitted_any_chunk = true;
                            if tx.send(Ok("\n_[Thinking...]_\n".to_string())).await.is_err() {
                                kill_acp_worker(worker).await;
                                return AcpTurnOutcome::ClientCancelled;
                            }
                        }
                    }
                    "tool_call" => {
                        in_thinking_block = false;
                        let title = roger_protocol::format_tool_activity_parts(
                            update.get("kind").and_then(|k| k.as_str()).unwrap_or(""),
                            update.get("title").and_then(|t| t.as_str()).unwrap_or(""),
                            update.get("rawInput").or_else(|| update.get("input")),
                        )
                        .replace(']', ")");
                        let dedup_key = update
                            .get("toolCallId")
                            .and_then(|id| id.as_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("title:{title}:{}", seen_tool_calls.len()));
                        if seen_tool_calls.insert(dedup_key) {
                            emitted_any_chunk = true;
                            if tx
                                .send(Ok(format!("\n_[Using tool: {}]_\n", title)))
                                .await
                                .is_err()
                            {
                                kill_acp_worker(worker).await;
                                return AcpTurnOutcome::ClientCancelled;
                            }
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }

        // Agent-initiated JSON-RPC request
        if let Some(rpc_req_id) = v.get("id") {
            if !method.is_empty() {
                if method == "session/request_permission" {
                    let outcome_val = if execution_mode_off {
                        json!({ "outcome": "cancelled" })
                    } else {
                        let options = v
                            .get("params")
                            .and_then(|p| p.get("options"))
                            .and_then(|o| o.as_array());
                        let chosen = options.and_then(|arr| {
                            arr.iter()
                                .find(|item| {
                                    item.get("kind").and_then(|k| k.as_str()) == Some("allow_once")
                                })
                                .or_else(|| {
                                    arr.iter().find(|item| {
                                        item.get("kind").and_then(|k| k.as_str())
                                            == Some("allow_always")
                                    })
                                })
                                .or_else(|| arr.first())
                                .and_then(|item| item.get("optionId").and_then(|id| id.as_str()))
                        });
                        if let Some(opt_id) = chosen {
                            json!({ "outcome": "selected", "optionId": opt_id })
                        } else {
                            json!({ "outcome": "cancelled" })
                        }
                    };
                    let _ = send_acp_jsonrpc(
                        &mut worker.stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": rpc_req_id,
                            "result": { "outcome": outcome_val }
                        }),
                    )
                    .await;
                } else {
                    let _ = send_acp_jsonrpc(
                        &mut worker.stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": rpc_req_id,
                            "error": { "code": -32601, "message": "Method not supported by client" }
                        }),
                    )
                    .await;
                }
            }
        }
    }

    if let Some(err) = prompt_err {
        kill_acp_worker(worker).await;
        return AcpTurnOutcome::Failed {
            err,
            emitted_any_chunk,
            reused_session,
            retryable: !timed_out && !safeguard_blocked,
        };
    }

    if !got_prompt_response {
        let status = tokio::time::timeout(Duration::from_millis(500), worker.child.wait())
            .await
            .ok()
            .and_then(|r| r.ok());
        let stderr_text = worker.recent_stderr();
        kill_acp_worker(worker).await;
        let detail = stderr_text.trim();
        let err = if let Some(st) = status {
            if !st.success() {
                if !detail.is_empty() {
                    format!("Antigravity ACP failed: {detail}")
                } else {
                    format!("Antigravity ACP exited with status {st}")
                }
            } else {
                "Antigravity ACP process ended unexpectedly".to_string()
            }
        } else if !detail.is_empty() {
            format!("Antigravity ACP failed: {detail}")
        } else {
            "Antigravity ACP process ended unexpectedly".to_string()
        };
        return AcpTurnOutcome::Failed {
            err,
            emitted_any_chunk,
            reused_session,
            retryable: true,
        };
    }

    AcpTurnOutcome::Completed {
        worker: Box::new(worker),
        session_id,
        prompt_chars: prompt_to_send.len(),
        response_chars,
    }
}

/// Streams a response from Antigravity via the warm `agy acp` process pool,
/// optionally reusing a live cached ACP session and sending only delta turns.
#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub async fn stream_antigravity_acp_with_session(
    system_prompt: &str,
    full_prompt: &str,
    model_override: Option<&str>,
    working_dir: Option<&str>,
    extra_dirs: &[String],
    settings: &AppSettings,
    session_request: Option<&AcpSessionRequest>,
    tx: &mpsc::Sender<Result<String, String>>,
) -> Result<(), String> {
    let Some(bin) = resolve_antigravity_cli(settings) else {
        return Err(
            "Antigravity CLI (`agy`) not found. Install Antigravity CLI and run `agy acp --login`."
                .to_string(),
        );
    };

    validate_explicit_working_dir(working_dir)?;

    let cwd = resolve_acp_working_dir(working_dir, settings);
    let perm_mode =
        roger_backend_models::models::normalize_antigravity_permission_mode(&settings.antigravity_permission_mode);
    let execution_mode_off = settings.execution_mode == "Off";
    let skip_permissions = perm_mode == "bypass" && !execution_mode_off;

    let mut added_dirs: HashSet<PathBuf> = HashSet::new();
    added_dirs.insert(cwd.clone());
    let mut sorted_extra_dirs: Vec<PathBuf> = Vec::new();
    for extra in extra_dirs {
        let trimmed = extra.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if p.is_dir() && added_dirs.insert(p.clone()) {
            sorted_extra_dirs.push(p);
        }
    }
    sorted_extra_dirs.sort();

    let pool_key = AcpPoolKey {
        bin_path: bin,
        cwd,
        perm_mode,
        skip_permissions,
        agent: settings.antigravity_agent.trim().to_string(),
        minimal_customizations: settings.antigravity_minimal_customizations,
        sorted_extra_dirs,
    };

    let desired_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(settings.antigravity_model.trim());

    let (worker, reused_worker) =
        match lease_acp_worker(&pool_key, session_request.map(|r| &r.key)).await {
            Some(w) => (w, true),
            None => (spawn_acp_worker(&pool_key).await?, false),
        };

    let first_outcome = run_acp_turn(
        worker,
        &pool_key,
        system_prompt,
        full_prompt,
        desired_model,
        execution_mode_off,
        session_request,
        true,
        tx,
    )
    .await;

    let final_outcome = match first_outcome {
        AcpTurnOutcome::Failed {
            err,
            emitted_any_chunk: false,
            reused_session,
            retryable: true,
        } if reused_worker || reused_session => {
            let fresh = spawn_acp_worker(&pool_key).await.map_err(|spawn_err| {
                format!("{err}; retry spawn failed: {spawn_err}")
            })?;
            run_acp_turn(
                fresh,
                &pool_key,
                system_prompt,
                full_prompt,
                desired_model,
                execution_mode_off,
                session_request,
                false,
                tx,
            )
            .await
        }
        other => other,
    };

    match final_outcome {
        AcpTurnOutcome::Completed {
            mut worker,
            session_id,
            prompt_chars,
            response_chars,
        } => {
            if let Some(req) = session_request {
                if let Some(last_turn) = req.history_turns.last() {
                    let fp = fingerprint_history_turns(&req.history_turns);
                    worker
                        .record_session(
                            req.key.clone(),
                            session_id,
                            last_turn.id.clone(),
                            fp,
                            prompt_chars,
                            response_chars,
                        )
                        .await;
                }
            }
            release_acp_worker(pool_key, *worker).await;
            Ok(())
        }
        AcpTurnOutcome::ClientCancelled => Ok(()),
        AcpTurnOutcome::Failed { err, .. } => Err(err),
    }
}

/// Spawns a background task to pre-warm 1 idle `agy acp` worker for the default pool key.
pub fn spawn_acp_prewarm(settings: AppSettings) {
    if std::env::var("ROGER_DISABLE_PREWARM").ok().as_deref() == Some("1") {
        return;
    }
    let Some(bin) = resolve_antigravity_cli(&settings) else {
        return;
    };

    let cwd = resolve_acp_working_dir(None, &settings);
    let perm_mode =
        roger_backend_models::models::normalize_antigravity_permission_mode(&settings.antigravity_permission_mode);
    let execution_mode_off = settings.execution_mode == "Off";
    let skip_permissions = perm_mode == "bypass" && !execution_mode_off;

    let pool_key = AcpPoolKey {
        bin_path: bin,
        cwd,
        perm_mode,
        skip_permissions,
        agent: settings.antigravity_agent.trim().to_string(),
        minimal_customizations: settings.antigravity_minimal_customizations,
        sorted_extra_dirs: Vec::new(),
    };

    tokio::spawn(async move {
        let already_warm = {
            let mut pool = acp_pool().lock().await;
            let _evicted = pool.prune_expired_and_dead();
            pool.idle.iter().any(|entry| entry.key == pool_key)
        };
        if already_warm {
            return;
        }
        if let Ok(worker) = spawn_acp_worker(&pool_key).await {
            release_acp_worker(pool_key, worker).await;
        }
    });
}

