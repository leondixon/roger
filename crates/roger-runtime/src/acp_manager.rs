use roger_db::{Database, PersistedAcpSession};
use roger_workspace::git_diff;
use roger_backend_models::llm;
use roger_backend_models::models::{
    normalize_acp_permission_mode, normalize_antigravity_permission_mode,
    normalize_claude_permission_mode, AgentConfig, AntigravityUsageResponse, AppSettings,
    ChatMessage, ContextWindowUsage, PermissionDecisionReq, PermissionOption,
    PermissionRequestEvent, PlanEntry, Project, ToolCallRecord,
};
use crate::process_tree::{self, ProcessSnapshot};
use crate::acp_transport::{
    extract_content_text, is_forbidden_injected_env_key, read_u64_field, AcpClientInitOptions,
    AcpSessionOpenRequest, AcpTransport, ChatMcpProfile, McpServerProvider, CONTROL_TIMEOUT_SECS,
    HANDSHAKE_TIMEOUT_SECS,
};
use crate::agent_registry::AgentRegistry;
use crate::build_team::{self, ClaudeBuilder};
use crate::engine_errors;
use crate::provider_limits::{self, ClaudeUsageUpdate, LimitObservation, LimitProvider};
use crate::providers;
use crate::reply_text::ReplyText;
use crate::secret_redactor::{SecretRedactor, StreamRedactor};
use roger_workspace::skills::{self, SkillInfo, SkillsResponse};
use roger_backend_models::events::{CoreEvent, CoreEventPublisher};
use chrono::Utc;
use ring::digest::{Context as DigestContext, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot, Mutex, Notify};
use uuid::Uuid;

const ANTIGRAVITY_USAGE_RECHECK: Duration = Duration::from_secs(120);
const PERMISSION_TIMEOUT_SECS: u64 = 300;
const CANCEL_GRACE_SECS: u64 = 5;
const COMPACTION_SILENCE_TIMEOUT_SECS: u64 = 10 * 60;
const MODEL_SILENCE_TIMEOUT_SECS: u64 = 15 * 60;
const RECONNECT_DELAYS_SECS: [u64; 6] = [2, 15, 30, 60, 120, 300];
const RECONNECT_PROMPT: &str = "The connection to the API dropped and your last reply was cut off. Continue from where you left off. If you had not started, answer the user's last message.";

// ============================================================================
// Scoped Agent Session Tokens
// ============================================================================

#[derive(Debug, Clone)]
pub struct SessionTokenInfo {
    pub token: String,
    pub chat_id: String,
    pub provider_id: String,
    pub workspace_dir: String,
}

pub fn session_token_hash(token: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, token.trim().as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Default)]
pub struct SessionTokenStore {
    tokens: Arc<RwLock<HashMap<String, SessionTokenInfo>>>,
    secrets: Arc<RwLock<HashMap<String, SecretRedactor>>>,
}

impl SessionTokenStore {
    pub fn new() -> Self {
        Self {
            tokens: Arc::new(RwLock::new(HashMap::new())),
            secrets: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    // why: never dropped on revoke, since a rotated value may still be in the agent's context.
    pub fn remember_secrets<'a>(
        &self,
        chat_id: &str,
        secrets: impl IntoIterator<Item = (&'a String, &'a String)>,
    ) {
        let mut guard = self.secrets.write().unwrap_or_else(PoisonError::into_inner);
        let known = guard.entry(chat_id.to_string()).or_default();
        *known = known.with(secrets);
    }

    pub fn redactor_for_chat(&self, chat_id: &str) -> SecretRedactor {
        self.secrets
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(chat_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn mint(&self, chat_id: &str, provider_id: &str, workspace_dir: &str) -> SessionTokenInfo {
        let mut bytes = [0u8; 24];
        let rng = SystemRandom::new();
        let token = if rng.fill(&mut bytes).is_ok() {
            let mut hex = String::with_capacity(5 + bytes.len() * 2);
            hex.push_str("clks_");
            for b in bytes {
                hex.push_str(&format!("{b:02x}"));
            }
            hex
        } else {
            format!("clks_{}", Uuid::new_v4().simple())
        };

        let info = SessionTokenInfo {
            token: token.clone(),
            chat_id: chat_id.to_string(),
            provider_id: provider_id.to_string(),
            workspace_dir: workspace_dir.to_string(),
        };

        if let Ok(mut guard) = self.tokens.write() {
            guard.insert(token, info.clone());
        }
        info
    }

    pub fn restore(&self, info: SessionTokenInfo) {
        let mut guard = self.tokens.write().unwrap_or_else(PoisonError::into_inner);
        guard.insert(info.token.clone(), info);
    }

    pub fn lookup(&self, token: &str) -> Option<SessionTokenInfo> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.tokens
            .read()
            .ok()
            .and_then(|g| g.get(trimmed).cloned())
    }

    pub fn tokens_for_chat_prefix(&self, prefix: &str) -> Vec<SessionTokenInfo> {
        let guard = self.tokens.read().unwrap_or_else(|e| e.into_inner());
        guard
            .values()
            .filter(|info| info.chat_id.starts_with(prefix))
            .cloned()
            .collect()
    }

    pub fn revoke_for_chat(&self, chat_id: &str) {
        if let Ok(mut guard) = self.tokens.write() {
            guard.retain(|_, info| info.chat_id != chat_id);
        }
    }
}

// ============================================================================
// ACP Stream Events & Turn Request
// ============================================================================

#[derive(Debug, Clone)]
pub enum AcpStreamEvent {
    Delta(String),
    Thought(String),
    ToolCall(ToolCallRecord),
    Plan(Vec<PlanEntry>),
    Usage(ContextWindowUsage),
    Error(String),
}

#[derive(Clone)]
pub struct AcpTurnRequest {
    pub chat_id: String,
    pub agent_id: String,
    pub model: Option<String>,
    pub project: Option<Project>,
    pub workspace_override: Option<PathBuf>,
    pub branch: Option<String>,
    pub extra_dirs: Vec<String>,
    pub history: Vec<ChatMessage>,
    pub context_block: String,
    pub settings: AppSettings,
    pub attachments_dir: PathBuf,
    pub env_overrides: BTreeMap<String, String>,
}

impl fmt::Debug for AcpTurnRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let env_keys: Vec<&str> = self.env_overrides.keys().map(String::as_str).collect();
        f.debug_struct("AcpTurnRequest")
            .field("chat_id", &self.chat_id)
            .field("agent_id", &self.agent_id)
            .field("model", &self.model)
            .field("workspace_override", &self.workspace_override)
            .field("branch", &self.branch)
            .field("env_override_keys", &env_keys)
            .finish_non_exhaustive()
    }
}

fn compute_env_fingerprint(env_overrides: &BTreeMap<String, String>) -> [u8; 32] {
    let mut ctx = DigestContext::new(&SHA256);
    for (k, v) in env_overrides {
        if is_forbidden_injected_env_key(k) {
            continue;
        }
        ctx.update(k.as_bytes());
        ctx.update(&[0]);
        ctx.update(v.as_bytes());
        ctx.update(&[0]);
    }
    let digest = ctx.finish();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

// ============================================================================
// Live ACP Session & Manager
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SessionKey {
    chat_id: String,
    agent_id: String,
    cwd: String,
}

pub fn is_decision_chat_id(chat_id: &str) -> bool {
    chat_id.starts_with("dchat_")
        || chat_id.starts_with("schat_")
        || chat_id.starts_with("aschat_")
}

pub const WAKEUP_SESSION_PREFIX: &str = "wakeup_";

pub fn is_wakeup_session_id(chat_id: &str) -> bool {
    chat_id.starts_with(WAKEUP_SESSION_PREFIX)
}

pub fn is_orchestrator_session(db: &Database, chat_id: &str) -> Result<bool, String> {
    if is_wakeup_session_id(chat_id) {
        return Ok(true);
    }
    Ok(db.get_chat(chat_id)?.is_some_and(|c| c.is_orchestrator))
}

// why: it only opens a card the user has to confirm, and ACP sends MCP permission requests without a read kind.
const CONFIRM_ONLY_CARD_TOOL: &str = "mcp__roger-integrations__workspace_repo_card";

// why: the adapter sets `name`; `title` is display text that a command could imitate.
fn is_confirm_only_card_call(tool_call: &Value) -> bool {
    tool_call.get("name").and_then(Value::as_str) == Some(CONFIRM_ONLY_CARD_TOOL)
}

pub fn is_readonly_permission_request(tc_kind: &str, title: &str) -> bool {
    let kind = tc_kind.trim().to_ascii_lowercase();
    if !matches!(kind.as_str(), "read" | "search" | "fetch" | "think") {
        return false;
    }
    let title_lower = title.trim().to_ascii_lowercase();
    const MUTATING_KEYWORDS: &[&str] = &[
        "write",
        "edit",
        "delete",
        "remove",
        "create file",
        "patch",
        "run command",
        "execute",
        "bash",
        "shell",
    ];
    !MUTATING_KEYWORDS.iter().any(|kw| title_lower.contains(kw))
}

pub fn resolve_effective_permission_mode(
    agent_cfg: &AgentConfig,
    settings: &AppSettings,
) -> (String, bool) {
    if settings.execution_mode.eq_ignore_ascii_case("Off") {
        return ("bypass".to_string(), true);
    }
    if agent_cfg.id == "agy" {
        let mode = normalize_antigravity_permission_mode(&settings.antigravity_permission_mode);
        let is_bypass = mode == "bypass";
        (mode, is_bypass)
    } else if agent_cfg.id == "claude" || agent_cfg.transport == "claude_cli" {
        let mode = normalize_claude_permission_mode(&settings.claude_permission_mode);
        let is_bypass = mode == "bypassPermissions";
        (mode, is_bypass)
    } else {
        let mode = normalize_acp_permission_mode(&settings.acp_permission_mode);
        let is_bypass = mode == "bypass";
        (mode, is_bypass)
    }
}

#[derive(Default)]
struct McpNoticeState {
    /// MCP startup notices and sign-in requests held back until a tool call needs their server.
    held_mcp_notices: Vec<HeldMcpNotice>,
    /// Servers whose notice the user has seen: a later sign-in request for one (after a
    /// Reconnect) shows at once.
    shown_mcp_servers: HashSet<String>,
    /// Shown sign-ins by elicitation id, to say so when the adapter reports one complete.
    shown_mcp_sign_ins: HashMap<String, String>,
}

impl McpNoticeState {
    /// Marks a held MCP notice as shown and returns `(transcript_text, optional_accept_reply)`.
    fn prepare_show_notice(&mut self, notice: HeldMcpNotice) -> (String, Option<Value>) {
        self.shown_mcp_servers.extend(notice.servers.iter().cloned());
        let reply = notice.sign_in.map(|sign_in| {
            if let Some(server) = notice.servers.first() {
                self.shown_mcp_sign_ins
                    .insert(sign_in.elicitation_id, server.clone());
            }
            json!({
                "jsonrpc": "2.0",
                "id": sign_in.rpc_id,
                "result": { "action": "accept" }
            })
        });
        (notice.text, reply)
    }

    /// Holds an `elicitation/create` for MCP sign-in, or returns it to show now when the user
    /// already saw its server's notice. Returns a decline JSON-RPC reply for any other elicitation.
    fn classify_elicitation(&mut self, msg: &Value) -> (Option<HeldMcpNotice>, Option<Value>) {
        let Some(rpc_id) = msg.get("id").cloned() else {
            return (None, None);
        };
        let params = msg.get("params").unwrap_or(&Value::Null);
        let Some(notice) = mcp_sign_in_of(params, rpc_id.clone()) else {
            return (
                None,
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "action": "decline" }
                })),
            );
        };
        if notice
            .servers
            .iter()
            .any(|s| self.shown_mcp_servers.contains(s))
        {
            return (Some(notice), None);
        }
        self.held_mcp_notices.push(notice);
        (None, None)
    }

    /// The adapter gave up on a sign-in (its OAuth flow timed out): keep a Reconnect-only
    /// notice in its place.
    fn cancel_held_sign_in(&mut self, params: &Value) {
        let Some(request_id) = params.get("requestId") else {
            return;
        };
        for notice in &mut self.held_mcp_notices {
            if notice
                .sign_in
                .as_ref()
                .is_some_and(|s| &s.rpc_id == request_id)
            {
                notice.sign_in = None;
                notice.text = mcp_needs_auth_markdown(&notice.servers[0]);
            }
        }
    }
}

struct LiveAcpSession {
    child: Child,
    transport: AcpTransport,
    session_id: String,
    allow_always: bool,
    sent_message_ids: HashSet<String>,
    current_model: String,
    current_effort: Option<String>,
    supports_config_model: bool,
    supports_config_effort: bool,
    current_permission_mode: String,
    skip_permissions: bool,
    last_context_size: Option<u64>,
    mcp_version: u64,
    mcp_profile: ChatMcpProfile,
    env_fingerprint: [u8; 32],
    builder: ClaudeBuilder,
    extra_dirs: Vec<String>,
    mcp_notices: McpNoticeState,
    token: String,
    resumable: bool,
    reopen_fell_back: bool,
    last_used: Instant,
}

impl LiveAcpSession {
    /// Shows a held MCP notice: accepts its sign-in request, if any, and returns its text.
    async fn show_mcp_notice(&mut self, notice: HeldMcpNotice) -> String {
        let (text, reply) = self.mcp_notices.prepare_show_notice(notice);
        if let Some(reply) = reply {
            let _ = self.transport.send_json(&reply).await;
        }
        text
    }

    /// Holds an `elicitation/create` for MCP sign-in, or returns it to show now when the user
    /// already saw its server's notice. Declines any other elicitation.
    async fn receive_elicitation(&mut self, msg: &Value) -> Option<HeldMcpNotice> {
        let (notice, decline) = self.mcp_notices.classify_elicitation(msg);
        if let Some(reply) = decline {
            let _ = self.transport.send_json(&reply).await;
        }
        notice
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

struct PendingPermission {
    event: PermissionRequestEvent,
    tx: oneshot::Sender<PermissionDecisionReq>,
}

fn redact_event(redactor: &SecretRedactor, event: &mut AcpStreamEvent) {
    match event {
        AcpStreamEvent::Delta(text)
        | AcpStreamEvent::Thought(text)
        | AcpStreamEvent::Error(text) => {
            redactor.redact_string(text);
        }
        AcpStreamEvent::ToolCall(call) => {
            redactor.redact_string(&mut call.title);
            for value in [&mut call.input, &mut call.output].into_iter().flatten() {
                redactor.redact_json(value);
            }
            if let Some(diff) = &mut call.diff {
                redactor.redact_string(diff);
            }
        }
        AcpStreamEvent::Plan(entries) => {
            for entry in entries {
                redactor.redact_string(&mut entry.content);
            }
        }
        AcpStreamEvent::Usage(_) => {}
    }
}

fn redact_permission(redactor: &SecretRedactor, event: &mut PermissionRequestEvent) {
    redactor.redact_string(&mut event.title);
    redactor.redact_string(&mut event.kind);
    for option in &mut event.options {
        redactor.redact_string(&mut option.name);
    }
}

async fn relay_redacted(
    secrets: SessionTokenStore,
    chat_id: String,
    mut rx: mpsc::Receiver<AcpStreamEvent>,
    tx: mpsc::Sender<AcpStreamEvent>,
) {
    let mut message = StreamRedactor::default();
    let mut thought = StreamRedactor::default();
    loop {
        let next = rx.recv().await;
        let finished = next.is_none();
        let redactor = secrets.redactor_for_chat(&chat_id);
        let ready = match next {
            Some(AcpStreamEvent::Delta(chunk)) => {
                let text = message.push(&redactor, chunk);
                [None, (!text.is_empty()).then_some(AcpStreamEvent::Delta(text)), None]
            }
            Some(AcpStreamEvent::Thought(chunk)) => {
                let text = thought.push(&redactor, chunk);
                [(!text.is_empty()).then_some(AcpStreamEvent::Thought(text)), None, None]
            }
            Some(usage @ AcpStreamEvent::Usage(_)) => [None, None, Some(usage)],
            mut boundary => {
                if let Some(event) = &mut boundary {
                    redact_event(&redactor, event);
                }
                let thought_tail = thought.flush(&redactor);
                let message_tail = message.flush(&redactor);
                [
                    (!thought_tail.is_empty()).then_some(AcpStreamEvent::Thought(thought_tail)),
                    (!message_tail.is_empty()).then_some(AcpStreamEvent::Delta(message_tail)),
                    boundary,
                ]
            }
        };
        for event in ready.into_iter().flatten() {
            if tx.send(event).await.is_err() {
                return;
            }
        }
        if finished {
            return;
        }
    }
}

type LiveSessions = HashMap<SessionKey, Arc<Mutex<LiveAcpSession>>>;

pub struct LockedSessions<'a> {
    manager: &'a AcpSessionManager,
    sessions: tokio::sync::MutexGuard<'a, LiveSessions>,
}

pub struct DetachedSessions(Vec<Arc<Mutex<LiveAcpSession>>>);

impl LockedSessions<'_> {
    pub fn idle_chats(&self, idle_for: Duration, now: Instant) -> Vec<String> {
        let chats: HashSet<&str> = self.sessions.keys().map(|k| k.chat_id.as_str()).collect();
        chats
            .into_iter()
            .filter(|chat_id| self.is_chat_idle(chat_id, idle_for, now))
            .map(str::to_string)
            .collect()
    }

    pub fn detach_if_idle(
        &mut self,
        chat_id: &str,
        idle_for: Duration,
        now: Instant,
    ) -> Option<DetachedSessions> {
        self.is_chat_idle(chat_id, idle_for, now)
            .then(|| self.detach(chat_id))
    }

    fn is_chat_idle(&self, chat_id: &str, idle_for: Duration, now: Instant) -> bool {
        let mut of_chat = self
            .sessions
            .iter()
            .filter(|(k, _)| k.chat_id == chat_id)
            .peekable();
        of_chat.peek().is_some()
            && of_chat.all(|(k, session)| self.manager.can_sleep(k, session, idle_for, now))
    }

    fn detach(&mut self, chat_id: &str) -> DetachedSessions {
        let keys: Vec<SessionKey> = self
            .sessions
            .keys()
            .filter(|k| k.chat_id == chat_id)
            .cloned()
            .collect();
        let removed: Vec<_> = keys
            .iter()
            .filter_map(|k| self.sessions.remove(k))
            .collect();
        // why: revoked before the lock is released, so a later turn's new token survives.
        if !removed.is_empty() {
            self.manager.session_tokens.revoke_for_chat(chat_id);
        }
        DetachedSessions(removed)
    }
}

type AvailableCommandsMap = Arc<RwLock<HashMap<(String, String), Vec<SkillInfo>>>>;
type CommandProbeLocksMap = Arc<Mutex<HashMap<(String, String), Arc<Mutex<()>>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnSilenceLimits {
    pub compaction: Duration,
    pub model_wait: Duration,
}

impl Default for TurnSilenceLimits {
    fn default() -> Self {
        Self {
            compaction: Duration::from_secs(COMPACTION_SILENCE_TIMEOUT_SECS),
            model_wait: Duration::from_secs(MODEL_SILENCE_TIMEOUT_SECS),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SilenceKind {
    Compaction,
    ModelWait,
}

struct OpenToolCall {
    record: ToolCallRecord,
    is_compaction: bool,
}

#[derive(Default)]
struct TurnSilenceTracker {
    open_calls: Vec<OpenToolCall>,
}

fn is_tool_call_open(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "pending" | "in_progress" | "running"
    )
}

fn is_compaction_tool_update(update: &Value) -> bool {
    update
        .pointer("/_meta/claudeCode/toolName")
        .and_then(Value::as_str)
        == Some("compact")
}

impl TurnSilenceTracker {
    fn observe_message_activity(&mut self) {
        self.open_calls.retain(|call| !call.is_compaction);
    }

    fn observe_tool_call(&mut self, update: &Value, tc: &ToolCallRecord) {
        let is_compaction = is_compaction_tool_update(update);
        if !is_compaction {
            let existing_compaction = self
                .open_calls
                .iter()
                .any(|call| call.record.id == tc.id && call.is_compaction);
            if !existing_compaction {
                self.open_calls.retain(|call| !call.is_compaction);
            }
        }

        if let Some(pos) = self.open_calls.iter().position(|c| c.record.id == tc.id) {
            if is_tool_call_open(&tc.status) {
                let entry = &mut self.open_calls[pos];
                entry.is_compaction |= is_compaction;
                if !tc.title.is_empty() && tc.title != "Tool call" {
                    entry.record.title = tc.title.clone();
                }
                if !tc.kind.is_empty() {
                    entry.record.kind = tc.kind.clone();
                }
                entry.record.status = tc.status.clone();
                if tc.input.is_some() {
                    entry.record.input = tc.input.clone();
                }
                if tc.output.is_some() {
                    entry.record.output = tc.output.clone();
                }
                if tc.diff.is_some() {
                    entry.record.diff = tc.diff.clone();
                }
            } else {
                self.open_calls.remove(pos);
            }
        } else if is_tool_call_open(&tc.status) {
            self.open_calls.push(OpenToolCall {
                record: tc.clone(),
                is_compaction,
            });
        }
    }

    fn clear(&mut self) {
        self.open_calls.clear();
    }

    fn current_limit(&self, limits: TurnSilenceLimits) -> Option<(SilenceKind, Duration)> {
        if self.open_calls.iter().any(|c| !c.is_compaction) {
            return None;
        }
        if self.open_calls.iter().any(|c| c.is_compaction) {
            return Some((SilenceKind::Compaction, limits.compaction));
        }
        Some((SilenceKind::ModelWait, limits.model_wait))
    }

    fn drain_open_as_failed(&mut self) -> Vec<ToolCallRecord> {
        self.open_calls
            .drain(..)
            .map(|mut open| {
                open.record.status = "failed".to_string();
                open.record
            })
            .collect()
    }
}

fn format_silence_duration(limit: Duration) -> String {
    let secs = limit.as_secs();
    if secs >= 60 && secs.is_multiple_of(60) {
        let mins = secs / 60;
        if mins == 1 {
            "1 minute".to_string()
        } else {
            format!("{mins} minutes")
        }
    } else if secs >= 1 {
        if secs == 1 {
            "1 second".to_string()
        } else {
            format!("{secs} seconds")
        }
    } else {
        format!("{} ms", limit.as_millis())
    }
}

fn format_silence_timeout_error(agent: &AgentConfig, kind: SilenceKind, limit: Duration) -> String {
    let name = engine_errors::engine_name(agent);
    let elapsed = format_silence_duration(limit);
    match kind {
        SilenceKind::Compaction => format!(
            "{name} stopped responding while compacting the conversation (no output for {elapsed}). Send a message to continue."
        ),
        SilenceKind::ModelWait => format!(
            "{name} stopped responding (no output for {elapsed}). Send a message to continue."
        ),
    }
}

#[derive(Clone)]
pub struct AcpSessionManager {
    db: Database,
    registry: AgentRegistry,
    mcp: Arc<dyn McpServerProvider>,
    session_tokens: SessionTokenStore,
    events: Arc<dyn CoreEventPublisher>,
    port: u16,
    sessions: Arc<Mutex<LiveSessions>>,
    /// Kept apart from `sessions` because a streaming turn holds its session lock throughout.
    child_pids: Arc<std::sync::Mutex<HashMap<SessionKey, u32>>>,
    pending_permissions: Arc<Mutex<HashMap<String, PendingPermission>>>,
    available_commands: AvailableCommandsMap,
    command_probe_locks: CommandProbeLocksMap,
    limits_changed: Arc<Notify>,
    runtime_env: Arc<RwLock<HashMap<String, String>>>,
    silence_limits: Arc<RwLock<TurnSilenceLimits>>,
}

impl AcpSessionManager {
    pub fn new(
        db: Database,
        registry: AgentRegistry,
        mcp: Arc<dyn McpServerProvider>,
        session_tokens: SessionTokenStore,
        events: Arc<dyn CoreEventPublisher>,
        port: u16,
    ) -> Self {
        Self {
            db,
            registry,
            mcp,
            session_tokens,
            events,
            port,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            child_pids: Arc::new(std::sync::Mutex::new(HashMap::new())),
            pending_permissions: Arc::new(Mutex::new(HashMap::new())),
            available_commands: Arc::new(RwLock::new(HashMap::new())),
            command_probe_locks: Arc::new(Mutex::new(HashMap::new())),
            limits_changed: Arc::new(Notify::new()),
            runtime_env: Arc::new(RwLock::new(HashMap::new())),
            silence_limits: Arc::new(RwLock::new(TurnSilenceLimits::default())),
        }
    }

    pub fn set_silence_limits(&self, limits: TurnSilenceLimits) {
        *self
            .silence_limits
            .write()
            .unwrap_or_else(PoisonError::into_inner) = limits;
    }

    fn silence_limits(&self) -> TurnSilenceLimits {
        *self
            .silence_limits
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_runtime_env(&self, name: impl Into<String>, value: impl Into<String>) {
        if let Ok(mut guard) = self.runtime_env.write() {
            guard.insert(name.into(), value.into());
        }
    }

    pub fn runtime_env_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .runtime_env
            .read()
            .map(|g| g.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    pub fn runtime_env_snapshot(&self) -> HashMap<String, String> {
        self.runtime_env
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn redactor_for_chat(&self, chat_id: &str) -> SecretRedactor {
        self.session_tokens.redactor_for_chat(chat_id)
    }

    pub async fn detach_idle_chat(&self, chat_id: &str) {
        let mut locked = self.lock_sessions().await;
        let _ = locked.detach_if_idle(chat_id, Duration::ZERO, Instant::now());
    }

    pub fn limits_changed(&self) -> Arc<Notify> {
        self.limits_changed.clone()
    }

    pub fn observe_limits(&self, provider: LimitProvider, obs: &LimitObservation) {
        match provider_limits::apply(&self.db, provider, obs) {
            Ok(true) => self.limits_changed.notify_one(),
            Ok(false) => {}
            Err(e) => eprintln!("[provider-limits] cannot save {provider:?} limits: {e}"),
        }
    }

    pub async fn fetch_antigravity_usage(
        &self,
        settings: &AppSettings,
        force_refresh: bool,
    ) -> AntigravityUsageResponse {
        let (usage, fresh) = providers::fetch_antigravity_usage(settings, force_refresh).await;
        if fresh {
            self.observe_limits(
                LimitProvider::Antigravity,
                &provider_limits::observe_antigravity(&usage, 0.0),
            );
        }
        usage
    }

    async fn observe_antigravity_quota_error(&self, settings: &AppSettings, error: &Value) {
        let (usage, _) = providers::fetch_antigravity_usage(settings, true).await;
        let mut obs = provider_limits::observe_antigravity(
            &usage,
            provider_limits::ANTIGRAVITY_QUOTA_ERROR_THRESHOLD,
        );
        if obs.is_empty() {
            obs = provider_limits::observe_unverified_antigravity_error(error);
        }
        self.observe_limits(LimitProvider::Antigravity, &obs);
    }

    fn refresh_stale_antigravity_usage(&self, settings: AppSettings) {
        let manager = self.clone();
        tokio::spawn(async move {
            let stale = providers::antigravity_usage_age()
                .await
                .is_none_or(|age| age > ANTIGRAVITY_USAGE_RECHECK);
            if stale {
                manager.fetch_antigravity_usage(&settings, true).await;
            }
        });
    }

    fn record_available_commands(&self, agent_id: &str, cwd: &str, update: &Value) -> Vec<SkillInfo> {
        let parsed = skills::parse_available_commands(update);
        if let Ok(mut guard) = self.available_commands.write() {
            guard.insert((agent_id.to_string(), cwd.to_string()), parsed.clone());
        }
        self.events.publish_core(CoreEvent::SkillsUpdated {
            agent_id: agent_id.to_string(),
            workspace_dir: cwd.to_string(),
            skills: parsed.clone(),
        });
        parsed
    }

    pub async fn get_available_commands(
        &self,
        agent_id: Option<&str>,
        cwd: &Path,
        settings: &AppSettings,
        refresh: bool,
    ) -> SkillsResponse {
        let resolved_id = agent_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("agy");
        let Some(agent_cfg) = self
            .registry
            .get(resolved_id)
            .or_else(|| self.registry.get("agy"))
        else {
            return SkillsResponse {
                skills: Vec::new(),
                workspace_dir: Some(cwd.to_string_lossy().to_string()),
            };
        };

        let cwd_str = cwd.to_string_lossy().to_string();
        if agent_cfg.transport != "acp" || !agent_cfg.enabled {
            return SkillsResponse {
                skills: Vec::new(),
                workspace_dir: Some(cwd_str),
            };
        }

        let cache_key = (agent_cfg.id.clone(), cwd_str.clone());
        if !refresh {
            if let Ok(guard) = self.available_commands.read() {
                if let Some(cached) = guard.get(&cache_key) {
                    return SkillsResponse {
                        skills: cached.clone(),
                        workspace_dir: Some(cwd_str),
                    };
                }
            }
        }

        let probe_lock = {
            let mut locks = self.command_probe_locks.lock().await;
            locks
                .entry(cache_key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _probe_guard = probe_lock.lock().await;

        if !refresh {
            if let Ok(guard) = self.available_commands.read() {
                if let Some(cached) = guard.get(&cache_key) {
                    return SkillsResponse {
                        skills: cached.clone(),
                        workspace_dir: Some(cwd_str),
                    };
                }
            }
        }

        let probed = match self.probe_available_commands(&agent_cfg, cwd, settings).await {
            Ok(cmds) => {
                if let Ok(mut guard) = self.available_commands.write() {
                    guard.insert(cache_key, cmds.clone());
                }
                cmds
            }
            Err(_) => Vec::new(),
        };

        SkillsResponse {
            skills: probed,
            workspace_dir: Some(cwd_str),
        }
    }

    async fn probe_available_commands(
        &self,
        agent_cfg: &AgentConfig,
        cwd: &Path,
        settings: &AppSettings,
    ) -> Result<Vec<SkillInfo>, String> {
        let bin = AgentRegistry::resolve_command(agent_cfg, settings).ok_or_else(|| {
            format!(
                "Agent '{}' binary '{}' could not be found in PATH",
                agent_cfg.name, agent_cfg.command
            )
        })?;

        let cwd_str = cwd.to_string_lossy().to_string();
        let mut cmd = AgentRegistry::command_for(agent_cfg, settings, &bin);
        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .envs(&agent_cfg.env);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn ACP probe for '{}': {e}", agent_cfg.id))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "ACP probe stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ACP probe stdout unavailable".to_string())?;

        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut err_lines = BufReader::new(stderr).lines();
                while let Ok(Some(_)) = err_lines.next_line().await {}
            });
        }

        let mut transport = AcpTransport::new(stdin, stdout);

        transport
            .send_request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {
                        "fs": { "readTextFile": false, "writeTextFile": false },
                        "terminal": false
                    },
                    "clientInfo": {
                        "name": "roger",
                        "version": "0.1.0"
                    }
                }),
            )
            .await?;

        let session_new_id = transport
            .send_request(
                "session/new",
                json!({
                    "cwd": cwd_str,
                    "mcpServers": []
                }),
            )
            .await?;

        let mut discovered: Option<Vec<SkillInfo>> = None;
        let mut session_new_done = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);

        loop {
            let wait_until = if session_new_done {
                let post_session = tokio::time::Instant::now() + Duration::from_secs(4);
                std::cmp::min(deadline, post_session)
            } else {
                deadline
            };

            let next = tokio::time::timeout_at(wait_until, transport.stdout_mut().next_line()).await;
            let Ok(Ok(Some(line))) = next else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };

            if msg.get("id").and_then(Value::as_u64) == Some(session_new_id)
                && msg.get("method").is_none()
            {
                if msg.get("error").is_some() {
                    break;
                }
                session_new_done = true;
                if discovered.is_some() {
                    break;
                }
                continue;
            }

            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                let params = msg.get("params").unwrap_or(&Value::Null);
                let update = params.get("update").unwrap_or(params);
                if update.get("sessionUpdate").and_then(Value::as_str)
                    == Some("available_commands_update")
                {
                    discovered = Some(skills::parse_available_commands(update));
                    break;
                }
            }
        }

        let _ = child.kill().await;
        Ok(discovered.unwrap_or_default())
    }

    async fn record_and_publish_claude_usage(&self, update: ClaudeUsageUpdate) {
        self.observe_limits(LimitProvider::Claude, &update.limits);
        let Some(mut usage) = update.usage else {
            return;
        };
        if update.partial {
            if let Some(held) = self.held_claude_usage().await {
                usage = providers::overlay_claude_usage(held, usage);
            }
        }
        providers::record_claude_usage(usage.clone()).await;
        let _ = self.db.save_cached_claude_usage(&usage);
        self.events.publish_core(CoreEvent::ClaudeUsageUpdated(usage));
    }

    async fn held_claude_usage(&self) -> Option<AntigravityUsageResponse> {
        match providers::get_cached_claude_usage(None).await {
            Some(usage) => Some(usage),
            None => self
                .db
                .get_cached_claude_usage()
                .ok()
                .flatten()
                .and_then(|u| providers::prune_expired_usage(&u)),
        }
    }

    pub async fn fetch_claude_usage(
        &self,
        settings: &AppSettings,
        force_refresh: bool,
    ) -> AntigravityUsageResponse {
        if !force_refresh {
            if let Some(cached) =
                providers::get_cached_claude_usage(Some(Duration::from_secs(60))).await
            {
                return cached;
            }
        }

        // 1. Try querying an idle live `claude` ACP session via `quota/status`
        let claude_sessions: Vec<(String, Arc<Mutex<LiveAcpSession>>)> = {
            let guard = self.sessions.lock().await;
            guard
                .iter()
                .filter(|(k, _)| k.agent_id == "claude")
                .map(|(k, v)| (k.cwd.clone(), v.clone()))
                .collect()
        };

        for (cwd_str, sess_arc) in claude_sessions {
            let Ok(mut session) = sess_arc.try_lock() else {
                continue;
            };
            if !session.is_alive() {
                continue;
            }
            if let Ok(rpc_id) = session
                .transport
                .send_request("quota/status", json!({}))
                .await
            {
                if let Ok(resp) = self
                    .read_until_response(
                        &mut session,
                        rpc_id,
                        Duration::from_secs(6),
                        "claude",
                        &cwd_str,
                    )
                    .await
                {
                    let update = ClaudeUsageUpdate::from_pools(&resp);
                    let usage = update.usage.clone();
                    self.record_and_publish_claude_usage(update).await;
                    if let Some(usage) = usage {
                        return usage;
                    }
                }
            }
        }

        // 2. Check existing in-memory or persisted DB snapshot before spawning a probe
        let fallback_cached = self.held_claude_usage().await;

        if !force_refresh {
            if let Some(cached) = fallback_cached {
                providers::record_claude_usage(cached.clone()).await;
                return cached;
            }
        }

        // 3. Probe `claude-agent-acp` `quota/status` (returns live pools when account has profile scope)
        let probed = match providers::probe_claude_acp_usage(settings).await {
            Ok(update) => {
                let usage = update.usage.clone();
                self.record_and_publish_claude_usage(update).await;
                Ok(usage)
            }
            Err(e) => Err(e),
        };
        match probed {
            Ok(Some(usage)) => usage,
            Ok(None) => {
                if let Some(cached) = fallback_cached {
                    providers::record_claude_usage(cached.clone()).await;
                    return cached;
                }
                AntigravityUsageResponse {
                    available: false,
                    description: Some(
                        "Send a message with Claude to sync live usage.".to_string(),
                    ),
                    groups: vec![],
                    fetched_at: Utc::now().to_rfc3339(),
                    error: None,
                }
            }
            Err(err) => {
                if let Some(cached) = fallback_cached {
                    providers::record_claude_usage(cached.clone()).await;
                    return cached;
                }
                AntigravityUsageResponse {
                    available: false,
                    description: None,
                    groups: vec![],
                    fetched_at: Utc::now().to_rfc3339(),
                    error: Some(err),
                }
            }
        }
    }

    async fn apply_model_and_effort(
        &self,
        session: &mut LiveAcpSession,
        agent_cfg: &AgentConfig,
        cwd_str: &str,
        requested_model: &str,
    ) {
        let trimmed = requested_model.trim();
        if trimmed.is_empty() {
            return;
        }
        let sid = session.session_id.clone();

        if agent_cfg.id == "claude" || session.supports_config_effort {
            let (wire_model, desired_effort) = providers::split_claude_model_and_effort(trimmed);

            if !wire_model.is_empty() && wire_model != session.current_model {
                let supports_config_model = session.supports_config_model;
                if let Ok(updated_cfg) = session
                    .transport
                    .set_model(
                        &sid,
                        &wire_model,
                        supports_config_model,
                        Duration::from_secs(CONTROL_TIMEOUT_SECS),
                        |val| {
                            let (reply, claude_update) = self.process_idle_message(
                                val,
                                &agent_cfg.id,
                                cwd_str,
                                &mut session.last_context_size,
                                &mut session.mcp_notices,
                            );
                            async move {
                                if let Some(u) = claude_update {
                                    self.record_and_publish_claude_usage(u).await;
                                }
                                reply
                            }
                        },
                    )
                    .await
                {
                    if updated_cfg.current_effort.is_some() {
                        session.current_effort = updated_cfg.current_effort;
                    }
                }
                session.current_model = wire_model;
            }

            if let Some(eff) = desired_effort {
                if session.supports_config_effort
                    && session.current_effort.as_deref() != Some(eff.as_str())
                {
                    let _ = session
                        .transport
                        .set_effort(
                            &sid,
                            &eff,
                            Duration::from_secs(CONTROL_TIMEOUT_SECS),
                            |val| {
                                let (reply, claude_update) = self.process_idle_message(
                                    val,
                                    &agent_cfg.id,
                                    cwd_str,
                                    &mut session.last_context_size,
                                    &mut session.mcp_notices,
                                );
                                async move {
                                    if let Some(u) = claude_update {
                                        self.record_and_publish_claude_usage(u).await;
                                    }
                                    reply
                                }
                            },
                        )
                        .await;
                    session.current_effort = Some(eff);
                }
            }
        } else if trimmed != session.current_model {
            let _ = session
                .transport
                .set_model(
                    &sid,
                    trimmed,
                    false,
                    Duration::from_secs(CONTROL_TIMEOUT_SECS),
                    |val| {
                        let (reply, claude_update) = self.process_idle_message(
                            val,
                            &agent_cfg.id,
                            cwd_str,
                            &mut session.last_context_size,
                            &mut session.mcp_notices,
                        );
                        async move {
                            if let Some(u) = claude_update {
                                self.record_and_publish_claude_usage(u).await;
                            }
                            reply
                        }
                    },
                )
                .await;
            session.current_model = trimmed.to_string();
        }
    }

    pub async fn list_pending_permissions(&self) -> Vec<PermissionRequestEvent> {
        let guard = self.pending_permissions.lock().await;
        let mut list: Vec<PermissionRequestEvent> =
            guard.values().map(|p| p.event.clone()).collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        list
    }

    /// A permission card with no agent behind it, for a sandbox's demo threads.
    pub async fn hold_demo_permission(
        &self,
        event: PermissionRequestEvent,
    ) -> oneshot::Receiver<PermissionDecisionReq> {
        let (tx, rx) = oneshot::channel();
        self.pending_permissions.lock().await.insert(
            event.id.clone(),
            PendingPermission {
                event: event.clone(),
                tx,
            },
        );
        self.events.publish_core(CoreEvent::PermissionRequested(event));
        rx
    }

    pub async fn resolve_permission(
        &self,
        id: &str,
        decision: PermissionDecisionReq,
    ) -> Result<PermissionRequestEvent, String> {
        let pending = {
            let mut guard = self.pending_permissions.lock().await;
            guard.remove(id)
        };
        let Some(entry) = pending else {
            return Err(format!("No pending permission request found for id '{id}'"));
        };
        let ev = entry.event.clone();
        let _ = entry.tx.send(decision);
        Ok(ev)
    }

    pub async fn evict_chat_sessions(&self, chat_id: &str) -> usize {
        let removed: Vec<Arc<Mutex<LiveAcpSession>>> = {
            let mut guard = self.sessions.lock().await;
            let keys: Vec<SessionKey> = guard
                .keys()
                .filter(|k| k.chat_id == chat_id)
                .cloned()
                .collect();
            let mut list = Vec::new();
            for k in keys {
                if let Some(sess) = guard.remove(&k) {
                    list.push(sess);
                }
            }
            list
        };
        let count = removed.len();
        for sess in removed {
            let mut guard = sess.lock().await;
            let _ = guard.child.kill().await;
        }
        let db_removed = self.db.delete_acp_sessions_for_chat(chat_id).unwrap_or(0);
        self.session_tokens.revoke_for_chat(chat_id);
        if let Ok(mut pids) = self.child_pids.lock() {
            pids.retain(|k, _| k.chat_id != chat_id);
        }
        count.max(db_removed)
    }

    /// Evicts idle cached ACP subprocesses for a given `agent_id` (e.g. after updating the CLI)
    /// without interrupting any actively streaming session and while preserving persisted session
    /// IDs so the next turn resumes cleanly on the updated binary.
    pub async fn evict_idle_agent_sessions(&self, agent_id: &str) -> usize {
        let idle_sessions: Vec<Arc<Mutex<LiveAcpSession>>> = {
            let mut guard = self.sessions.lock().await;
            let keys: Vec<SessionKey> = guard
                .iter()
                .filter(|(k, sess)| k.agent_id == agent_id && sess.try_lock().is_ok())
                .map(|(k, _)| k.clone())
                .collect();
            let mut list = Vec::new();
            for k in keys {
                if let Some(sess) = guard.remove(&k) {
                    list.push(sess);
                }
            }
            list
        };
        let count = idle_sessions.len();
        for sess in idle_sessions {
            let mut guard = sess.lock().await;
            let _ = guard.child.kill().await;
        }
        count
    }

    /// Processes running below the chat's live agent.
    pub async fn snapshot_chat_processes(&self, chat_id: &str) -> ProcessSnapshot {
        let keys: Vec<SessionKey> = self
            .sessions
            .lock()
            .await
            .keys()
            .filter(|k| k.chat_id == chat_id)
            .cloned()
            .collect();
        let pids: Vec<u32> = match self.child_pids.lock() {
            Ok(pids) => keys.iter().filter_map(|k| pids.get(k).copied()).collect(),
            Err(_) => Vec::new(),
        };
        let mut snapshot = process_tree::snapshot_descendants(&pids).await;
        snapshot.include_tagged(chat_id).await;
        snapshot
    }

    /// Kills the chat's live agent and what it left running. The persisted ACP session id stays,
    /// so the next turn resumes the conversation.
    pub async fn terminate_chat_processes(&self, chat_id: &str, snapshot: ProcessSnapshot) {
        let detached = self.lock_sessions().await.detach(chat_id);
        self.terminate_detached(detached, snapshot).await;
    }

    pub async fn lock_sessions(&self) -> LockedSessions<'_> {
        LockedSessions {
            manager: self,
            sessions: self.sessions.lock().await,
        }
    }

    pub async fn terminate_detached(&self, detached: DetachedSessions, snapshot: ProcessSnapshot) {
        snapshot.terminate().await;
        for sess in detached.0 {
            // A turn that ignored cancellation still holds the lock; `kill_on_drop` covers it.
            if let Ok(mut guard) = sess.try_lock() {
                let _ = guard.child.kill().await;
            }
        }
    }

    fn can_sleep(
        &self,
        key: &SessionKey,
        session: &Arc<Mutex<LiveAcpSession>>,
        idle_for: Duration,
        now: Instant,
    ) -> bool {
        // why: a turn clones the handle under the sessions lock, so a sole owner has no turn.
        if Arc::strong_count(session) > 1 {
            return false;
        }
        let Ok(session) = session.try_lock() else {
            return false;
        };
        if !session.resumable || now.saturating_duration_since(session.last_used) < idle_for {
            return false;
        }
        let agent_id = key
            .agent_id
            .strip_prefix("orchestration:")
            .unwrap_or(&key.agent_id);
        match self.db.get_acp_session(&key.chat_id, agent_id, &key.cwd) {
            Ok(persisted) => persisted.is_some_and(|p| !p.session_id.trim().is_empty()),
            Err(e) => {
                eprintln!(
                    "[acp] keeping {} awake, its saved session is unreadable: {e}",
                    key.chat_id
                );
                false
            }
        }
    }

    pub async fn live_chat_ids(&self) -> Vec<String> {
        let sessions = self.sessions.lock().await;
        sessions.keys().map(|k| k.chat_id.clone()).collect()
    }

    pub async fn get_live_session_id(
        &self,
        chat_id: &str,
        agent_id: &str,
        cwd: &str,
    ) -> Option<String> {
        let key = SessionKey {
            chat_id: chat_id.to_string(),
            agent_id: agent_id.to_string(),
            cwd: cwd.to_string(),
        };
        let sess_arc = self.sessions.lock().await.get(&key).cloned()?;
        let guard = sess_arc.lock().await;
        Some(guard.session_id.clone())
    }

    fn resolve_workspace_dir(
        workspace_override: Option<&Path>,
        project: Option<&Project>,
        settings: &AppSettings,
    ) -> PathBuf {
        if let Some(wt) = workspace_override {
            if wt.is_dir() {
                return wt.to_path_buf();
            }
        }
        if let Some(p) = project {
            let trimmed = p.path.trim();
            if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
                return PathBuf::from(trimmed);
            }
        }
        let configured = settings.antigravity_working_dir.trim();
        if !configured.is_empty() && Path::new(configured).is_dir() {
            return PathBuf::from(configured);
        }
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    pub async fn stream_turn(
        &self,
        req: AcpTurnRequest,
        tx: mpsc::Sender<AcpStreamEvent>,
        cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        self.stream_turn_with_recap(req, None, tx, cancel_rx).await
    }

    pub async fn stream_turn_with_recap(
        &self,
        req: AcpTurnRequest,
        fallback_recap: Option<String>,
        tx: mpsc::Sender<AcpStreamEvent>,
        cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let chat_id = req.chat_id.clone();
        self.session_tokens
            .remember_secrets(&chat_id, &req.env_overrides);
        let (raw_tx, raw_rx) = mpsc::channel(64);
        // why: a task of its own, so held text still reaches `tx` if the turn is dropped.
        let relay = tokio::spawn(relay_redacted(
            self.session_tokens.clone(),
            chat_id.clone(),
            raw_rx,
            tx,
        ));
        let result = self.run_turn(req, fallback_recap, raw_tx, cancel_rx).await;
        relay
            .await
            .map_err(|e| format!("Agent output relay failed: {e}"))?;
        result.map_err(|e| self.redactor_for_chat(&chat_id).redact(&e).into_owned())
    }

    async fn run_turn(
        &self,
        req: AcpTurnRequest,
        fallback_recap: Option<String>,
        tx: mpsc::Sender<AcpStreamEvent>,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let is_orchestration = req.agent_id.eq_ignore_ascii_case("orchestration");
        let resolved_agent_id = if is_orchestration {
            let main = req.settings.orchestration_hard_agent.trim();
            if main.is_empty() { "claude" } else { main }
        } else {
            req.agent_id.as_str()
        };

        let agent_cfg = self
            .registry
            .get(resolved_agent_id)
            .or_else(|| {
                if resolved_agent_id == "claude-cli" {
                    self.registry.get("claude")
                } else {
                    None
                }
            })
            .or_else(|| self.registry.get("agy"))
            .ok_or_else(|| format!("Unknown agent '{}'", resolved_agent_id))?;

        if !agent_cfg.enabled {
            return Err(format!("Agent '{}' is disabled", agent_cfg.name));
        }

        let cwd_path = Self::resolve_workspace_dir(
            req.workspace_override.as_deref(),
            req.project.as_ref(),
            &req.settings,
        );
        let cwd_str = cwd_path.to_string_lossy().to_string();

        // Fallback transport: direct headless Claude CLI (`claude -p`)
        if agent_cfg.transport == "claude_cli" {
            return self
                .stream_claude_cli_turn(req, &agent_cfg.default_model, &cwd_path, tx, cancel_rx)
                .await;
        }

        let session_agent_key = if is_orchestration {
            format!("orchestration:{}", agent_cfg.id)
        } else {
            agent_cfg.id.clone()
        };
        let key = SessionKey {
            chat_id: req.chat_id.clone(),
            agent_id: session_agent_key,
            cwd: cwd_str.clone(),
        };

        let effective_model = if is_orchestration {
            let main_model = req.settings.orchestration_hard_model.trim();
            if !main_model.is_empty() {
                main_model.to_string()
            } else {
                agent_cfg.default_model.clone()
            }
        } else {
            req.model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| agent_cfg.default_model.clone())
        };
        let effective_model = roger_backend_models::sandbox_env::sandbox_model_override()
            .map(str::to_string)
            .unwrap_or(effective_model);
        let team_model = if is_orchestration { "" } else { effective_model.as_str() };
        let builder = build_team::claude_builder_for(team_model, None);
        let team_model = team_model.to_string();
        let effective_model = build_team::lead_model(&effective_model);
        let orchestration_note = if is_orchestration {
            Some(build_orchestration_note(&agent_cfg.id, &effective_model, &req.settings))
        } else {
            None
        };

        let is_decision_chat = is_decision_chat_id(&req.chat_id);
        let skips_diff = is_decision_chat || is_wakeup_session_id(&req.chat_id);
        let (effective_mode, mut is_bypass) =
            resolve_effective_permission_mode(&agent_cfg, &req.settings);
        if is_decision_chat {
            is_bypass = false;
        }

        let current_mcp_version = self.mcp.version();
        let desired_mcp_profile = self.resolve_chat_mcp_profile(&req.chat_id);
        let normalized_extra_dirs = normalize_extra_dirs(&req.extra_dirs);
        let desired_env_fingerprint = compute_env_fingerprint(&req.env_overrides);
        let mut final_turn_result: Result<(), String> = Ok(());
        let mut final_quota_error: Option<Value> = None;

        for attempt in 0..2 {
            let session_arc = {
                let existing = self.sessions.lock().await.get(&key).cloned();
                let mut reuse = None;
                if let Some(arc) = existing {
                    let can_reuse = {
                        let mut guard = arc.lock().await;
                        let alive = guard.is_alive();
                        let flag_matches =
                            agent_cfg.id != "agy" || guard.skip_permissions == is_bypass;
                        let mcp_matches = guard.mcp_version == current_mcp_version;
                        let profile_matches = guard.mcp_profile == desired_mcp_profile;
                        let builder_matches =
                            build_team::builder_allows_reuse(&team_model, &guard.builder);
                        let extra_dirs_matches = guard.extra_dirs == normalized_extra_dirs;
                        let env_matches = guard.env_fingerprint == desired_env_fingerprint;
                        if alive
                            && flag_matches
                            && mcp_matches
                            && profile_matches
                            && builder_matches
                            && extra_dirs_matches
                            && env_matches
                        {
                            true
                        } else {
                            let _ = guard.child.kill().await;
                            false
                        }
                    };
                    if can_reuse {
                        reuse = Some(arc);
                    } else {
                        self.sessions.lock().await.remove(&key);
                    }
                }
                if let Some(arc) = reuse {
                    arc
                } else {
                    let spawned = self
                        .spawn_session(
                            &agent_cfg,
                            &req.chat_id,
                            &cwd_path,
                            &effective_model,
                            &req.settings,
                            desired_mcp_profile,
                            is_orchestration,
                            builder.clone(),
                            &normalized_extra_dirs,
                            &req.env_overrides,
                        )
                        .await?;
                    if let (Some(pid), Ok(mut pids)) = (spawned.child.id(), self.child_pids.lock())
                    {
                        pids.insert(key.clone(), pid);
                    }
                    let arc = Arc::new(Mutex::new(spawned));
                    self.sessions.lock().await.insert(key.clone(), arc.clone());
                    arc
                }
            };

            let mut session = session_arc.lock().await;
            session.last_used = Instant::now();

            if session.current_permission_mode != effective_mode {
                if !(agent_cfg.id == "agy" && is_bypass) {
                    let s = &mut *session;
                    let sid = s.session_id.clone();
                    let _ = s
                        .transport
                        .set_mode(
                            &sid,
                            &effective_mode,
                            Duration::from_secs(CONTROL_TIMEOUT_SECS),
                            |val| {
                                let (reply, claude_update) = self.process_idle_message(
                                    val,
                                    &agent_cfg.id,
                                    &cwd_str,
                                    &mut s.last_context_size,
                                    &mut s.mcp_notices,
                                );
                                async move {
                                    if let Some(u) = claude_update {
                                        self.record_and_publish_claude_usage(u).await;
                                    }
                                    reply
                                }
                            },
                        )
                        .await;
                }
                session.current_permission_mode = effective_mode.clone();
                session.skip_permissions = is_bypass;
            }

            self.apply_model_and_effort(&mut session, &agent_cfg, &cwd_str, &effective_model)
                .await;

            let include_recap = session.reopen_fell_back;
            session.reopen_fell_back = false;
            let effective_recap = if include_recap {
                fallback_recap
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            } else {
                None
            };

            let base_prompt = build_acp_prompt(
                &req.history,
                &session.sent_message_ids,
                &effective_model,
                &req.context_block,
                &req.attachments_dir,
                req.project.as_ref(),
                &cwd_path,
                req.branch.as_deref(),
                orchestration_note.as_deref(),
            );
            let prompt_text = match effective_recap {
                Some(recap) if !base_prompt.trim().is_empty() => format!("{recap}\n\n{base_prompt}"),
                Some(recap) => recap.to_string(),
                None => base_prompt,
            };

            let sid = session.session_id.clone();
            let mut prompt_rpc_id = session.transport.send_prompt(&sid, &prompt_text).await?;

            let mut turn_result: Result<(), String> = Ok(());
            let mut safeguard_blocked = false;
            let mut saw_error_or_eof = false;
            let mut timed_out: Option<(SilenceKind, Duration)> = None;
            let mut silence = TurnSilenceTracker::default();
            let silence_limits = self.silence_limits();
            let mut cancelled = false;
            let mut cancel_deadline: Option<tokio::time::Instant> = None;
            let mut emitted_turn_usage = false;
            let mut quota_error: Option<Value> = None;
            let mut emitted_any_delta = false;
            let mut reply_text = ReplyText::default();
            let mut emitted_any_activity = false;
            let mut denied_decision_chat_permission = false;
            let mut recovered_permission_denial = false;
            let mut recovered_empty_turn = false;
            let mut reconnects = 0;

        loop {
            let next_line = if cancelled {
                let deadline = cancel_deadline
                    .unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(CANCEL_GRACE_SECS));
                match tokio::time::timeout_at(deadline, session.transport.stdout_mut().next_line()).await {
                    Ok(res) => res,
                    Err(_) => {
                        // Agent did not finish cancelling within grace window; recycle process
                        // while still keeping the persisted session_id so the next turn resumes.
                        saw_error_or_eof = true;
                        break;
                    }
                }
            } else if let Some((kind, limit)) = silence.current_limit(silence_limits) {
                tokio::select! {
                    _ = &mut cancel_rx => {
                        cancelled = true;
                        cancel_deadline = Some(
                            tokio::time::Instant::now() + Duration::from_secs(CANCEL_GRACE_SECS)
                        );
                        let cancel_sid = session.session_id.clone();
                        if session.transport.send_cancel(&cancel_sid).await.is_err() {
                            saw_error_or_eof = true;
                            break;
                        }
                        continue;
                    }
                    res = tokio::time::timeout(limit, session.transport.stdout_mut().next_line()) => {
                        match res {
                            Ok(line_res) => line_res,
                            Err(_) => {
                                timed_out = Some((kind, limit));
                                saw_error_or_eof = true;
                                break;
                            }
                        }
                    }
                }
            } else {
                tokio::select! {
                    _ = &mut cancel_rx => {
                        cancelled = true;
                        cancel_deadline = Some(
                            tokio::time::Instant::now() + Duration::from_secs(CANCEL_GRACE_SECS)
                        );
                        let cancel_sid = session.session_id.clone();
                        if session.transport.send_cancel(&cancel_sid).await.is_err() {
                            saw_error_or_eof = true;
                            break;
                        }
                        continue;
                    }
                    res = session.transport.stdout_mut().next_line() => res,
                }
            };

            let line = match next_line {
                Ok(Some(l)) => l,
                Ok(None) => {
                    saw_error_or_eof = true;
                    if !cancelled {
                        turn_result = Err("ACP agent process exited unexpectedly".to_string());
                    }
                    break;
                }
                Err(e) => {
                    saw_error_or_eof = true;
                    if !cancelled {
                        turn_result = Err(format!("Failed reading ACP output: {e}"));
                    }
                    break;
                }
            };

            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };

            // 1. Check if this is the final response to our `session/prompt` request
            if msg.get("id").and_then(Value::as_u64) == Some(prompt_rpc_id)
                && msg.get("method").is_none()
            {
                if let Some(err) = msg.get("error") {
                    if !cancelled {
                        if agent_cfg.id == "claude"
                            && err.get("code").and_then(Value::as_i64) == Some(-32003)
                        {
                            self.observe_limits(
                                LimitProvider::Claude,
                                &provider_limits::observe_claude_prompt_error(err),
                            );
                        } else if agent_cfg.id == "agy"
                            && provider_limits::is_antigravity_quota_error(err)
                        {
                            quota_error = Some(err.clone());
                        }
                        let emsg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("ACP session/prompt error")
                            .to_string();
                        let reconnect_delay = RECONNECT_DELAYS_SECS
                            .get(reconnects)
                            .filter(|_| engine_errors::is_connection_lost(&emsg));
                        if let Some(&secs) = reconnect_delay {
                            reconnects += 1;
                            let notice =
                                format!("Connection lost. Trying again in {secs} seconds.");
                            let _ = tx.send(AcpStreamEvent::Thought(notice)).await;
                            tokio::select! {
                                _ = &mut cancel_rx => break,
                                _ = tokio::time::sleep(Duration::from_secs(secs)) => {}
                            }
                            if emitted_any_delta {
                                let text = reply_text.push("\n\n".into(), None);
                                let _ = tx.send(AcpStreamEvent::Delta(text)).await;
                            }
                            emitted_turn_usage = false;
                            silence.clear();
                            match session.transport.send_prompt(&sid, RECONNECT_PROMPT).await {
                                Ok(next_rpc_id) => {
                                    prompt_rpc_id = next_rpc_id;
                                    continue;
                                }
                                Err(e) => {
                                    saw_error_or_eof = true;
                                    turn_result = Err(e);
                                    break;
                                }
                            }
                        }
                        turn_result =
                            Err(engine_errors::translate_session_error(&agent_cfg, emsg));
                    }
                } else if !cancelled
                    && msg
                        .get("result")
                        .and_then(|r| r.get("stopReason"))
                        .and_then(Value::as_str)
                        == Some("refusal")
                {
                    let explanation = engine_errors::extract_refusal_explanation(
                        msg.get("result").unwrap_or(&Value::Null),
                        reply_text.as_str(),
                    );
                    safeguard_blocked = true;
                    turn_result = Err(engine_errors::safeguard_blocked_error(
                        explanation.as_deref(),
                    ));
                } else {
                    if !cancelled && is_decision_chat && !emitted_any_delta {
                        if denied_decision_chat_permission && !recovered_permission_denial {
                            recovered_permission_denial = true;
                            denied_decision_chat_permission = false;
                            emitted_turn_usage = false;
                            silence.clear();
                            match session
                                .transport
                                .send_prompt(
                                    &sid,
                                    "That action was blocked because this side chat is strictly read-only (no shell commands or file edits). Answer the user's last message directly using only read-only file reads, web search, or the plan context already provided.",
                                )
                                .await
                            {
                                Ok(next_rpc_id) => {
                                    prompt_rpc_id = next_rpc_id;
                                    continue;
                                }
                                Err(e) => {
                                    saw_error_or_eof = true;
                                    turn_result = Err(e);
                                    break;
                                }
                            }
                        } else if emitted_any_activity && !recovered_empty_turn {
                            recovered_empty_turn = true;
                            emitted_turn_usage = false;
                            silence.clear();
                            match session
                                .transport
                                .send_prompt(
                                    &sid,
                                    "You finished your checks without writing a reply. Answer the user's last message directly in plain text without running shell commands or editing files.",
                                )
                                .await
                            {
                                Ok(next_rpc_id) => {
                                    prompt_rpc_id = next_rpc_id;
                                    continue;
                                }
                                Err(e) => {
                                    saw_error_or_eof = true;
                                    turn_result = Err(e);
                                    break;
                                }
                            }
                        }
                    }
                    if !emitted_turn_usage {
                        if let Some(usage) = parse_prompt_result_usage(
                            msg.get("result").unwrap_or(&Value::Null),
                            session.last_context_size,
                            &session.current_model,
                        ) {
                            let _ = tx.send(AcpStreamEvent::Usage(usage)).await;
                        }
                    }
                }
                break;
            }

            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

            match method {
                "session/update" => {
                    let update = params.get("update").unwrap_or(&params);
                    let kind = update
                        .get("sessionUpdate")
                        .and_then(Value::as_str)
                        .unwrap_or("");

                    match kind {
                        "agent_message_chunk" => {
                            silence.observe_message_activity();
                            if !cancelled {
                                if let Some(text) = extract_content_text(update) {
                                    if !text.is_empty() {
                                        if !text.trim().is_empty() {
                                            emitted_any_delta = true;
                                        }
                                        let message_id =
                                            update.get("messageId").and_then(Value::as_str);
                                        let text = reply_text.push(text, message_id);
                                        let _ = tx.send(AcpStreamEvent::Delta(text)).await;
                                    }
                                }
                            }
                        }
                        "agent_thought_chunk" => {
                            silence.observe_message_activity();
                            reply_text.end_block();
                            if !cancelled {
                                if let Some(text) = extract_content_text(update) {
                                    if !text.is_empty() {
                                        emitted_any_activity = true;
                                        let _ = tx.send(AcpStreamEvent::Thought(text)).await;
                                    }
                                }
                            }
                        }
                        "plan" | "plan_update" => {
                            reply_text.end_block();
                            if !cancelled {
                                let entries = parse_plan_entries(update);
                                let _ = tx.send(AcpStreamEvent::Plan(entries)).await;
                            }
                        }
                        "plan_removed" => {
                            if !cancelled {
                                let _ = tx.send(AcpStreamEvent::Plan(Vec::new())).await;
                            }
                        }
                        "available_commands_update" => {
                            self.record_available_commands(&agent_cfg.id, &cwd_str, update);
                        }
                        "notice" => {
                            let held = held_mcp_notices_of(update);
                            if !held.is_empty() {
                                session.mcp_notices.held_mcp_notices.extend(held);
                            } else if !cancelled {
                                let text = reply_text.push(notice_markdown(update, None), None);
                                let _ = tx.send(AcpStreamEvent::Delta(text)).await;
                            }
                        }
                        "usage_update" => {
                            if agent_cfg.id == "claude" {
                                if let Some(limit) = ClaudeUsageUpdate::from_usage_update(update) {
                                    self.record_and_publish_claude_usage(limit).await;
                                }
                            }
                            if let Some(usage) = parse_acp_usage_update(update) {
                                if usage.size > 0 {
                                    session.last_context_size = Some(usage.size);
                                }
                                if usage.used > 0 || usage.input_tokens.is_some() {
                                    emitted_turn_usage = true;
                                }
                                let _ = tx.send(AcpStreamEvent::Usage(usage)).await;
                            }
                        }
                        "tool_call" | "tool_call_update" => {
                            if cancelled {
                                continue;
                            }
                            emitted_any_activity = true;
                            reply_text.end_block();
                            reconnects = 0;
                            for notice in release_mcp_notices_for(
                                &mut session.mcp_notices.held_mcp_notices,
                                update,
                            ) {
                                let text = session.show_mcp_notice(notice).await;
                                let text = reply_text.push(text, None);
                                let _ = tx.send(AcpStreamEvent::Delta(text)).await;
                            }
                            let tc = parse_tool_call_record(update, kind == "tool_call");
                            silence.observe_tool_call(update, &tc);
                            let is_mutating_complete = tc.status == "completed"
                                && matches!(
                                    tc.kind.to_ascii_lowercase().as_str(),
                                    "edit" | "write" | "delete" | "execute" | "bash" | "shell" | ""
                                );
                            if let Some(entries) = extract_plan_entries_from_tool_call(update) {
                                let _ = tx.send(AcpStreamEvent::Plan(entries)).await;
                            }
                            let _ = tx.send(AcpStreamEvent::ToolCall(tc)).await;

                            if is_mutating_complete && !skips_diff {
                                let events_c = self.events.clone();
                                let chat_id_c = req.chat_id.clone();
                                let cwd_c = cwd_path.clone();
                                tokio::spawn(async move {
                                    let diff = git_diff::capture_git_diff(&cwd_c).await;
                                    if diff.available {
                                        events_c.publish_core(CoreEvent::ChatDiff {
                                            chat_id: chat_id_c,
                                            diff,
                                        });
                                    }
                                });
                            }
                        }
                        _ => {}
                    }
                }
                "quota/status_update" => {
                    if agent_cfg.id == "claude" {
                        self.record_and_publish_claude_usage(ClaudeUsageUpdate::from_pools(&params))
                            .await;
                    }
                }
                "elicitation/create" => {
                    if let Some(notice) = session.receive_elicitation(&msg).await {
                        let text = session.show_mcp_notice(notice).await;
                        if !cancelled {
                            let text = reply_text.push(text, None);
                            let _ = tx.send(AcpStreamEvent::Delta(text)).await;
                        }
                    }
                }
                "elicitation/complete" => {
                    let id = params.get("elicitationId").and_then(Value::as_str).unwrap_or("");
                    if let Some(server) = session.mcp_notices.shown_mcp_sign_ins.remove(id) {
                        if !cancelled {
                            let text = transcript_block(&format!("**Signed in to MCP server \"{server}\".**"));
                            let text = reply_text.push(text, None);
                            let _ = tx.send(AcpStreamEvent::Delta(text)).await;
                        }
                    }
                }
                "$/cancel_request" => {
                    session.mcp_notices.cancel_held_sign_in(&params);
                }
                "session/request_permission" => {
                    let Some(rpc_id) = msg.get("id").cloned() else {
                        continue;
                    };
                    let tool_call_val = params.get("toolCall").cloned().unwrap_or_else(|| json!({}));
                    let tool_call_id = tool_call_val
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .unwrap_or("tc-unknown")
                        .to_string();
                    let title = tool_call_val
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Agent action")
                        .to_string();
                    let tc_kind = tool_call_val
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("execute")
                        .to_string();

                    let options: Vec<PermissionOption> = params
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|o| {
                                    let option_id = o
                                        .get("optionId")
                                        .or_else(|| o.get("option_id"))
                                        .and_then(Value::as_str)?
                                        .to_string();
                                    let name = o
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or(&option_id)
                                        .to_string();
                                    let kind = o
                                        .get("kind")
                                        .and_then(Value::as_str)
                                        .unwrap_or("allow_once")
                                        .to_string();
                                    Some(PermissionOption {
                                        option_id,
                                        name,
                                        kind,
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_else(|| {
                            vec![
                                PermissionOption {
                                    option_id: "allow_once".into(),
                                    name: "Allow Once".into(),
                                    kind: "allow_once".into(),
                                },
                                PermissionOption {
                                    option_id: "reject_once".into(),
                                    name: "Deny".into(),
                                    kind: "reject_once".into(),
                                },
                            ]
                        });

                    let auto_allow = is_bypass || session.allow_always;

                    let decision = if cancelled {
                        PermissionDecisionReq {
                            outcome: "cancelled".into(),
                            option_id: None,
                        }
                    } else if is_decision_chat {
                        if is_confirm_only_card_call(&tool_call_val)
                            || is_readonly_permission_request(&tc_kind, &title)
                        {
                            let chosen = options
                                .iter()
                                .find(|o| o.kind == "allow_once" || o.kind == "allow_always")
                                .or_else(|| options.first())
                                .map(|o| o.option_id.clone());
                            PermissionDecisionReq {
                                outcome: if chosen.is_some() {
                                    "selected".to_string()
                                } else {
                                    "cancelled".to_string()
                                },
                                option_id: chosen,
                            }
                        } else {
                            denied_decision_chat_permission = true;
                            let denied = options
                                .iter()
                                .find(|o| o.kind == "reject_once" || o.kind == "reject_always")
                                .map(|o| o.option_id.clone());
                            PermissionDecisionReq {
                                outcome: if denied.is_some() {
                                    "selected".to_string()
                                } else {
                                    "cancelled".to_string()
                                },
                                option_id: denied,
                            }
                        }
                    } else if auto_allow {
                        let chosen = options
                            .iter()
                            .find(|o| o.kind == "allow_once" || o.kind == "allow_always")
                            .or_else(|| options.first())
                            .map(|o| o.option_id.clone());
                        PermissionDecisionReq {
                            outcome: if chosen.is_some() {
                                "selected".to_string()
                            } else {
                                "cancelled".to_string()
                            },
                            option_id: chosen,
                        }
                    } else {
                        let perm_id = format!("perm-{}", Uuid::new_v4());
                        let mut perm_event = PermissionRequestEvent {
                            id: perm_id.clone(),
                            chat_id: req.chat_id.clone(),
                            agent_id: agent_cfg.id.clone(),
                            tool_call_id,
                            title,
                            kind: tc_kind,
                            options: options.clone(),
                            created_at: Utc::now().to_rfc3339(),
                        };
                        redact_permission(
                            &self.redactor_for_chat(&req.chat_id),
                            &mut perm_event,
                        );

                        let (perm_tx, perm_rx) = oneshot::channel::<PermissionDecisionReq>();
                        {
                            let mut guard = self.pending_permissions.lock().await;
                            guard.insert(
                                perm_id.clone(),
                                PendingPermission {
                                    event: perm_event.clone(),
                                    tx: perm_tx,
                                },
                            );
                        }
                        self.events
                            .publish_core(CoreEvent::PermissionRequested(perm_event));

                        let resolved = tokio::select! {
                            res = perm_rx => {
                                res.unwrap_or(PermissionDecisionReq {
                                    outcome: "cancelled".into(),
                                    option_id: None,
                                })
                            }
                            _ = &mut cancel_rx => {
                                self.pending_permissions.lock().await.remove(&perm_id);
                                cancelled = true;
                                cancel_deadline = Some(
                                    tokio::time::Instant::now() + Duration::from_secs(CANCEL_GRACE_SECS)
                                );
                                PermissionDecisionReq {
                                    outcome: "cancelled".into(),
                                    option_id: None,
                                }
                            }
                            _ = tokio::time::sleep(Duration::from_secs(PERMISSION_TIMEOUT_SECS)) => {
                                self.pending_permissions.lock().await.remove(&perm_id);
                                PermissionDecisionReq {
                                    outcome: "cancelled".into(),
                                    option_id: None,
                                }
                            }
                        };

                        self.pending_permissions.lock().await.remove(&perm_id);
                        self.events.publish_core(CoreEvent::PermissionResolved {
                            id: perm_id,
                            chat_id: req.chat_id.clone(),
                            outcome: resolved.outcome.clone(),
                            option_id: resolved.option_id.clone(),
                        });
                        resolved
                    };

                    // Track session-level `allow_always`
                    if decision.outcome == "selected" {
                        if let Some(ref opt_id) = decision.option_id {
                            let is_always = opt_id == "allow_always"
                                || options
                                    .iter()
                                    .any(|o| &o.option_id == opt_id && o.kind == "allow_always");
                            if is_always {
                                session.allow_always = true;
                            }
                        }
                    }

                    let rpc_response = if decision.outcome == "selected" {
                        if let Some(ref opt_id) = decision.option_id {
                            json!({
                                "jsonrpc": "2.0",
                                "id": rpc_id,
                                "result": {
                                    "outcome": {
                                        "outcome": "selected",
                                        "optionId": opt_id
                                    }
                                }
                            })
                        } else {
                            json!({
                                "jsonrpc": "2.0",
                                "id": rpc_id,
                                "result": { "outcome": { "outcome": "cancelled" } }
                            })
                        }
                    } else {
                        json!({
                            "jsonrpc": "2.0",
                            "id": rpc_id,
                            "result": { "outcome": { "outcome": "cancelled" } }
                        })
                    };

                    if let Err(e) = session.transport.send_json(&rpc_response).await {
                        saw_error_or_eof = true;
                        if !cancelled {
                            turn_result = Err(e);
                        }
                        break;
                    }

                    if cancelled {
                        let cancel_sid = session.session_id.clone();
                        if session.transport.send_cancel(&cancel_sid).await.is_err() {
                            saw_error_or_eof = true;
                            break;
                        }
                    }
                }
                _ => {
                    // If server sent an unknown request with an `id`, reply method-not-found so it doesn't hang
                    if !method.is_empty() {
                        if let Some(rpc_id) = msg.get("id") {
                            let _ = session
                                .transport
                                .send_json(&json!({
                                    "jsonrpc": "2.0",
                                    "id": rpc_id,
                                    "error": { "code": -32601, "message": format!("Unsupported client method: {method}") }
                                }))
                                .await;
                        }
                    }
                }
            }
        }

            let timeout_leftovers = if let Some((kind, limit)) = timed_out {
                for failed_call in silence.drain_open_as_failed() {
                    let _ = tx.send(AcpStreamEvent::ToolCall(failed_call)).await;
                }
                turn_result = Err(format_silence_timeout_error(&agent_cfg, kind, limit));
                Some(self.snapshot_chat_processes(&req.chat_id).await)
            } else {
                None
            };

            session.last_used = Instant::now();

            let empty_decision_turn =
                is_decision_chat && !cancelled && turn_result.is_ok() && !emitted_any_delta;
            let should_retry_fresh = empty_decision_turn && !emitted_any_activity && attempt == 0;

            if turn_result.is_ok() && !empty_decision_turn {
                for m in &req.history {
                    session.sent_message_ids.insert(m.id.clone());
                }
                let persisted = PersistedAcpSession {
                    chat_id: req.chat_id.clone(),
                    agent_id: agent_cfg.id.clone(),
                    cwd: cwd_str.clone(),
                    session_id: session.session_id.clone(),
                    sent_message_ids: session.sent_message_ids.iter().cloned().collect(),
                    model: session.current_model.clone(),
                    last_context_size: session.last_context_size,
                };
                let _ = self.db.upsert_acp_session(&persisted);
            }

            if turn_result.is_err() || saw_error_or_eof || empty_decision_turn {
                let _ = session.child.kill().await;
                drop(session);
                self.sessions.lock().await.remove(&key);
                if let Ok(mut pids) = self.child_pids.lock() {
                    pids.remove(&key);
                }
                if let Some(leftovers) = timeout_leftovers {
                    leftovers.terminate().await;
                }
                if empty_decision_turn || safeguard_blocked {
                    let _ = self.db.delete_acp_sessions_for_chat(&req.chat_id);
                }
            } else {
                drop(session);
            }

            final_turn_result = turn_result;
            final_quota_error = quota_error;
            if should_retry_fresh {
                continue;
            }
            break;
        }

        if let Some(err) = final_quota_error {
            self.observe_antigravity_quota_error(&req.settings, &err).await;
        } else if agent_cfg.id == "agy" {
            self.refresh_stale_antigravity_usage(req.settings.clone());
        }

        if !skips_diff {
            let diff = git_diff::capture_git_diff(&cwd_path).await;
            if diff.available {
                self.events.publish_core(CoreEvent::ChatDiff {
                    chat_id: req.chat_id.clone(),
                    diff,
                });
            }
        }

        final_turn_result
    }

    fn resolve_chat_mcp_profile(
        &self,
        chat_id: &str,
    ) -> ChatMcpProfile {
        if is_decision_chat_id(chat_id) {
            return ChatMcpProfile::Normal;
        }
        if chat_id.starts_with("otask_") {
            return ChatMcpProfile::TaskWorker;
        }
        if is_orchestrator_session(&self.db, chat_id).unwrap_or(false) {
            return ChatMcpProfile::Orchestrator;
        }
        ChatMcpProfile::Normal
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    async fn spawn_session(
        &self,
        agent_cfg: &roger_backend_models::models::AgentConfig,
        chat_id: &str,
        cwd: &Path,
        effective_model: &str,
        settings: &AppSettings,
        mcp_profile: ChatMcpProfile,
        is_orchestration: bool,
        builder: ClaudeBuilder,
        extra_dirs: &[String],
        env_overrides: &BTreeMap<String, String>,
    ) -> Result<LiveAcpSession, String> {
        let bin = AgentRegistry::resolve_command(agent_cfg, settings)
            .ok_or_else(|| engine_errors::missing_command_error(agent_cfg, settings))?;

        let cwd_str = cwd.to_string_lossy().to_string();
        let token_info = self
            .session_tokens
            .mint(chat_id, &agent_cfg.id, &cwd_str);

        let (effective_mode, is_bypass) = resolve_effective_permission_mode(agent_cfg, settings);

        let mut cmd = AgentRegistry::command_for(agent_cfg, settings, &bin);
        if agent_cfg.id == "agy" {
            if is_bypass
                && !agent_cfg
                    .args
                    .iter()
                    .any(|a| a == "--dangerously-skip-permissions")
            {
                cmd.arg("--dangerously-skip-permissions");
            }
            for dir in extra_dirs {
                cmd.arg("--add-dir");
                cmd.arg(dir);
            }
        }
        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        cmd.env("ROGER_API_URL", format!("http://127.0.0.1:{}", self.port));
        cmd.env("ROGER_SESSION_TOKEN", &token_info.token);
        cmd.env(process_tree::CHAT_ID_ENV, chat_id);

        // A thread keeps one session from planning into building, so builder support has to be
        // present from the start, not only once Orchestrator (Opus) is picked.
        let delegates_to_builders =
            agent_cfg.id == "claude" && (is_orchestration || chat_id.starts_with("otask_"));
        let session_meta = if agent_cfg.id == "claude" {
            claude_session_meta(delegates_to_builders.then_some(&builder), extra_dirs)
        } else {
            None
        };
        if delegates_to_builders {
            cmd.env("CLAUDE_CODE_SUBAGENT_MODEL", &builder.model);
        }

        let runtime_env = self.runtime_env_snapshot();
        self.session_tokens.remember_secrets(chat_id, &runtime_env);
        for (k, v) in runtime_env {
            cmd.env(k, v);
        }

        // Apply explicit per-agent environment overrides last
        for (k, v) in &agent_cfg.env {
            cmd.env(k, v);
        }
        for (k, v) in env_overrides {
            if !is_forbidden_injected_env_key(k) {
                cmd.env(k, v);
            }
        }

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "Failed to spawn ACP agent '{}' ({}): {e}",
                agent_cfg.name,
                bin.display()
            )
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "ACP child stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ACP child stdout unavailable".to_string())?;

        // Drain stderr in background so subprocess never blocks on stderr pipe buffer
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut err_lines = BufReader::new(stderr).lines();
                while let Ok(Some(_)) = err_lines.next_line().await {}
            });
        }

        let mut session = LiveAcpSession {
            child,
            transport: AcpTransport::new(stdin, stdout),
            session_id: String::new(),
            allow_always: false,
            sent_message_ids: HashSet::new(),
            current_model: effective_model.to_string(),
            current_effort: None,
            supports_config_model: false,
            supports_config_effort: false,
            current_permission_mode: effective_mode.clone(),
            skip_permissions: is_bypass,
            last_context_size: None,
            mcp_version: self.mcp.version(),
            mcp_profile,
            env_fingerprint: compute_env_fingerprint(env_overrides),
            builder,
            extra_dirs: extra_dirs.to_vec(),
            mcp_notices: McpNoticeState::default(),
            token: token_info.token,
            resumable: false,
            reopen_fell_back: false,
            last_used: Instant::now(),
        };

        // 1. ACP `initialize`
        let init = match session
            .transport
            .initialize(
                &AcpClientInitOptions::interactive(),
                Duration::from_secs(HANDSHAKE_TIMEOUT_SECS),
                |val| {
                    let (reply, claude_update) = self.process_idle_message(
                        val,
                        &agent_cfg.id,
                        &cwd_str,
                        &mut session.last_context_size,
                        &mut session.mcp_notices,
                    );
                    async move {
                        if let Some(u) = claude_update {
                            self.record_and_publish_claude_usage(u).await;
                        }
                        reply
                    }
                },
            )
            .await
        {
            Ok(res) => res,
            Err(e) => {
                let _ = session.child.kill().await;
                return Err(engine_errors::translate_startup_error(agent_cfg, settings, e));
            }
        };

        session.resumable = init.session_caps.can_reopen();

        // 2. Assemble MCP servers and try to resume or load a persisted ACP session so backend
        //    restarts/refreshes preserve conversation state and LLM prompt cache.
        let mcp_servers = self.mcp.assemble_acp_servers(
            &init.mcp_caps,
            &agent_cfg.id,
            cwd,
            self.port,
            &session.token,
            mcp_profile,
        );

        let persisted = self
            .db
            .get_acp_session(chat_id, &agent_cfg.id, &cwd_str)
            .ok()
            .flatten()
            .filter(|s| !s.session_id.trim().is_empty());

        let opened = match session
            .transport
            .open_session(
                &AcpSessionOpenRequest {
                    cwd: &cwd_str,
                    mcp_servers: &mcp_servers,
                    existing_session_id: persisted.as_ref().map(|s| s.session_id.as_str()),
                    fork_session: false,
                    meta: session_meta.as_ref(),
                },
                &init.session_caps,
                Duration::from_secs(HANDSHAKE_TIMEOUT_SECS),
                |val| {
                    let (reply, claude_update) = self.process_idle_message(
                        val,
                        &agent_cfg.id,
                        &cwd_str,
                        &mut session.last_context_size,
                        &mut session.mcp_notices,
                    );
                    async move {
                        if let Some(u) = claude_update {
                            self.record_and_publish_claude_usage(u).await;
                        }
                        reply
                    }
                },
            )
            .await
        {
            Ok(s) => s,
            Err(e) => {
                let _ = session.child.kill().await;
                return Err(engine_errors::translate_startup_error(agent_cfg, settings, e));
            }
        };

        let session_id = opened.session_id;
        session.supports_config_model = opened.config_state.supports_config_model;
        session.supports_config_effort = opened.config_state.supports_config_effort;
        session.current_effort = opened.config_state.current_effort;
        session.current_permission_mode = opened.current_permission_mode;

        if opened.mode.is_resumed_or_loaded() {
            session.reopen_fell_back = false;
            if let Some(saved) = persisted.as_ref() {
                session.sent_message_ids = saved.sent_message_ids.iter().cloned().collect();
                session.last_context_size = saved.last_context_size;
                session.current_model = opened
                    .current_model
                    .unwrap_or_else(|| saved.model.clone());
            } else {
                session.current_model = opened.current_model.unwrap_or_default();
            }
        } else {
            session.reopen_fell_back = persisted.is_some();
            if persisted.is_some() {
                let _ = self.db.delete_acp_session(chat_id, &agent_cfg.id, &cwd_str);
            }
            session.current_model = opened.current_model.unwrap_or_default();
        }
        session.session_id = session_id.clone();

        // Persist the session ID immediately after creation/resume so even a restart
        // during turn 1 retains the ACP session.
        let initial_persisted = PersistedAcpSession {
            chat_id: chat_id.to_string(),
            agent_id: agent_cfg.id.clone(),
            cwd: cwd_str.clone(),
            session_id: session_id.clone(),
            sent_message_ids: session.sent_message_ids.iter().cloned().collect(),
            model: if !effective_model.is_empty() {
                effective_model.to_string()
            } else {
                session.current_model.clone()
            },
            last_context_size: session.last_context_size,
        };
        let _ = self.db.upsert_acp_session(&initial_persisted);

        // 3. Best-effort `session/set_mode`
        // Note: `agy acp` enables bypass/Turbo via `--dangerously-skip-permissions` at spawn time
        // and rejects `session/set_mode` with `"bypass"`.
        if session.current_permission_mode != effective_mode
            && !(agent_cfg.id == "agy" && is_bypass)
        {
            let _ = session
                .transport
                .set_mode(
                    &session_id,
                    &effective_mode,
                    Duration::from_secs(CONTROL_TIMEOUT_SECS),
                    |val| {
                        let (reply, claude_update) = self.process_idle_message(
                            val,
                            &agent_cfg.id,
                            &cwd_str,
                            &mut session.last_context_size,
                            &mut session.mcp_notices,
                        );
                        async move {
                            if let Some(u) = claude_update {
                                self.record_and_publish_claude_usage(u).await;
                            }
                            reply
                        }
                    },
                )
                .await;
        }
        session.current_permission_mode = effective_mode.clone();

        // 4. Best-effort model + effort application
        self.apply_model_and_effort(&mut session, agent_cfg, &cwd_str, effective_model)
            .await;
        session.last_used = Instant::now();

        Ok(session)
    }

    fn process_idle_message(
        &self,
        val: Value,
        agent_id: &str,
        cwd_str: &str,
        last_context_size: &mut Option<u64>,
        mcp_notices: &mut McpNoticeState,
    ) -> (Option<Value>, Option<ClaudeUsageUpdate>) {
        let mut claude_update = None;
        let method = val.get("method").and_then(Value::as_str);

        if method == Some("quota/status_update") && agent_id == "claude" {
            if let Some(params) = val.get("params") {
                claude_update = Some(ClaudeUsageUpdate::from_pools(params));
            }
        }
        if method == Some("session/update") {
            let params = val.get("params").unwrap_or(&Value::Null);
            let update = params.get("update").unwrap_or(params);
            match update.get("sessionUpdate").and_then(Value::as_str) {
                Some("available_commands_update") => {
                    self.record_available_commands(agent_id, cwd_str, update);
                }
                Some("usage_update") => {
                    if agent_id == "claude" {
                        claude_update = ClaudeUsageUpdate::from_usage_update(update);
                    }
                    if let Some(size) = update.get("size").and_then(Value::as_u64) {
                        if size > 0 {
                            *last_context_size = Some(size);
                        }
                    }
                }
                Some("notice") => {
                    // No turn is streaming yet; a notice for this session has no
                    // transcript to land in except an MCP one, held for a tool call.
                    mcp_notices
                        .held_mcp_notices
                        .extend(held_mcp_notices_of(update));
                }
                _ => {}
            }
        }

        // No turn is streaming to show these in: hold them for the next one.
        let mut reply = None;
        match method {
            Some("elicitation/create") => {
                let (notice, decline) = mcp_notices.classify_elicitation(&val);
                if let Some(n) = notice {
                    mcp_notices.held_mcp_notices.push(n);
                }
                reply = decline;
            }
            Some("elicitation/complete") => {
                if let Some(id) = val
                    .pointer("/params/elicitationId")
                    .and_then(Value::as_str)
                {
                    mcp_notices.shown_mcp_sign_ins.remove(id);
                }
            }
            Some("$/cancel_request") => {
                mcp_notices.cancel_held_sign_in(val.get("params").unwrap_or(&Value::Null));
            }
            _ => {}
        }

        (reply, claude_update)
    }

    async fn read_until_response(
        &self,
        session: &mut LiveAcpSession,
        target_id: u64,
        timeout: Duration,
        agent_id: &str,
        cwd_str: &str,
    ) -> Result<Value, String> {
        session
            .transport
            .read_until_response(target_id, timeout, |val| {
                let (reply, claude_update) = self.process_idle_message(
                    val,
                    agent_id,
                    cwd_str,
                    &mut session.last_context_size,
                    &mut session.mcp_notices,
                );
                async move {
                    if let Some(u) = claude_update {
                        self.record_and_publish_claude_usage(u).await;
                    }
                    reply
                }
            })
            .await
    }

    async fn stream_claude_cli_turn(
        &self,
        req: AcpTurnRequest,
        default_model: &str,
        cwd: &Path,
        tx: mpsc::Sender<AcpStreamEvent>,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let sys = llm::build_system_prompt_with_workspace(
            req.project.as_ref(),
            Some(cwd),
            req.branch.as_deref(),
        );
        let turns = llm::build_chat_history_turns(&req.history, &req.attachments_dir);
        let mut prompt = if turns.len() == 1 {
            turns[0].formatted.clone()
        } else {
            turns
                .iter()
                .map(|t| {
                    if t.is_self_assistant {
                        t.formatted.clone()
                    } else {
                        format!("User: {}", t.formatted)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        if !req.context_block.trim().is_empty() {
            prompt = format!("{}\n\n{prompt}", req.context_block.trim());
        }

        let resolved_model = build_team::lead_model(
            req.model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_model),
        );
        let resolved_model = resolved_model.as_str();
        let model_opt = (!resolved_model.is_empty()).then_some(resolved_model);
        let cwd_str = cwd.to_string_lossy().to_string();
        let extra_dirs = normalize_extra_dirs(&req.extra_dirs);
        let session_req = providers::ClaudeSessionRequest {
            scope: format!("chat:{}", req.chat_id),
            history_turns: turns,
            delta_suffix: (!req.context_block.trim().is_empty())
                .then(|| req.context_block.clone()),
        };

        let (raw_tx, mut raw_rx) = mpsc::channel::<Result<String, String>>(64);
        let tx_forward = tx.clone();

        let forward_handle = tokio::spawn(async move {
            while let Some(chunk) = raw_rx.recv().await {
                match chunk {
                    Ok(text) => {
                        let _ = tx_forward.send(AcpStreamEvent::Delta(text)).await;
                    }
                    Err(e) => {
                        let _ = tx_forward.send(AcpStreamEvent::Error(e)).await;
                    }
                }
            }
        });

        let run_fut = providers::stream_claude_code_with_session(
            &sys,
            &prompt,
            model_opt,
            Some(&cwd_str),
            &extra_dirs,
            &req.settings,
            Some(&session_req),
            &raw_tx,
        );

        let res = tokio::select! {
            _ = &mut cancel_rx => Ok(()),
            r = run_fut => r,
        };
        drop(raw_tx);
        let _ = forward_handle.await;
        for obs in provider_limits::take_cli_observations() {
            self.observe_limits(LimitProvider::Claude, &obs);
        }

        let scope_usage = providers::get_scope_context_usage(&session_req.scope).await;
        if scope_usage.active_tokens > 0 {
            let _ = tx
                .send(AcpStreamEvent::Usage(ContextWindowUsage {
                    used: scope_usage.active_tokens as u64,
                    size: infer_default_context_size(resolved_model),
                    input_tokens: Some(scope_usage.active_tokens as u64),
                    output_tokens: None,
                    cached_read_tokens: None,
                    cached_write_tokens: None,
                    thought_tokens: None,
                    source: "claude_cli".to_string(),
                }))
                .await;
        }

        if !is_decision_chat_id(&req.chat_id) && !is_wakeup_session_id(&req.chat_id) {
            let diff = git_diff::capture_git_diff(cwd).await;
            if diff.available {
                self.events.publish_core(CoreEvent::ChatDiff {
                    chat_id: req.chat_id,
                    diff,
                });
            }
        }
        res
    }
}

fn normalize_provider_key(agent: &str) -> &'static str {
    match agent.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-cli" => "claude",
        "cursor" => "cursor",
        _ => "agy",
    }
}

pub fn format_agy_subagent_model_name(sub_model: &str) -> String {
    let lower = sub_model.trim().to_ascii_lowercase();
    let family = if lower.contains("helium") {
        Some("Gemini Helium")
    } else if lower.contains("neon") {
        Some("Gemini Neon")
    } else if lower.contains("carbon") {
        Some("Gemini Carbon")
    } else if lower.contains("hydrogen") {
        Some("Gemini Hydrogen")
    } else {
        None
    };
    let effort = if lower.ends_with("-xhigh") {
        Some("XHigh")
    } else if lower.ends_with("-high") {
        Some("High")
    } else if lower.ends_with("-medium") {
        Some("Medium")
    } else if lower.ends_with("-low") {
        Some("Low")
    } else {
        None
    };
    match (family, effort) {
        (Some(f), Some(e)) => format!("{f} ({e})"),
        (Some(f), None) => format!("{f} (High)"),
        _ => sub_model.trim().to_string(),
    }
}

fn normalize_extra_dirs(extra_dirs: &[String]) -> Vec<String> {
    let mut dirs: Vec<String> = extra_dirs
        .iter()
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

fn claude_session_meta(builder: Option<&ClaudeBuilder>, extra_dirs: &[String]) -> Option<Value> {
    if builder.is_none() && extra_dirs.is_empty() {
        return None;
    }
    let mut options = serde_json::Map::new();
    if let Some(builder) = builder {
        let builder_meta = claude_builder_session_meta(builder);
        if let Some(agents) = builder_meta.pointer("/claudeCode/options/agents") {
            options.insert("agents".to_string(), agents.clone());
        }
    }
    if !extra_dirs.is_empty() {
        options.insert("additionalDirectories".to_string(), json!(extra_dirs));
    }
    Some(json!({
        "claudeCode": {
            "options": Value::Object(options)
        }
    }))
}

pub const CLAUDE_BUILDER_AGENT: &str = "builder";

/// Claude subagents copy the parent's model unless pinned, so an Opus lead needs a pinned builder.
fn claude_builder_session_meta(builder: &ClaudeBuilder) -> Value {
    json!({
        "claudeCode": {
            "options": {
                "agents": {
                    CLAUDE_BUILDER_AGENT: {
                        "description": "Implements one well-scoped slice of an approved plan and runs its checks.",
                        "prompt": "You implement one slice of a larger change that a lead agent has planned and will audit. \
Edit only the files you were assigned; other builders may be working in the same worktree. If the slice needs a change elsewhere, report it instead of making it. \
Follow the repository's own conventions and instructions. Run the checks you were given for your slice. \
Do not commit, push, spawn other agents, or call Roger task tools. \
Finish with a short report: files changed, checks run with their results, and anything unfinished or uncertain.",
                        "disallowedTools": ["mcp__roger-task-worker"],
                        "model": builder.model,
                        "effort": builder.effort
                    }
                }
            }
        }
    })
}

fn format_claude_subagent_model_alias(sub_model: &str) -> String {
    let lower = sub_model.trim().to_ascii_lowercase();
    if lower.contains("haiku") {
        "haiku".to_string()
    } else if lower.contains("sonnet") {
        "sonnet".to_string()
    } else if lower.contains("opus") || lower.contains("fable") {
        "opus".to_string()
    } else {
        sub_model.trim().to_string()
    }
}

pub fn build_orchestration_note(
    main_agent: &str,
    main_model: &str,
    settings: &AppSettings,
) -> String {
    let sub_agent = settings.orchestration_medium_agent.trim();
    let sub_agent = if sub_agent.is_empty() { "claude" } else { sub_agent };
    let sub_model = settings.orchestration_medium_model.trim();
    let sub_model = if sub_model.is_empty() {
        "sonnet-medium"
    } else {
        sub_model
    };
    let main_provider = normalize_provider_key(main_agent);
    let sub_provider = normalize_provider_key(sub_agent);

    let delegation_guidance = match (main_provider, sub_provider) {
        ("agy", "agy") => {
            let model_name = format_agy_subagent_model_name(sub_model);
            format!(
                "delegate execution using your native `invoke_subagent` tool with `Model: \"{model_name}\"`"
            )
        }
        ("claude", "claude") => {
            let alias = format_claude_subagent_model_alias(sub_model);
            format!(
                "delegate execution using your native sub-agent tool (`Agent`/`Task`) with model `{alias}`"
            )
        }
        // Claude can't run another provider's model as a sub-agent.
        ("claude", _) => format!(
            "delegate execution using your native sub-agent tool (`Agent`/`Task`) with the `{CLAUDE_BUILDER_AGENT}` agent, which runs on Sonnet"
        ),
        _ => {
            "delegate execution using your own native sub-agent tool when appropriate (or handle it directly)"
                .to_string()
        }
    };

    format!(
        "Orchestration mode (Roger): You are acting as the main Orchestrator ({main_agent} / {main_model}) with preferred sub-agent {sub_agent} / {sub_model}. \
         When a task involves implementation, multi-file changes, scouting, or parallelizable work, plan the approach and {delegation_guidance}. \
         Review what comes back, integrate, and verify. For trivial single-turn questions, answer directly without spawning sub-agents."
    )
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
fn build_acp_prompt(
    history: &[ChatMessage],
    sent_message_ids: &HashSet<String>,
    model: &str,
    context_block: &str,
    attachments_dir: &Path,
    project: Option<&Project>,
    workspace_dir: &Path,
    branch: Option<&str>,
    orchestration_note: Option<&str>,
) -> String {
    let turns = llm::build_chat_history_turns(history, attachments_dir);
    let body = if sent_message_ids.is_empty() {
        let mut parts = vec![llm::HARNESS_CAPABILITIES_NOTE.to_string()];
        if let Some(note) = orchestration_note.map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(note.to_string());
        }
        if let Some(proj) = project {
            let p = workspace_dir.to_string_lossy();
            if !p.trim().is_empty() {
                if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
                    parts.push(format!("Working repository: {} ({}) [branch: {}]", proj.name, p, b));
                } else {
                    parts.push(format!("Working repository: {} ({})", proj.name, p));
                }
            }
        } else {
            let p = workspace_dir.to_string_lossy();
            if !p.trim().is_empty() {
                parts.push(format!(
                    "Working directory: {} (no git repository — general computer task; scratch workspace for temporary files)",
                    p
                ));
            }
        }
        if turns.len() <= 1 {
            if let Some(t) = turns.first() {
                parts.push(t.formatted.clone());
            }
        } else {
            let convo = turns
                .iter()
                .map(|t| {
                    if t.is_self_assistant {
                        t.formatted.clone()
                    } else {
                        format!("User: {}", t.formatted)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            parts.push(convo);
        }
        parts.join("\n\n")
    } else {
        // Live session already has prior turns (including its own previous assistant reply).
        // Skip any leading unseen assistant reply produced by this session right after its last
        // seen user turn, then forward everything after that — including any intervening
        // user + assistant turns handled by another agent mid-chat.
        let provider_of = |model: &str| build_team::agent_for_model(&build_team::lead_model(model));
        let written_elsewhere: HashSet<&str> = history
            .iter()
            .filter(|m| {
                m.model
                    .as_deref()
                    .is_some_and(|author| provider_of(author) != provider_of(model))
            })
            .map(|m| m.id.as_str())
            .collect();
        let unseen: Vec<&providers::AcpHistoryTurn> = turns
            .iter()
            .filter(|t| !sent_message_ids.contains(&t.id))
            .skip_while(|t| t.is_self_assistant && !written_elsewhere.contains(t.id.as_str()))
            .collect();
        let has_intervening_assistant = unseen.iter().any(|t| t.is_self_assistant);

        if unseen.is_empty() {
            turns
                .iter()
                .rev()
                .find(|t| !t.is_self_assistant)
                .or_else(|| turns.last())
                .map(|t| t.formatted.clone())
                .unwrap_or_default()
        } else if has_intervening_assistant {
            unseen
                .iter()
                .map(|t| {
                    if t.is_self_assistant {
                        t.formatted.clone()
                    } else {
                        format!("User: {}", t.formatted)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        } else {
            unseen
                .iter()
                .map(|t| t.formatted.clone())
                .collect::<Vec<_>>()
                .join("\n\n")
        }
    };

    if context_block.trim().is_empty() {
        body
    } else if body.trim().is_empty() {
        context_block.trim().to_string()
    } else {
        format!("{}\n\n{body}", context_block.trim())
    }
}

/// A client MCP server's startup notice (`needs authentication`, `failed to start`), shown
/// only once a tool call reaches for one of `servers`: most turns never touch the server.
#[derive(Debug, Clone, PartialEq)]
struct HeldMcpNotice {
    servers: Vec<String>,
    text: String,
    /// The adapter's `elicitation/create`, answered once the notice is shown.
    sign_in: Option<McpSignIn>,
}

#[derive(Debug, Clone, PartialEq)]
struct McpSignIn {
    rpc_id: Value,
    elicitation_id: String,
}

/// claude-agent-acp asks for an MCP server's OAuth sign-in as a URL elicitation whose
/// message is `Authenticate with MCP server <name>`.
fn mcp_sign_in_of(params: &Value, rpc_id: Value) -> Option<HeldMcpNotice> {
    let McpSignInRequest { server, url, elicitation_id } = parse_mcp_sign_in(params)?;
    let text = transcript_block(&format!(
        "**MCP server \"{server}\" needs you to sign in:** Its tools are unavailable until you do.\n\n[Sign in](<roger-action:open-url:{url}>) [Reconnect](<roger-action:mcp-reconnect:{server}>)"
    ));
    Some(HeldMcpNotice {
        servers: vec![server],
        text,
        sign_in: Some(McpSignIn { rpc_id, elicitation_id }),
    })
}

pub struct McpSignInRequest {
    pub server: String,
    pub url: String,
    pub elicitation_id: String,
}

pub fn parse_mcp_sign_in(params: &Value) -> Option<McpSignInRequest> {
    if params.get("mode").and_then(Value::as_str) != Some("url") {
        return None;
    }
    let server = params
        .get("message")
        .and_then(Value::as_str)?
        .strip_prefix("Authenticate with MCP server ")?
        .trim()
        .to_string();
    let url = params.get("url").and_then(Value::as_str)?.to_string();
    let elicitation_id = params.get("elicitationId").and_then(Value::as_str)?.to_string();
    if server.is_empty() || !url.starts_with("https://") || url.contains('>') {
        return None;
    }
    Some(McpSignInRequest { server, url, elicitation_id })
}

fn mcp_needs_auth_markdown(server: &str) -> String {
    notice_markdown(
        &json!({
            "title": format!("MCP server \"{server}\" needs authentication"),
            "description": "Its tools are unavailable until the server is authenticated."
        }),
        Some(&[server.to_string()]),
    )
}

/// claude-agent-acp titles these `MCP server "x" needs authentication`, `MCP server "x"
/// failed to start`, or `3 MCP servers failed to start` with the names quoted in the
/// description. Any other notice gives an empty list.
fn held_mcp_notices_of(update: &Value) -> Vec<HeldMcpNotice> {
    let title = update.get("title").and_then(Value::as_str).unwrap_or("");
    let description = update.get("description").and_then(Value::as_str).unwrap_or("");
    let servers = if title.starts_with("MCP server \"") {
        quoted_names(title)
    } else if title.ends_with(" MCP servers failed to start") {
        quoted_names(description.split(" are unavailable").next().unwrap_or(""))
    } else {
        Vec::new()
    };
    if servers.is_empty() {
        return Vec::new();
    }
    let text = notice_markdown(update, Some(&servers));
    vec![HeldMcpNotice { servers, text, sign_in: None }]
}

fn quoted_names(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// The transcript block claude-agent-acp writes for clients without notices, plus a
/// Reconnect action per MCP server (the frontend runs `/mcp reconnect <server>`).
fn notice_markdown(update: &Value, mcp_servers: Option<&[String]>) -> String {
    let title = update.get("title").and_then(Value::as_str).unwrap_or("Notice").trim();
    let description = update
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty());
    let mut text = match description {
        Some(d) => format!("**{title}:** {d}"),
        None => format!("**{title}**"),
    };
    if let Some(servers) = mcp_servers {
        let actions = servers
            .iter()
            .map(|name| {
                let label = if servers.len() == 1 {
                    "Reconnect".to_string()
                } else {
                    format!("Reconnect {name}")
                };
                format!("[{label}](<roger-action:mcp-reconnect:{name}>)")
            })
            .collect::<Vec<_>>()
            .join(" ");
        text = format!("{text}\n\n{actions}");
    }
    transcript_block(&text)
}

/// Its own blockquote paragraph, so it neither joins the reply's last sentence nor swallows
/// the next chunk.
fn transcript_block(text: &str) -> String {
    let quoted = text
        .lines()
        .map(|line| if line.is_empty() { ">".to_string() } else { format!("> {line}") })
        .collect::<Vec<_>>()
        .join("\n");
    format!("\n\n{quoted}\n\n")
}

/// Claude Code names a server's tools `mcp__<server>__<tool>`, with every character outside
/// `[A-Za-z0-9_-]` replaced by `_`.
fn mcp_tool_prefix(server: &str) -> String {
    let normalized: String = server
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    format!("mcp__{normalized}__")
}

/// Takes the held notices whose server the tool call names: as the tool it calls, or in its
/// input (a ToolSearch `select:mcp__linear__…`).
fn release_mcp_notices_for(held: &mut Vec<HeldMcpNotice>, tool_update: &Value) -> Vec<HeldMcpNotice> {
    if held.is_empty() {
        return Vec::new();
    }
    let haystack = tool_update.to_string();
    let (released, kept): (Vec<_>, Vec<_>) = std::mem::take(held).into_iter().partition(|n| {
        n.servers
            .iter()
            .any(|server| haystack.contains(&mcp_tool_prefix(server)))
    });
    *held = kept;
    released
}

fn parse_tool_call_record(update: &Value, is_initial: bool) -> ToolCallRecord {
    let id = update
        .get("toolCallId")
        .or_else(|| update.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("tc-unknown")
        .to_string();
    let title = update
        .get("title")
        .or_else(|| update.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("Tool call")
        .to_string();
    let kind = update
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let status = update
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or(if is_initial {
            "in_progress"
        } else {
            "completed"
        })
        .to_string();
    let input = update
        .get("rawInput")
        .or_else(|| update.get("input"))
        .cloned();
    let output = update
        .get("rawOutput")
        .or_else(|| update.get("output"))
        .cloned();
    let diff = update
        .get("diff")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            update.get("content").and_then(Value::as_array).and_then(|arr| {
                arr.iter().find_map(|c| {
                    if c.get("type").and_then(Value::as_str) == Some("diff") {
                        let path = c.get("path").and_then(Value::as_str).unwrap_or("");
                        let new_text = c.get("newText").and_then(Value::as_str).unwrap_or("");
                        Some(format!("--- {path}\n{new_text}"))
                    } else {
                        None
                    }
                })
            })
        });

    ToolCallRecord {
        id,
        title,
        kind,
        status,
        input,
        output,
        diff,
    }
}

fn normalize_plan_status(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" | "complete" | "done" | "finished" | "ok" | "success" => {
            "completed".to_string()
        }
        "in_progress" | "in-progress" | "inprogress" | "running" | "active" | "working" => {
            "in_progress".to_string()
        }
        "failed" | "error" => "failed".to_string(),
        "skipped" | "cancelled" | "canceled" => "skipped".to_string(),
        _ => "pending".to_string(),
    }
}

fn parse_plan_entry(item: &Value) -> Option<PlanEntry> {
    let content = item
        .get("content")
        .or_else(|| item.get("title"))
        .or_else(|| item.get("text"))
        .or_else(|| item.get("step"))
        .or_else(|| item.get("description"))
        .or_else(|| item.get("label"))
        .or_else(|| item.get("activeForm"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();

    let status = item
        .get("status")
        .or_else(|| item.get("state"))
        .and_then(Value::as_str)
        .map(normalize_plan_status)
        .unwrap_or_else(|| "pending".to_string());

    let priority = item
        .get("priority")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    Some(PlanEntry {
        content,
        status,
        priority,
    })
}

pub fn parse_plan_entries(update: &Value) -> Vec<PlanEntry> {
    let arr = update
        .get("entries")
        .or_else(|| update.pointer("/plan/entries"))
        .or_else(|| update.get("steps"))
        .or_else(|| update.get("items"))
        .or_else(|| update.get("todos"))
        .and_then(Value::as_array);

    let Some(arr) = arr else {
        return Vec::new();
    };

    arr.iter().filter_map(parse_plan_entry).collect()
}

pub fn extract_plan_entries_from_tool_call(update: &Value) -> Option<Vec<PlanEntry>> {
    let input = update.get("rawInput").or_else(|| update.get("input"))?;
    let arr = input
        .get("steps")
        .or_else(|| input.get("todos"))
        .or_else(|| input.get("entries"))
        .or_else(|| input.get("plan"))
        .or_else(|| input.get("items"))
        .and_then(Value::as_array)?;

    if arr.is_empty() {
        return None;
    }

    let looks_like_plan = arr.iter().all(|item| {
        let has_text = item
            .get("content")
            .or_else(|| item.get("title"))
            .or_else(|| item.get("text"))
            .or_else(|| item.get("step"))
            .or_else(|| item.get("label"))
            .or_else(|| item.get("description"))
            .or_else(|| item.get("activeForm"))
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let has_status = item
            .get("status")
            .or_else(|| item.get("state"))
            .and_then(Value::as_str)
            .is_some();
        has_text && has_status
    });
    if !looks_like_plan {
        return None;
    }

    let entries: Vec<PlanEntry> = arr.iter().filter_map(parse_plan_entry).collect();
    (!entries.is_empty()).then_some(entries)
}

pub fn infer_default_context_size(model: &str) -> u64 {
    let lower = model.trim().to_ascii_lowercase();
    if lower.contains("gemini")
        || lower.contains("neon")
        || lower.contains("carbon")
        || lower.contains("helium")
        || lower.contains("hydrogen")
        || lower.contains("argon")
    {
        return 1_048_576;
    }
    if lower.contains("opus-5") || lower.contains("opus 5") || lower.contains("1m") {
        return 1_000_000;
    }
    200_000
}

pub fn parse_acp_usage_update(update: &Value) -> Option<ContextWindowUsage> {
    let used = read_u64_field(update, &["used", "usedTokens", "used_tokens"])?;
    let size = read_u64_field(update, &["size", "maxTokens", "max_tokens", "contextWindow"])?;
    if size == 0 {
        return None;
    }
    let turn_usage = update
        .pointer("/_meta/antigravity/turnUsage")
        .or_else(|| update.pointer("/_meta/turnUsage"))
        .or_else(|| update.pointer("/_meta/usage"))
        .or_else(|| update.get("usage"));

    let input_tokens =
        turn_usage.and_then(|u| read_u64_field(u, &["inputTokens", "input_tokens"]));
    let output_tokens =
        turn_usage.and_then(|u| read_u64_field(u, &["outputTokens", "output_tokens"]));
    let cached_read_tokens = turn_usage
        .and_then(|u| read_u64_field(u, &["cachedReadTokens", "cached_read_tokens", "cacheReadInputTokens"]));
    let cached_write_tokens = turn_usage.and_then(|u| {
        read_u64_field(
            u,
            &["cachedWriteTokens", "cached_write_tokens", "cacheCreationInputTokens"],
        )
    });
    let thought_tokens =
        turn_usage.and_then(|u| read_u64_field(u, &["thoughtTokens", "thought_tokens"]));

    Some(ContextWindowUsage {
        used,
        size,
        input_tokens,
        output_tokens,
        cached_read_tokens,
        cached_write_tokens,
        thought_tokens,
        source: "acp".to_string(),
    })
}

pub fn parse_prompt_result_usage(
    result: &Value,
    known_context_size: Option<u64>,
    model: &str,
) -> Option<ContextWindowUsage> {
    let usage = result.get("usage")?;
    let input_tokens = read_u64_field(usage, &["inputTokens", "input_tokens"]);
    let output_tokens = read_u64_field(usage, &["outputTokens", "output_tokens"]);
    let cached_read_tokens =
        read_u64_field(usage, &["cachedReadTokens", "cached_read_tokens", "cacheReadInputTokens"]);
    let cached_write_tokens = read_u64_field(
        usage,
        &["cachedWriteTokens", "cached_write_tokens", "cacheCreationInputTokens"],
    );
    let thought_tokens = read_u64_field(usage, &["thoughtTokens", "thought_tokens"]);
    let total_tokens = read_u64_field(usage, &["totalTokens", "total_tokens"]).or_else(|| {
        let sum = input_tokens.unwrap_or(0) + output_tokens.unwrap_or(0);
        (sum > 0).then_some(sum)
    })?;
    let size = known_context_size
        .filter(|&s| s > 0)
        .unwrap_or_else(|| infer_default_context_size(model));
    Some(ContextWindowUsage {
        used: total_tokens,
        size,
        input_tokens,
        output_tokens,
        cached_read_tokens,
        cached_write_tokens,
        thought_tokens,
        source: "acp".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_backend_models::models::AttachedContextItem;

    #[test]
    fn mcp_needs_auth_notice_is_held_until_a_tool_call_names_its_server() {
        let notice = json!({
            "sessionUpdate": "notice",
            "severity": "info",
            "title": "MCP server \"example-mcp-dev\" needs authentication",
            "description": "Its tools are unavailable until the server is authenticated."
        });
        let mut held = held_mcp_notices_of(&notice);
        assert_eq!(held.len(), 1);

        let unrelated = json!({
            "sessionUpdate": "tool_call",
            "title": "Read file",
            "_meta": { "claudeCode": { "toolName": "Read" } }
        });
        assert!(release_mcp_notices_for(&mut held, &unrelated).is_empty());
        assert_eq!(held.len(), 1);

        let search = json!({
            "sessionUpdate": "tool_call",
            "title": "ToolSearch",
            "rawInput": { "query": "select:mcp__example-mcp-dev__whoami" }
        });
        let released: Vec<String> =
            release_mcp_notices_for(&mut held, &search).into_iter().map(|n| n.text).collect();
        assert!(held.is_empty());
        assert_eq!(
            released,
            vec![
                "\n\n> **MCP server \"example-mcp-dev\" needs authentication:** Its tools are unavailable until the server is authenticated.\n>\n> [Reconnect](<roger-action:mcp-reconnect:example-mcp-dev>)\n\n"
                    .to_string()
            ]
        );
    }

    #[test]
    fn grouped_mcp_failure_notice_releases_on_any_of_its_servers() {
        let notice = json!({
            "title": "2 MCP servers failed to start",
            "description": "The tools of \"miro\" and \"my server\" are unavailable in this session. boom"
        });
        let mut held = held_mcp_notices_of(&notice);
        assert_eq!(held[0].servers, vec!["miro", "my server"]);
        let call = json!({ "_meta": { "claudeCode": { "toolName": "mcp__my_server__list" } } });
        let released = release_mcp_notices_for(&mut held, &call);
        assert_eq!(released.len(), 1);
        assert!(released[0].text.contains("[Reconnect miro](<roger-action:mcp-reconnect:miro>)"));
    }

    #[test]
    fn mcp_sign_in_elicitation_becomes_a_held_sign_in_notice() {
        let params = json!({
            "sessionId": "s1",
            "mode": "url",
            "message": "Authenticate with MCP server linear",
            "url": "https://mcp.linear.app/authorize?client_id=a&state=b",
            "elicitationId": "mcp-oauth-1"
        });
        let notice = mcp_sign_in_of(&params, json!(7)).expect("sign-in");
        assert_eq!(notice.servers, vec!["linear"]);
        assert_eq!(
            notice.sign_in,
            Some(McpSignIn { rpc_id: json!(7), elicitation_id: "mcp-oauth-1".into() })
        );
        assert!(notice.text.contains(
            "[Sign in](<roger-action:open-url:https://mcp.linear.app/authorize?client_id=a&state=b>)"
        ));
        assert!(notice.text.contains("[Reconnect](<roger-action:mcp-reconnect:linear>)"));

        let form = json!({ "mode": "form", "message": "Pick one", "requestedSchema": {} });
        assert!(mcp_sign_in_of(&form, json!(8)).is_none());
        let http = json!({ "mode": "url", "message": "Authenticate with MCP server x", "url": "http://x", "elicitationId": "e" });
        assert!(mcp_sign_in_of(&http, json!(9)).is_none());
    }

    #[test]
    fn other_notices_are_not_held() {
        let notice = json!({ "title": "Task stopped by user", "description": "build." });
        assert!(held_mcp_notices_of(&notice).is_empty());
        assert_eq!(
            notice_markdown(&notice, None),
            "\n\n> **Task stopped by user:** build.\n\n"
        );
    }

    fn mk_agent(id: &str, transport: &str) -> AgentConfig {
        AgentConfig {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            transport: transport.to_string(),
            command: id.to_string(),
            args: vec![],
            env: HashMap::new(),
            default_model: String::new(),
            enabled: true,
            builtin: true,
        }
    }

    #[test]
    fn test_resolve_effective_permission_mode_per_subscription() {
        let mut settings = AppSettings {
            execution_mode: "Ask every time".to_string(),
            antigravity_permission_mode: "auto".to_string(),
            claude_permission_mode: "bypassPermissions".to_string(),
            acp_permission_mode: "bypass".to_string(),
            ..Default::default()
        };

        assert_eq!(
            resolve_effective_permission_mode(&mk_agent("agy", "acp"), &settings),
            ("auto".to_string(), false)
        );
        assert_eq!(
            resolve_effective_permission_mode(&mk_agent("claude", "acp"), &settings),
            ("bypassPermissions".to_string(), true)
        );
        assert_eq!(
            resolve_effective_permission_mode(&mk_agent("claude-cli", "claude_cli"), &settings),
            ("bypassPermissions".to_string(), true)
        );
        assert_eq!(
            resolve_effective_permission_mode(&mk_agent("mock", "acp"), &settings),
            ("bypass".to_string(), true)
        );

        settings.antigravity_permission_mode = "turbo".to_string();
        assert_eq!(
            resolve_effective_permission_mode(&mk_agent("agy", "acp"), &settings),
            ("bypass".to_string(), true)
        );

        settings.execution_mode = "Off".to_string();
        settings.acp_permission_mode = "default".to_string();
        assert_eq!(
            resolve_effective_permission_mode(&mk_agent("mock", "acp"), &settings),
            ("bypass".to_string(), true)
        );
    }

    #[test]
    fn test_parse_plan_entries_acp_v1_and_v2() {
        let v1 = json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "Inspect codebase", "priority": "HIGH", "status": "done" },
                { "content": "Update UI", "priority": "medium", "status": "in_progress" },
                { "content": "Run tests", "status": "pending" }
            ]
        });
        let entries = parse_plan_entries(&v1);
        assert_eq!(
            entries,
            vec![
                PlanEntry {
                    content: "Inspect codebase".into(),
                    status: "completed".into(),
                    priority: Some("high".into()),
                },
                PlanEntry {
                    content: "Update UI".into(),
                    status: "in_progress".into(),
                    priority: Some("medium".into()),
                },
                PlanEntry {
                    content: "Run tests".into(),
                    status: "pending".into(),
                    priority: None,
                },
            ]
        );

        let v2 = json!({
            "sessionUpdate": "plan_update",
            "plan": {
                "type": "items",
                "planId": "p1",
                "entries": [
                    { "content": "Refactor handler", "status": "failed" },
                    { "content": "Skip legacy step", "status": "cancelled" }
                ]
            }
        });
        let entries_v2 = parse_plan_entries(&v2);
        assert_eq!(entries_v2.len(), 2);
        assert_eq!(entries_v2[0].status, "failed");
        assert_eq!(entries_v2[1].status, "skipped");
    }

    #[test]
    fn test_extract_plan_entries_from_tool_call() {
        let update_steps = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc-1",
            "title": "update_steps",
            "rawInput": {
                "steps": [
                    { "title": "Read backend code", "status": "done" },
                    { "title": "Wire ACP plan", "status": "in_progress" }
                ]
            }
        });
        let parsed = extract_plan_entries_from_tool_call(&update_steps).expect("steps parsed");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].content, "Read backend code");
        assert_eq!(parsed[0].status, "completed");
        assert_eq!(parsed[1].status, "in_progress");

        let todo_write = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc-2",
            "title": "TodoWrite",
            "rawInput": {
                "todos": [
                    { "content": "Verify build", "status": "pending", "priority": "low" }
                ]
            }
        });
        let parsed_todos = extract_plan_entries_from_tool_call(&todo_write).expect("todos parsed");
        assert_eq!(parsed_todos.len(), 1);
        assert_eq!(parsed_todos[0].content, "Verify build");
        assert_eq!(parsed_todos[0].priority.as_deref(), Some("low"));

        let update_plan = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc-2b",
            "title": "update_plan",
            "rawInput": {
                "plan": [
                    { "step": "Upgrade step derivation", "status": "in_progress" }
                ]
            }
        });
        let parsed_plan = extract_plan_entries_from_tool_call(&update_plan).expect("plan parsed");
        assert_eq!(parsed_plan.len(), 1);
        assert_eq!(parsed_plan[0].content, "Upgrade step derivation");
        assert_eq!(parsed_plan[0].status, "in_progress");

        let unrelated = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc-3",
            "title": "Read file",
            "rawInput": { "path": "src/main.rs" }
        });
        assert!(extract_plan_entries_from_tool_call(&unrelated).is_none());
    }

    #[test]
    fn test_parse_acp_usage_update_and_prompt_result() {
        let update = json!({
            "sessionUpdate": "usage_update",
            "used": 11927,
            "size": 1048576,
            "_meta": {
                "antigravity": {
                    "turnUsage": {
                        "inputTokens": 11906,
                        "outputTokens": 21,
                        "cachedReadTokens": 500,
                        "cachedWriteTokens": 0,
                        "thoughtTokens": 19,
                        "totalTokens": 11927
                    }
                }
            }
        });
        let parsed = parse_acp_usage_update(&update).expect("usage parsed");
        assert_eq!(parsed.used, 11927);
        assert_eq!(parsed.size, 1048576);
        assert_eq!(parsed.input_tokens, Some(11906));
        assert_eq!(parsed.output_tokens, Some(21));
        assert_eq!(parsed.cached_read_tokens, Some(500));
        assert_eq!(parsed.thought_tokens, Some(19));
        assert_eq!(parsed.source, "acp");

        let result = json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 4200,
                "outputTokens": 300,
                "totalTokens": 4500
            }
        });
        let fallback = parse_prompt_result_usage(&result, Some(1_000_000), "claude-opus-5-5-high")
            .expect("prompt result usage parsed");
        assert_eq!(fallback.used, 4500);
        assert_eq!(fallback.size, 1_000_000);
        assert_eq!(fallback.input_tokens, Some(4200));
        assert_eq!(fallback.output_tokens, Some(300));
    }

    #[test]
    fn test_build_acp_prompt_preserves_full_context_across_agent_switches() {
        let mk_msg = |id: &str, role: &str, content: &str| ChatMessage {
            id: id.to_string(),
            chat_id: "c1".to_string(),
            role: role.to_string(),
            content: content.to_string(),
            model: None,
            attachments: vec![],
            thoughts: vec![],
            tool_calls: vec![],
            plan: vec![],
            context_items: vec![],
            hidden: false,
            created_at: "2026-12-16T00:00:00Z".to_string(),
        };

        let history = vec![
            mk_msg("u1", "user", "First question"),
            mk_msg("a1", "assistant", "Gemini answer"),
            mk_msg("u2", "user", "Follow up for Claude"),
            mk_msg("a2", "assistant", "Claude answer"),
            mk_msg("u3", "user", "Back to Gemini"),
        ];
        let tmp = Path::new("/tmp");

        // Fresh agent session (e.g. switching from Gemini to Claude): receives entire chat history
        let fresh_sent = HashSet::new();
        let fresh_prompt =
            build_acp_prompt(&history[..3], &fresh_sent, "", "", tmp, None, tmp, None, None);
        assert!(fresh_prompt.contains("Working directory: /tmp (no git repository — general computer task; scratch workspace for temporary files)"));
        assert!(fresh_prompt.contains("User: First question"));
        assert!(fresh_prompt.contains("Assistant: Gemini answer"));
        assert!(fresh_prompt.contains("User: Follow up for Claude"));

        let empty_ws_prompt =
            build_acp_prompt(&history[..1], &fresh_sent, "", "", tmp, None, Path::new(""), None, None);
        assert!(!empty_ws_prompt.contains("Working directory:"));

        // Normal same-agent next turn: skips only its own prior reply (a1) and sends u2
        let mut same_agent_sent = HashSet::new();
        same_agent_sent.insert("u1".to_string());
        let same_prompt =
            build_acp_prompt(&history[..3], &same_agent_sent, "", "", tmp, None, tmp, None, None);
        assert_eq!(same_prompt, "Follow up for Claude");

        // Switching back to original agent after another agent answered u2 -> a2:
        // skips its own a1, but includes the unseen u2 + a2 exchange plus u3
        let back_prompt =
            build_acp_prompt(&history, &same_agent_sent, "", "", tmp, None, tmp, None, None);
        assert!(!back_prompt.contains("Gemini answer"));
        assert!(back_prompt.contains("User: Follow up for Claude"));
        assert!(back_prompt.contains("Assistant: Claude answer"));
        assert!(back_prompt.contains("User: Back to Gemini"));

        // Orchestration note is injected on fresh session turns
        let settings = AppSettings::default();
        let claude_note = build_orchestration_note("claude", "opus-high", &settings);
        assert!(claude_note.contains("opus-high"));
        assert!(claude_note.contains("Agent"));
        assert!(claude_note.contains("sonnet"));

        let builder_meta = |builder: &ClaudeBuilder| {
            claude_builder_session_meta(builder)["claudeCode"]["options"]["agents"]
                [CLAUDE_BUILDER_AGENT]
                .clone()
        };
        let builder = builder_meta(&ClaudeBuilder::default());
        assert_eq!(builder["model"], "sonnet");
        assert_eq!(builder["effort"], "high");
        assert_eq!(builder["disallowedTools"], json!(["mcp__roger-task-worker"]));
        let haiku = builder_meta(&build_team::claude_builder_for(
            "orchestrator:opus-high+haiku-low",
            None,
        ));
        assert_eq!(haiku["model"], "haiku");
        assert_eq!(haiku["effort"], "low");

        let agy_settings = AppSettings {
            orchestration_medium_agent: "agy".to_string(),
            orchestration_medium_model: "gemini-4-helium-high".to_string(),
            ..Default::default()
        };
        let note = build_orchestration_note("agy", "gemini-4-neon-high", &agy_settings);
        let mixed_note = build_orchestration_note("claude", "opus-high", &agy_settings);
        assert!(mixed_note.contains("`builder` agent, which runs on Sonnet"));
        assert!(note.contains("gemini-4-neon-high"));
        assert!(note.contains("invoke_subagent"));
        assert!(note.contains("Gemini Helium (High)"));
        let orch_prompt = build_acp_prompt(
            &history[..1],
            &fresh_sent,
            "",
            "",
            tmp,
            None,
            tmp,
            None,
            Some(&note),
        );
        assert!(orch_prompt.contains("Orchestration mode (Roger)"));
    }

    #[test]
    fn issue_only_message_never_resends_an_earlier_messages_text() {
        let mk_msg = |id: &str, role: &str, content: &str, issue: Option<&str>| ChatMessage {
            id: id.to_string(),
            chat_id: "c1".to_string(),
            role: role.to_string(),
            content: content.to_string(),
            model: None,
            attachments: vec![],
            thoughts: vec![],
            tool_calls: vec![],
            plan: vec![],
            context_items: issue
                .map(|title| AttachedContextItem {
                    id: format!("linear:{title}"),
                    kind: "linear".to_string(),
                    ref_id: title.to_string(),
                    title: title.to_string(),
                    subtitle: String::new(),
                    url: None,
                    snippet: String::new(),
                    metadata: None,
                })
                .into_iter()
                .collect(),
            hidden: false,
            created_at: "2026-12-23T00:00:00Z".to_string(),
        };
        let tmp = Path::new("/tmp");
        let prompt = |history: &[ChatMessage], sent: &[&str]| {
            let sent: HashSet<String> = sent.iter().map(|id| id.to_string()).collect();
            build_acp_prompt(history, &sent, "", "", tmp, None, tmp, None, None)
        };

        let answered = [
            mk_msg("u1", "user", "Dark mode was scoped out", Some("ENG-165")),
            mk_msg("a1", "assistant", "Started thread", None),
            mk_msg("u2", "user", "", Some("ABC-700")),
        ];
        assert_eq!(prompt(&answered, &["u1"]), "[Attached context: linear ABC-700]");

        // An interrupted turn is never marked sent, so its message goes out with the next one.
        let interrupted = [
            mk_msg("u0", "user", "Earlier", None),
            mk_msg("u1", "user", "Dark mode was scoped out", Some("ENG-165")),
            mk_msg("u2", "user", "Plan this", Some("ABC-700")),
        ];
        assert_eq!(
            prompt(&interrupted, &["u0"]),
            "Dark mode was scoped out\n\n[Attached context: linear ENG-165]\n\nPlan this\n\n[Attached context: linear ABC-700]"
        );
    }

    #[test]
    fn decision_chat_readonly_permission_guardrails() {
        assert!(is_decision_chat_id("dchat_odec_123__q1"));
        assert!(is_decision_chat_id("schat_test"));
        assert!(is_decision_chat_id("schat_oschat_123"));
        assert!(is_decision_chat_id("aschat_oart_123__chat_1"));
        assert!(!is_decision_chat_id("otask_123"));
        assert!(!is_decision_chat_id("chat_123"));

        assert!(is_readonly_permission_request("read", "Read src/lib/api.ts"));
        assert!(is_readonly_permission_request("search", "Search repo for routes"));
        assert!(is_readonly_permission_request("fetch", "Fetch documentation"));
        assert!(is_readonly_permission_request("think", "Analyze options"));

        assert!(!is_readonly_permission_request("edit", "Edit file"));
        assert!(!is_readonly_permission_request("write", "Write config"));
        assert!(!is_readonly_permission_request("delete", "Delete temp file"));
        assert!(!is_readonly_permission_request("execute", "Run cargo test"));
        assert!(!is_readonly_permission_request("bash", "ls -la"));
        assert!(!is_readonly_permission_request("read", "Read and edit src/main.rs"));
        assert!(!is_readonly_permission_request("search", "Run command rg foo"));
        assert!(!is_readonly_permission_request("", "Read file"));

        let call = |name: &str| json!({ "kind": "other", "name": name, "title": CONFIRM_ONLY_CARD_TOOL });
        assert!(is_confirm_only_card_call(&call(CONFIRM_ONLY_CARD_TOOL)));
        for name in [
            "mcp__roger-integrations__slack_post",
            "mcp__other__workspace_repo_card",
            "mcp__roger-integrations__workspace_repo_card_apply",
            "Bash",
        ] {
            assert!(!is_confirm_only_card_call(&call(name)), "{name}");
        }
    }

    #[test]
    fn extra_dirs_normalization_and_claude_session_meta() {
        let normalized = normalize_extra_dirs(&[
            "  /tmp/b  ".to_string(),
            String::new(),
            "/tmp/a".to_string(),
            "/tmp/b".to_string(),
        ]);
        assert_eq!(normalized, vec!["/tmp/a".to_string(), "/tmp/b".to_string()]);

        assert!(claude_session_meta(None, &[]).is_none());

        let only_dirs = claude_session_meta(None, &normalized).unwrap();
        assert_eq!(
            only_dirs["claudeCode"]["options"]["additionalDirectories"],
            json!(["/tmp/a", "/tmp/b"])
        );
        assert!(only_dirs["claudeCode"]["options"].get("agents").is_none());

        let with_builder = claude_session_meta(Some(&ClaudeBuilder::default()), &normalized).unwrap();
        assert_eq!(
            with_builder["claudeCode"]["options"]["additionalDirectories"],
            json!(["/tmp/a", "/tmp/b"])
        );
        assert!(
            with_builder["claudeCode"]["options"]["agents"][CLAUDE_BUILDER_AGENT].is_object()
        );
    }

    #[tokio::test]
    async fn held_stream_text_is_flushed_in_order_around_tool_calls() {
        let secrets = SessionTokenStore::new();
        let env = BTreeMap::from([("FAKE_KEY".to_string(), "fake-value-123456".to_string())]);
        secrets.remember_secrets("chat-relay", &env);
        let (raw_tx, raw_rx) = mpsc::channel(64);
        let (tx, mut rx) = mpsc::channel(64);
        let relay = tokio::spawn(relay_redacted(secrets, "chat-relay".into(), raw_rx, tx));

        let call = ToolCallRecord {
            id: "tc-1".into(),
            title: "echo fake-value-123456".into(),
            diff: Some("+fake-value-123456".into()),
            ..parse_tool_call_record(&json!({}), true)
        };
        for event in [
            AcpStreamEvent::Delta("key: fake-val".into()),
            AcpStreamEvent::Thought("think fake-value-".into()),
            AcpStreamEvent::Delta("ue-123456 and fake".into()),
            AcpStreamEvent::Thought("123456 then f".into()),
            AcpStreamEvent::ToolCall(call),
            AcpStreamEvent::Delta("done fake-value".into()),
        ] {
            raw_tx.send(event).await.unwrap();
        }
        drop(raw_tx);
        relay.await.unwrap();

        let mut seen = Vec::new();
        while let Some(event) = rx.recv().await {
            seen.push(match event {
                AcpStreamEvent::Delta(t) => format!("text:{t}"),
                AcpStreamEvent::Thought(t) => format!("thought:{t}"),
                AcpStreamEvent::ToolCall(c) => format!("tool:{}:{}", c.title, c.diff.unwrap()),
                other => format!("{other:?}"),
            });
        }
        assert_eq!(
            seen,
            [
                "text:key: ",
                "thought:think ",
                "text:[secret:FAKE_KEY] and ",
                "thought:[secret:FAKE_KEY] then ",
                "thought:f",
                "text:fake",
                "tool:echo [secret:FAKE_KEY]:+[secret:FAKE_KEY]",
                "text:done ",
                "text:fake-value",
            ]
        );
    }
}
