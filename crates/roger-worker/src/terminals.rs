use crate::git_sync;
use crate::protocol::{
    WorkerCreateTerminalReq, WorkerCreateTerminalResp, WorkerTerminalHubMsg,
    WorkerTerminalWorkerMsg,
};
use roger_mcp::vault::drops::{KEYS_DONE_ENV, KEY_FILE_ENV_PREFIX};
use roger_runtime::terminal::{
    default_shell, pty_left_canonical_mode, resolve_cwd, run_pty_batch_reader, set_pty_size,
    spawn_login_shell, terminate_pid_tree, block_input, bracketed_paste_enabled, BlockInput,
    running_action_state, spawn_action, watch_action, ActionProgram, PendingBlock,
    MAX_SCROLLBACK_BYTES, PROMPT_WAIT_LIMIT,
};
use axum::extract::ws::{Message, WebSocket};
use axum::http::StatusCode;
use futures_util::StreamExt;
use roger_protocol::{
    delivery_for, validate_block, ActionState, BlockDelivery, TerminalEndReason, ToolId,
    MAX_TERMINALS_PER_MACHINE,
};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const MAX_WORKER_TERMINALS: usize = MAX_TERMINALS_PER_MACHINE;
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const DEFAULT_DETACHED_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const DEFAULT_REAP_INTERVAL: Duration = Duration::from_secs(5);
const DEFAULT_EXITED_RETENTION: Duration = Duration::from_secs(10 * 60);
const REPLAY_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct WorkerTerminalConfig {
    pub idle_timeout: Duration,
    pub detached_timeout: Duration,
    pub reap_interval: Duration,
    pub exited_retention: Duration,
}

impl Default for WorkerTerminalConfig {
    fn default() -> Self {
        Self {
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            detached_timeout: DEFAULT_DETACHED_TIMEOUT,
            reap_interval: DEFAULT_REAP_INTERVAL,
            exited_retention: DEFAULT_EXITED_RETENTION,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WorkerTerminalError {
    BadRequest(String),
    TooManyTerminals(String),
    NotFound(String),
    Internal(String),
}

impl WorkerTerminalError {
    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::TooManyTerminals(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::BadRequest(msg)
            | Self::TooManyTerminals(msg)
            | Self::NotFound(msg)
            | Self::Internal(msg) => msg,
        }
    }
}

enum TerminalStreamEvent {
    Output(Vec<u8>),
    Action(ActionState),
    Exit {
        exit_code: Option<i32>,
        reason: TerminalEndReason,
    },
}

struct WorkerTerminalSession {
    child_pid: u32,
    running: bool,
    exit_code: Option<i32>,
    end_reason: Option<TerminalEndReason>,
    exited_at: Option<Instant>,
    scrollback: Vec<u8>,
    write_file: Option<File>,
    last_activity: Instant,
    idle_timeout: Option<Duration>,
    detached_since: Option<Instant>,
    attachment_gen: u64,
    live_tx: Option<(u64, mpsc::UnboundedSender<TerminalStreamEvent>)>,
    action: Option<ActionState>,
}

impl WorkerTerminalSession {
    fn set_action(&mut self, state: ActionState) {
        if self.action == Some(state) {
            return;
        }
        self.action = Some(state);
        if let Some((_, tx)) = &self.live_tx {
            let _ = tx.send(TerminalStreamEvent::Action(state));
        }
    }

    fn wipe_scrollback(&mut self) {
        self.scrollback.fill(0);
        self.scrollback.clear();
        self.scrollback.shrink_to_fit();
    }
}

type SessionMap = HashMap<String, Arc<StdMutex<WorkerTerminalSession>>>;

#[derive(Clone)]
pub struct WorkerTerminalManager {
    sessions: Arc<StdMutex<SessionMap>>,
    data_dir: Option<PathBuf>,
}

fn record_output(session: &StdMutex<WorkerTerminalSession>, chunk: &[u8]) {
    let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
    if !guard.running {
        return;
    }
    guard.last_activity = Instant::now();
    guard.scrollback.extend_from_slice(chunk);
    if guard.scrollback.len() > MAX_SCROLLBACK_BYTES {
        let excess = guard.scrollback.len() - MAX_SCROLLBACK_BYTES;
        guard.scrollback.drain(0..excess);
    }
    if let Some((_, ref tx)) = guard.live_tx {
        let _ = tx.send(TerminalStreamEvent::Output(chunk.to_vec()));
    }
}

fn is_bidi_override(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

pub fn validate_terminal_command(raw: &str) -> Result<Option<String>, String> {
    if raw.chars().any(|c| c == '\n' || c == '\r' || c.is_control() || is_bidi_override(c)) {
        return Err(
            "Terminal command must be a single line without control or directional override characters"
                .to_string(),
        );
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(trimmed.to_string()))
}

fn current_account_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "worker".to_string())
}

impl Default for WorkerTerminalManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerTerminalManager {
    pub fn new() -> Self {
        Self::with_config(WorkerTerminalConfig::default())
    }

    pub fn with_config(config: WorkerTerminalConfig) -> Self {
        let sessions = Arc::new(StdMutex::new(HashMap::new()));
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let weak = Arc::downgrade(&sessions);
            handle.spawn(reaper_loop(weak, config));
        }
        Self {
            sessions,
            data_dir: None,
        }
    }

    pub fn in_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.data_dir = Some(data_dir);
        self
    }

    pub fn open_count(&self) -> u32 {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .values()
            .filter(|s| s.lock().ok().is_some_and(|inner| inner.running))
            .count() as u32
    }

    pub fn has_open_terminals(&self) -> bool {
        self.open_count() > 0
    }

    pub fn is_running(&self, id: &str) -> bool {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .get(id)
            .is_some_and(|s| s.lock().unwrap_or_else(|e| e.into_inner()).running)
    }

    pub fn exists(&self, id: &str) -> bool {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        guard.contains_key(id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn idle_timeout_override(&self, id: &str) -> Option<Duration> {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = guard.get(id)?.lock().unwrap_or_else(|e| e.into_inner());
        session.idle_timeout
    }

    pub async fn create_session(
        &self,
        req: WorkerCreateTerminalReq,
    ) -> Result<WorkerCreateTerminalResp, WorkerTerminalError> {
        let id = req.id.trim().to_string();
        if id.is_empty() || id.len() > 128 {
            return Err(WorkerTerminalError::BadRequest(
                "Terminal id must be 1 to 128 characters".to_string(),
            ));
        }
        let runnable_cmd = match req.command.as_deref() {
            Some(raw) => validate_terminal_command(raw).map_err(WorkerTerminalError::BadRequest)?,
            None => None,
        };
        if req.block.is_some() && runnable_cmd.is_some() {
            return Err(WorkerTerminalError::BadRequest(
                "A terminal can't have both a command and a block".to_string(),
            ));
        }
        let action = match (&req.install, &runnable_cmd) {
            (Some(_), _) if req.block.is_some() || runnable_cmd.is_some() => {
                return Err(WorkerTerminalError::BadRequest(
                    "An install can't have its own command or block".to_string(),
                ));
            }
            (Some(install), _)
                if install.tools.is_empty() || install.tools.contains(&ToolId::Unknown) =>
            {
                return Err(WorkerTerminalError::BadRequest(
                    "This worker doesn't know that tool".to_string(),
                ));
            }
            (Some(install), _) => Some(ActionProgram::Install(install.clone())),
            (None, Some(command)) if req.run_as_action => {
                Some(ActionProgram::Shell(command.clone()))
            }
            _ => None,
        };
        let block = match req.block.as_ref() {
            Some(block) => {
                let code = validate_block(&block.lang, &block.code)
                    .map_err(WorkerTerminalError::BadRequest)?;
                let delivery = match block.delivery {
                    BlockDelivery::Run => delivery_for(&code),
                    BlockDelivery::Paste => BlockDelivery::Paste,
                };
                Some(PendingBlock { code, delivery })
            }
            None => None,
        };
        let worktree = match (&block, &req.folder, &self.data_dir) {
            (Some(_), Some(folder), Some(data_dir)) => Some(
                git_sync::worktree_path(data_dir, &folder.repo_slug, &folder.branch)
                    .map_err(WorkerTerminalError::BadRequest)?,
            ),
            _ => None,
        };
        let key_files: Vec<(&str, &str)> = req
            .key_files
            .iter()
            .map(|(name, path)| (name.as_str(), path.as_str()))
            .collect();
        if let Some((name, _)) = key_files
            .iter()
            .find(|(name, _)| *name != KEYS_DONE_ENV && !name.starts_with(KEY_FILE_ENV_PREFIX))
        {
            return Err(WorkerTerminalError::BadRequest(format!(
                "'{name}' is not a key file variable"
            )));
        }

        {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if guard.contains_key(&id) {
                return Err(WorkerTerminalError::BadRequest(format!(
                    "Terminal session '{id}' already exists"
                )));
            }
            let running = guard
                .values()
                .filter(|s| s.lock().ok().is_some_and(|inner| inner.running))
                .count();
            if running >= MAX_WORKER_TERMINALS {
                return Err(WorkerTerminalError::TooManyTerminals(format!(
                    "Worker terminal limit reached ({MAX_WORKER_TERMINALS} open terminals)"
                )));
            }
        }

        let cols = req.cols.clamp(10, 500);
        let rows = req.rows.clamp(2, 200);
        let cwd = resolve_cwd(worktree.as_deref().and_then(|path| path.to_str()));

        let (master_fd, read_fd, mut child) = match &action {
            Some(program) => spawn_action(&cwd, program, &key_files, cols, rows),
            None => spawn_login_shell(&cwd, cols, rows, &key_files, block.is_some()),
        }
        .map_err(WorkerTerminalError::Internal)?;
        let child_pid = child.id();
        // SAFETY: `master_fd` is a uniquely owned open fd returned by `spawn_login_shell`.
        let write_file = unsafe { File::from_raw_fd(master_fd) };
        // SAFETY: `read_fd` is a distinct, uniquely owned open fd returned by `spawn_login_shell`.
        let read_file = unsafe { File::from_raw_fd(read_fd) };

        let now = Instant::now();
        let inner = Arc::new(StdMutex::new(WorkerTerminalSession {
            child_pid,
            running: true,
            exit_code: None,
            end_reason: None,
            exited_at: None,
            scrollback: action
                .as_ref()
                .map_or_else(|| Vec::with_capacity(8192), ActionProgram::first_line),
            write_file: Some(write_file),
            last_activity: now,
            idle_timeout: req.idle_timeout_secs.map(Duration::from_secs),
            detached_since: Some(now),
            attachment_gen: 0,
            live_tx: None,
            action: action.is_some().then_some(ActionState::Running),
        }));

        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let running = guard
                .values()
                .filter(|s| s.lock().ok().is_some_and(|item| item.running))
                .count();
            if guard.contains_key(&id) || running >= MAX_WORKER_TERMINALS {
                drop(guard);
                let _ = child.kill();
                let _ = child.wait();
                if running >= MAX_WORKER_TERMINALS {
                    return Err(WorkerTerminalError::TooManyTerminals(format!(
                        "Worker terminal limit reached ({MAX_WORKER_TERMINALS} open terminals)"
                    )));
                }
                return Err(WorkerTerminalError::BadRequest(format!(
                    "Terminal session '{id}' already exists"
                )));
            }
            guard.insert(id.clone(), inner.clone());
        }

        let reader_inner = inner.clone();
        let thread_label: String = id.chars().take(8).collect();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("wpty-{thread_label}"))
            .spawn(move || {
                run_pty_batch_reader(read_file, |chunk| record_output(&reader_inner, chunk));

                let exit_code = child.wait().ok().map(|s| {
                    s.code()
                        .unwrap_or_else(|| s.signal().map(|sig| 128 + sig).unwrap_or(1))
                });
                let mut guard = reader_inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.running = false;
                guard.write_file = None;
                guard.exit_code = exit_code;
                if guard.exited_at.is_none() {
                    guard.exited_at = Some(Instant::now());
                }
                let reason = guard.end_reason.unwrap_or(TerminalEndReason::Exited);
                guard.end_reason = Some(reason);
                if guard.action.is_some() {
                    guard.set_action(ActionState::from_exit(exit_code));
                } else {
                    guard.wipe_scrollback();
                }
                if let Some((_, tx)) = guard.live_tx.take() {
                    let _ = tx.send(TerminalStreamEvent::Exit { exit_code, reason });
                }
            })
        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(&id);
            return Err(WorkerTerminalError::Internal(format!(
                "failed to spawn worker PTY reader thread: {e}"
            )));
        }

        if action.is_some() {
            let watched = inner.clone();
            watch_action(move || {
                let mut guard = watched.lock().unwrap_or_else(|e| e.into_inner());
                if !guard.running {
                    return false;
                }
                if let Some(file) = guard.write_file.as_ref() {
                    let state =
                        running_action_state(file.as_raw_fd(), guard.last_activity.elapsed());
                    guard.set_action(state);
                }
                true
            })
            .map_err(WorkerTerminalError::Internal)?;
        } else if let Some(cmd_text) = runnable_cmd {
            let mgr = self.clone();
            let sid = id.clone();
            tokio::spawn(async move {
                if mgr.wait_for_prompt(&sid).await {
                    let payload = format!("{cmd_text}\n");
                    let _ = mgr.write_input(&sid, payload.as_bytes()).await;
                }
            });
        }

        let folder = block.is_some().then(|| cwd.clone());
        if let Some(block) = block {
            let mgr = self.clone();
            let sid = id.clone();
            tokio::spawn(async move { mgr.deliver_block(&sid, block).await });
        }

        Ok(WorkerCreateTerminalResp {
            id,
            account: current_account_name(),
            cols,
            rows,
            folder,
        })
    }

    async fn deliver_block(&self, id: &str, block: PendingBlock) {
        if !self.wait_for_prompt(id).await {
            return;
        }
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(id).cloned()
        };
        let Some(session) = session else {
            return;
        };
        let paste_enabled = || {
            let guard = session.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .running
                .then(|| bracketed_paste_enabled(&guard.scrollback))
        };
        match block_input(&block, paste_enabled).await {
            Some(BlockInput::Type(bytes)) => {
                if let Err(err) = self.write_input(id, &bytes).await {
                    eprintln!(
                        "[worker-terminal] could not send a block to {id}: {}",
                        err.message()
                    );
                }
            }
            Some(BlockInput::Refuse(notice)) => record_output(&session, notice.as_bytes()),
            None => {}
        }
    }

    async fn wait_for_prompt(&self, id: &str) -> bool {
        let shell = default_shell();
        if !["zsh", "bash", "fish"]
            .iter()
            .any(|name| shell.ends_with(name))
        {
            tokio::time::sleep(Duration::from_millis(120)).await;
            return true;
        }

        let started = tokio::time::Instant::now();
        while started.elapsed() < PROMPT_WAIT_LIMIT {
            let session = {
                let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                guard.get(id).cloned()
            };
            let Some(session) = session else {
                return false;
            };
            let ready = {
                let guard = session.lock().unwrap_or_else(|e| e.into_inner());
                if !guard.running {
                    return false;
                }
                match guard.write_file.as_ref() {
                    Some(file) => pty_left_canonical_mode(file.as_raw_fd()),
                    None => return false,
                }
            };
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        true
    }

    pub async fn write_input(&self, id: &str, data: &[u8]) -> Result<(), WorkerTerminalError> {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(id).cloned()
        }
        .ok_or_else(|| WorkerTerminalError::NotFound("terminal session not found".to_string()))?;

        let mut file = {
            let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.running {
                return Err(WorkerTerminalError::BadRequest(
                    "terminal session has exited".to_string(),
                ));
            }
            guard.last_activity = Instant::now();
            guard
                .write_file
                .as_ref()
                .ok_or_else(|| {
                    WorkerTerminalError::BadRequest("terminal session has exited".to_string())
                })?
                .try_clone()
                .map_err(|e| {
                    WorkerTerminalError::Internal(format!("failed to clone terminal handle: {e}"))
                })?
        };
        let bytes = data.to_vec();
        tokio::task::spawn_blocking(move || file.write_all(&bytes).and_then(|_| file.flush()))
            .await
            .map_err(|e| WorkerTerminalError::Internal(format!("terminal write task failed: {e}")))?
            .map_err(|e| WorkerTerminalError::Internal(format!("failed to write to terminal: {e}")))
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), WorkerTerminalError> {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(id).cloned()
        }
        .ok_or_else(|| WorkerTerminalError::NotFound("terminal session not found".to_string()))?;

        let guard = session.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(file) = guard.write_file.as_ref() {
            set_pty_size(file.as_raw_fd(), cols.clamp(10, 500), rows.clamp(2, 200))
                .map_err(WorkerTerminalError::Internal)?;
        }
        Ok(())
    }

    pub async fn delete_session(&self, id: &str) -> bool {
        let session = {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(id)
        };
        let Some(session) = session else {
            return false;
        };
        stop_session(session, TerminalEndReason::EndedByUser).await;
        true
    }

    pub async fn handle_ws_stream(&self, id: String, mut socket: WebSocket) {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&id).cloned()
        };
        let Some(session) = session else {
            let _ = socket.send(Message::Close(None)).await;
            return;
        };

        enum AttachState {
            Exited {
                exit_code: Option<i32>,
                reason: TerminalEndReason,
                action: Option<(ActionState, Vec<u8>)>,
            },
            Attached {
                gen: u64,
                replay: Vec<u8>,
                action: Option<ActionState>,
                rx: mpsc::UnboundedReceiver<TerminalStreamEvent>,
            },
        }

        let attach_state = {
            let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.running {
                AttachState::Exited {
                    exit_code: guard.exit_code,
                    reason: guard.end_reason.unwrap_or(TerminalEndReason::Exited),
                    action: guard.action.map(|state| (state, guard.scrollback.clone())),
                }
            } else {
                let (tx, rx) = mpsc::unbounded_channel();
                guard.attachment_gen = guard.attachment_gen.wrapping_add(1);
                let gen = guard.attachment_gen;
                guard.live_tx = Some((gen, tx));
                guard.detached_since = None;
                let replay = guard.scrollback.clone();
                AttachState::Attached {
                    gen,
                    replay,
                    action: guard.action,
                    rx,
                }
            }
        };

        let (gen, replay, action, mut rx) = match attach_state {
            AttachState::Exited {
                exit_code,
                reason,
                action,
            } => {
                if let Some((state, output)) = action {
                    let sent = send_msg(
                        &mut socket,
                        &WorkerTerminalWorkerMsg::Attached {
                            replay_bytes: output.len(),
                        },
                    )
                    .await
                        && send_replay(&mut socket, &output).await
                        && send_msg(&mut socket, &WorkerTerminalWorkerMsg::Action { state }).await;
                    if !sent {
                        return;
                    }
                }
                if let Ok(text) =
                    serde_json::to_string(&WorkerTerminalWorkerMsg::Exit { exit_code, reason })
                {
                    let _ = socket.send(Message::Text(text.into())).await;
                }
                let _ = socket.send(Message::Close(None)).await;
                return;
            }
            AttachState::Attached {
                gen,
                replay,
                action,
                rx,
            } => (gen, replay, action, rx),
        };

        let attached = WorkerTerminalWorkerMsg::Attached {
            replay_bytes: replay.len(),
        };
        let mut sent =
            send_msg(&mut socket, &attached).await && send_replay(&mut socket, &replay).await;
        if let (true, Some(state)) = (sent, action) {
            sent = send_msg(&mut socket, &WorkerTerminalWorkerMsg::Action { state }).await;
        }
        if !sent {
            self.detach_session(&session, gen);
            return;
        }

        loop {
            tokio::select! {
                ev = rx.recv() => {
                    match ev {
                        Some(TerminalStreamEvent::Output(bytes)) => {
                            if socket.send(Message::Binary(bytes.into())).await.is_err() {
                                break;
                            }
                        }
                        Some(TerminalStreamEvent::Action(state)) => {
                            let msg = WorkerTerminalWorkerMsg::Action { state };
                            if !send_msg(&mut socket, &msg).await {
                                break;
                            }
                        }
                        Some(TerminalStreamEvent::Exit { exit_code, reason }) => {
                            if let Ok(text) = serde_json::to_string(&WorkerTerminalWorkerMsg::Exit {
                                exit_code,
                                reason,
                            }) {
                                let _ = socket.send(Message::Text(text.into())).await;
                            }
                            let _ = socket.send(Message::Close(None)).await;
                            break;
                        }
                        None => break,
                    }
                }
                incoming = socket.next() => {
                    match incoming {
                        Some(Ok(Message::Binary(data))) => {
                            if !data.is_empty() {
                                let _ = self.write_input(&id, &data).await;
                            }
                        }
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(msg) = serde_json::from_str::<WorkerTerminalHubMsg>(&text) {
                                match msg {
                                    WorkerTerminalHubMsg::Resize { cols, rows } => {
                                        let _ = self.resize(&id, cols, rows);
                                    }
                                }
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            if socket.send(Message::Pong(payload)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    }
                }
            }
        }

        self.detach_session(&session, gen);
    }

    fn detach_session(&self, session: &Arc<StdMutex<WorkerTerminalSession>>, gen: u64) {
        let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
        if guard.live_tx.as_ref().is_some_and(|(g, _)| *g == gen) {
            guard.live_tx = None;
            if guard.running {
                guard.detached_since = Some(Instant::now());
            }
        }
    }
}

async fn send_msg(socket: &mut WebSocket, msg: &WorkerTerminalWorkerMsg) -> bool {
    match serde_json::to_string(msg) {
        Ok(text) => socket.send(Message::Text(text.into())).await.is_ok(),
        Err(e) => {
            eprintln!("[worker-terminal] could not encode a message: {e}");
            false
        }
    }
}

async fn send_replay(socket: &mut WebSocket, output: &[u8]) -> bool {
    for chunk in output.chunks(REPLAY_CHUNK_BYTES) {
        if socket.send(Message::Binary(chunk.to_vec().into())).await.is_err() {
            return false;
        }
    }
    true
}

async fn stop_session(session: Arc<StdMutex<WorkerTerminalSession>>, reason: TerminalEndReason) {
    let (pid, was_running, live_tx) = {
        let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
        let pid = guard.child_pid as libc::pid_t;
        let was_running = guard.running;
        guard.running = false;
        guard.write_file = None;
        if guard.end_reason.is_none() {
            guard.end_reason = Some(reason);
        }
        if guard.exited_at.is_none() {
            guard.exited_at = Some(Instant::now());
        }
        if guard.action.is_some() && was_running {
            guard.set_action(ActionState::Failed { exit_code: None });
        }
        guard.wipe_scrollback();
        let tx = guard.live_tx.take().map(|(_, tx)| tx);
        (pid, was_running, tx)
    };

    if let Some(tx) = live_tx {
        let _ = tx.send(TerminalStreamEvent::Exit {
            exit_code: None,
            reason,
        });
    }

    if pid > 0 && was_running {
        terminate_pid_tree(pid, || {
            session.lock().ok().is_some_and(|g| !g.running)
        })
        .await;
    }
}

async fn reaper_loop(sessions: Weak<StdMutex<SessionMap>>, config: WorkerTerminalConfig) {
    let interval = config.reap_interval.max(Duration::from_millis(20));
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        let Some(map_arc) = sessions.upgrade() else {
            break;
        };
        let now = Instant::now();
        let mut to_stop: Vec<(Arc<StdMutex<WorkerTerminalSession>>, TerminalEndReason)> = Vec::new();
        {
            let mut map = map_arc.lock().unwrap_or_else(|e| e.into_inner());
            let mut expired_ids = Vec::new();
            for (id, sess) in map.iter() {
                let guard = sess.lock().unwrap_or_else(|e| e.into_inner());
                if guard.running {
                    let idle_timeout = guard.idle_timeout.unwrap_or(config.idle_timeout);
                    if now.saturating_duration_since(guard.last_activity) >= idle_timeout {
                        to_stop.push((sess.clone(), TerminalEndReason::Idle));
                    } else if guard
                        .detached_since
                        .is_some_and(|t| now.saturating_duration_since(t) >= config.detached_timeout)
                    {
                        to_stop.push((sess.clone(), TerminalEndReason::LinkLost));
                    }
                } else if guard
                    .exited_at
                    .is_some_and(|t| now.saturating_duration_since(t) >= config.exited_retention)
                {
                    expired_ids.push(id.clone());
                }
            }
            for id in expired_ids {
                if let Some(session) = map.remove(&id) {
                    let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
                    guard.wipe_scrollback();
                }
            }
        }
        for (sess, reason) in to_stop {
            stop_session(sess, reason).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{
        WorkerProbeResponse, WorkerSetRuntimeEnvReq, WorkerSetRuntimeEnvResp,
    };
    use crate::server::{
        build_worker_router, no_extra_routes, spawn_worker_with_state_for_test, WorkerServerConfig,
        WorkerServerState,
    };
    use futures_util::SinkExt;
    use std::net::IpAddr;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    #[test]
    fn validate_terminal_command_rejects_multiline_controls_and_bidi() {
        assert_eq!(
            validate_terminal_command("  echo hello  ").unwrap(),
            Some("echo hello".to_string())
        );
        assert_eq!(validate_terminal_command("   ").unwrap(), None);
        assert!(validate_terminal_command("echo a\necho b").is_err());
        assert!(validate_terminal_command("echo a\recho b").is_err());
        assert!(validate_terminal_command("echo \x1b[31mred").is_err());
        assert!(validate_terminal_command("echo \u{202E}evil").is_err());
        assert!(validate_terminal_command("echo \u{2066}bidi").is_err());
    }

    async fn connect_terminal_ws(
        addr: std::net::SocketAddr,
        token: &str,
        id: &str,
    ) -> tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    > {
        let mut req = format!("ws://{addr}/worker/terminals/{id}/stream")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let (ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        ws
    }

    #[tokio::test]
    async fn create_stream_input_resize_exit_and_reattach_over_http_ws() {
        let dir = std::env::temp_dir().join(format!("roger-wterm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = "rgw_term_test_token".to_string();
        let (addr, _state, handle) =
            spawn_worker_with_state_for_test(dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let client = reqwest::Client::new();
        let probe: WorkerProbeResponse = client
            .get(format!("http://{addr}/worker/probe"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(probe.capabilities.supports_terminal);
        assert_eq!(probe.telemetry.open_terminals, 0);

        let create_resp = client
            .post(format!("http://{addr}/worker/terminals"))
            .bearer_auth(&token)
            .json(&WorkerCreateTerminalReq {
                id: "term-1".to_string(),
                command: None,
                cols: 80,
                rows: 24,
                key_files: Default::default(),
                idle_timeout_secs: None,
                install: None,
                run_as_action: false,
                block: None,
                folder: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::OK);
        let created: WorkerCreateTerminalResp = create_resp.json().await.unwrap();
        assert_eq!(created.id, "term-1");
        assert!(!created.account.is_empty());

        let probe2: WorkerProbeResponse = client
            .get(format!("http://{addr}/worker/probe"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(probe2.telemetry.open_terminals, 1);

        let mut ws = connect_terminal_ws(addr, &token, "term-1").await;
        let first = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let WsMessage::Text(attached_json) = first else {
            panic!("expected Attached text frame, got {first:?}");
        };
        let attached: WorkerTerminalWorkerMsg = serde_json::from_str(&attached_json).unwrap();
        assert!(matches!(attached, WorkerTerminalWorkerMsg::Attached { .. }));

        let resize_text =
            serde_json::to_string(&WorkerTerminalHubMsg::Resize { cols: 100, rows: 30 }).unwrap();
        ws.send(WsMessage::Text(resize_text.into())).await.unwrap();
        ws.send(WsMessage::Binary(b"echo ROGER_WTERM_OK\n".to_vec().into()))
            .await
            .unwrap();

        let mut collected = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(Ok(WsMessage::Binary(bytes)))) =
                tokio::time::timeout(Duration::from_millis(200), ws.next()).await
            {
                collected.extend_from_slice(&bytes);
                if String::from_utf8_lossy(&collected).contains("ROGER_WTERM_OK") {
                    break;
                }
            }
        }
        assert!(
            String::from_utf8_lossy(&collected).contains("ROGER_WTERM_OK"),
            "expected marker in live stream, got: {}",
            String::from_utf8_lossy(&collected)
        );

        let _ = ws.close(None).await;
        drop(ws);

        let mut ws2 = connect_terminal_ws(addr, &token, "term-1").await;
        let reattach_first = tokio::time::timeout(Duration::from_secs(5), ws2.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let WsMessage::Text(reattach_json) = reattach_first else {
            panic!("expected Attached text frame on reattach");
        };
        let WorkerTerminalWorkerMsg::Attached { replay_bytes } =
            serde_json::from_str(&reattach_json).unwrap()
        else {
            panic!("expected Attached message");
        };
        assert!(replay_bytes > 0);

        let mut replayed = Vec::new();
        while replayed.len() < replay_bytes {
            let msg = tokio::time::timeout(Duration::from_secs(5), ws2.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            if let WsMessage::Binary(b) = msg {
                replayed.extend_from_slice(&b);
            }
        }
        assert!(
            String::from_utf8_lossy(&replayed).contains("ROGER_WTERM_OK"),
            "expected marker in reattach replay"
        );

        ws2.send(WsMessage::Binary(b"exit 0\n".to_vec().into()))
            .await
            .unwrap();

        let mut saw_exit = None;
        let exit_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < exit_deadline {
            match tokio::time::timeout(Duration::from_millis(200), ws2.next()).await {
                Ok(Some(Ok(WsMessage::Text(txt)))) => {
                    if let Ok(WorkerTerminalWorkerMsg::Exit { exit_code, reason }) =
                        serde_json::from_str(&txt)
                    {
                        saw_exit = Some((exit_code, reason));
                        break;
                    }
                }
                Ok(Some(Ok(WsMessage::Binary(_)))) => {}
                Ok(None) => break,
                _ => {}
            }
        }
        assert_eq!(saw_exit, Some((Some(0), TerminalEndReason::Exited)));

        let mut ws3 = connect_terminal_ws(addr, &token, "term-1").await;
        let exited_frame = tokio::time::timeout(Duration::from_secs(5), ws3.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let WsMessage::Text(exited_json) = exited_frame else {
            panic!("expected Exit frame when reattaching to exited terminal");
        };
        let exited_msg: WorkerTerminalWorkerMsg = serde_json::from_str(&exited_json).unwrap();
        assert!(matches!(
            exited_msg,
            WorkerTerminalWorkerMsg::Exit {
                exit_code: Some(0),
                reason: TerminalEndReason::Exited
            }
        ));

        let del = client
            .delete(format!("http://{addr}/worker/terminals/term-1"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), StatusCode::OK);

        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn worker_terminal_cap_of_eight_and_delete_process_tree_cleanup() {
        let dir = std::env::temp_dir().join(format!("roger-wcap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = "rgw_cap_token".to_string();
        let (addr, state, handle) =
            spawn_worker_with_state_for_test(dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let client = reqwest::Client::new();
        for idx in 0..MAX_WORKER_TERMINALS {
            let resp = client
                .post(format!("http://{addr}/worker/terminals"))
                .bearer_auth(&token)
                .json(&WorkerCreateTerminalReq {
                    id: format!("cap-{idx}"),
                    command: None,
                    cols: 80,
                    rows: 24,
                    key_files: Default::default(),
                    idle_timeout_secs: None,
                    install: None,
                    run_as_action: false,
                    block: None,
                    folder: None,
                })
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
        assert_eq!(state.terminals.open_count(), MAX_WORKER_TERMINALS as u32);

        let overflow = client
            .post(format!("http://{addr}/worker/terminals"))
            .bearer_auth(&token)
            .json(&WorkerCreateTerminalReq {
                id: "cap-overflow".to_string(),
                command: None,
                cols: 80,
                rows: 24,
                key_files: Default::default(),
                idle_timeout_secs: None,
                install: None,
                run_as_action: false,
                block: None,
                folder: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(overflow.status(), StatusCode::TOO_MANY_REQUESTS);

        let pid_file = dir.join("child.pid");
        let cmd = format!("sleep 60 & echo $! > {}\n", pid_file.display());
        assert!(state.terminals.wait_for_prompt("cap-0").await);
        state
            .terminals
            .write_input("cap-0", cmd.as_bytes())
            .await
            .unwrap();

        let mut child_pid: Option<libc::pid_t> = None;
        for _ in 0..100 {
            if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                if let Ok(p) = raw.trim().parse::<libc::pid_t>() {
                    child_pid = Some(p);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let child_pid = child_pid.expect("background sleep pid was not written");

        let del = client
            .delete(format!("http://{addr}/worker/terminals/cap-0"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), StatusCode::OK);
        assert_eq!(
            state.terminals.open_count(),
            (MAX_WORKER_TERMINALS - 1) as u32
        );

        let mut child_gone = false;
        for _ in 0..40 {
            // SAFETY: `kill(child_pid, 0)` probes whether the spawned test child still exists.
            if unsafe { libc::kill(child_pid, 0) != 0 } {
                child_gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(child_gone, "descendant process {child_pid} survived delete");

        let remaining: Vec<String> = (1..MAX_WORKER_TERMINALS)
            .map(|idx| format!("cap-{idx}"))
            .collect();
        futures_util::future::join_all(
            remaining.iter().map(|id| state.terminals.delete_session(id)),
        )
        .await;
        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn reaper_stops_detached_and_idle_terminals() {
        let detached_mgr = WorkerTerminalManager::with_config(WorkerTerminalConfig {
            idle_timeout: Duration::from_secs(60),
            detached_timeout: Duration::from_millis(180),
            reap_interval: Duration::from_millis(40),
            exited_retention: Duration::from_secs(60),
        });
        detached_mgr
            .create_session(WorkerCreateTerminalReq {
                id: "detached-1".to_string(),
                command: None,
                cols: 80,
                rows: 24,
                key_files: Default::default(),
                idle_timeout_secs: None,
                install: None,
                run_as_action: false,
                block: None,
                folder: None,
            })
            .await
            .unwrap();
        assert_eq!(detached_mgr.open_count(), 1);

        let mut reaped_detached = false;
        for _ in 0..60 {
            if detached_mgr.open_count() == 0 {
                reaped_detached = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(reaped_detached, "detached terminal was not reaped");
        {
            let map = detached_mgr.sessions.lock().unwrap();
            let sess = map.get("detached-1").unwrap().lock().unwrap();
            assert_eq!(sess.end_reason, Some(TerminalEndReason::LinkLost));
            assert!(sess.scrollback.is_empty());
        }

        let idle_mgr = WorkerTerminalManager::with_config(WorkerTerminalConfig {
            idle_timeout: Duration::from_millis(220),
            detached_timeout: Duration::from_secs(60),
            reap_interval: Duration::from_millis(40),
            exited_retention: Duration::from_secs(60),
        });
        idle_mgr
            .create_session(WorkerCreateTerminalReq {
                id: "idle-1".to_string(),
                command: None,
                cols: 80,
                rows: 24,
                key_files: Default::default(),
                idle_timeout_secs: None,
                install: None,
                run_as_action: false,
                block: None,
                folder: None,
            })
            .await
            .unwrap();
        {
            let map = idle_mgr.sessions.lock().unwrap();
            let mut sess = map.get("idle-1").unwrap().lock().unwrap();
            sess.detached_since = None;
        }

        let mut reaped_idle = false;
        for _ in 0..80 {
            if idle_mgr.open_count() == 0 {
                reaped_idle = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(reaped_idle, "idle terminal was not reaped");
        {
            let map = idle_mgr.sessions.lock().unwrap();
            let sess = map.get("idle-1").unwrap().lock().unwrap();
            assert_eq!(sess.end_reason, Some(TerminalEndReason::Idle));
            assert!(sess.scrollback.is_empty());
        }
    }

    #[tokio::test]
    async fn per_session_idle_timeout_overrides_the_worker_default() {
        let manager = |idle_timeout| {
            WorkerTerminalManager::with_config(WorkerTerminalConfig {
                idle_timeout,
                detached_timeout: Duration::from_secs(60),
                reap_interval: Duration::from_millis(40),
                exited_retention: Duration::from_secs(60),
            })
        };
        let request = |id: &str, idle_timeout_secs| WorkerCreateTerminalReq {
            block: None,
            folder: None,
            id: id.to_string(),
            command: None,
            cols: 80,
            rows: 24,
            key_files: Default::default(),
            idle_timeout_secs,
            install: None,
            run_as_action: false,
        };
        let long_default = manager(Duration::from_secs(60));
        long_default
            .create_session(request("short", Some(1)))
            .await
            .unwrap();
        long_default
            .create_session(request("default", None))
            .await
            .unwrap();
        let short_default = manager(Duration::from_millis(200));
        short_default
            .create_session(request("long", Some(60)))
            .await
            .unwrap();

        for _ in 0..100 {
            if long_default.open_count() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(long_default.open_count(), 1);
        assert_eq!(short_default.open_count(), 1);
        {
            let map = long_default.sessions.lock().unwrap();
            let short = map.get("short").unwrap().lock().unwrap();
            assert_eq!(short.end_reason, Some(TerminalEndReason::Idle));
        }
        long_default.delete_session("default").await;
        short_default.delete_session("long").await;
    }

    #[tokio::test]
    async fn worker_env_endpoint_validates_names_and_respects_allow_terminals() {
        let dir = std::env::temp_dir().join(format!("roger-wenv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = "rgw_env_token".to_string();
        let (addr, _state, handle) =
            spawn_worker_with_state_for_test(dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let client = reqwest::Client::new();
        for forbidden in ["PATH", "ROGER_AUTH_TOKEN", "LD_PRELOAD", "lowercase_key"] {
            let resp = client
                .post(format!("http://{addr}/worker/env"))
                .bearer_auth(&token)
                .json(&WorkerSetRuntimeEnvReq {
                    name: forbidden.to_string(),
                    value: "secret-val".to_string(),
                })
                .send()
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::BAD_REQUEST,
                "expected 400 for forbidden env {forbidden}"
            );
        }

        let ok_resp = client
            .post(format!("http://{addr}/worker/env"))
            .bearer_auth(&token)
            .json(&WorkerSetRuntimeEnvReq {
                name: "LINEAR_API_KEY".to_string(),
                value: "lin_api_test_secret".to_string(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);
        let parsed: WorkerSetRuntimeEnvResp = ok_resp.json().await.unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.name, "LINEAR_API_KEY");

        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);

        let dir_disabled =
            std::env::temp_dir().join(format!("roger-wdis-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir_disabled).unwrap();
        let cfg = WorkerServerConfig {
            node_id: "wkr_disabled".to_string(),
            worker_name: "Disabled Terminals".to_string(),
            bind_ip: IpAddr::from([127, 0, 0, 1]),
            port: 0,
            data_dir: dir_disabled.clone(),
            token: token.clone(),
            max_concurrent_tasks: 2,
            max_heavy_commands: 2,
            register_mock_agent: false,
            update_target: None,
            source_dir: None,
            allow_terminals: false,
            config_path: None,
            projects_root: None,
        };
        let (state_disabled, proxy_handle) = WorkerServerState::new(cfg).await.unwrap();
        let app = build_worker_router(state_disabled, no_extra_routes);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_dis = listener.local_addr().unwrap();
        let h_dis = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
            proxy_handle.abort();
        });

        let probe_dis: WorkerProbeResponse = client
            .get(format!("http://{addr_dis}/worker/probe"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!probe_dis.capabilities.supports_terminal);

        let term_res = client
            .post(format!("http://{addr_dis}/worker/terminals"))
            .bearer_auth(&token)
            .json(&WorkerCreateTerminalReq {
                id: "blocked".to_string(),
                command: None,
                cols: 80,
                rows: 24,
                key_files: Default::default(),
                idle_timeout_secs: None,
                install: None,
                run_as_action: false,
                block: None,
                folder: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(term_res.status(), StatusCode::FORBIDDEN);

        let env_res = client
            .post(format!("http://{addr_dis}/worker/env"))
            .bearer_auth(&token)
            .json(&WorkerSetRuntimeEnvReq {
                name: "LINEAR_API_KEY".to_string(),
                value: "val".to_string(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(env_res.status(), StatusCode::FORBIDDEN);

        h_dis.abort();
        let _ = std::fs::remove_dir_all(&dir_disabled);
    }

    #[tokio::test]
    async fn update_endpoint_rejects_while_terminal_open() {
        let dir = std::env::temp_dir().join(format!("roger-wupd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = "rgw_upd_token".to_string();
        let fake_exe = dir.join("roger-backend");
        std::fs::write(&fake_exe, b"old-bin").unwrap();
        let restarted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = restarted.clone();
        let target = crate::self_update::UpdateTarget {
            exe: fake_exe,
            restart: Arc::new(move || flag.store(true, std::sync::atomic::Ordering::SeqCst)),
        };
        let cfg = WorkerServerConfig {
            node_id: "wkr_upd".to_string(),
            worker_name: "Upd Worker".to_string(),
            bind_ip: IpAddr::from([127, 0, 0, 1]),
            port: 0,
            data_dir: dir.clone(),
            token: token.clone(),
            max_concurrent_tasks: 2,
            max_heavy_commands: 2,
            register_mock_agent: false,
            update_target: Some(target),
            source_dir: None,
            allow_terminals: true,
            config_path: None,
            projects_root: None,
        };
        let (state, proxy_handle) = WorkerServerState::new(cfg).await.unwrap();
        let app = build_worker_router(state.clone(), no_extra_routes);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
            proxy_handle.abort();
        });

        let client = reqwest::Client::new();
        let created = client
            .post(format!("http://{addr}/worker/terminals"))
            .bearer_auth(&token)
            .json(&WorkerCreateTerminalReq {
                id: "hold-upd".to_string(),
                command: None,
                cols: 80,
                rows: 24,
                key_files: Default::default(),
                idle_timeout_secs: None,
                install: None,
                run_as_action: false,
                block: None,
                folder: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::OK);

        let upd = client
            .post(format!("http://{addr}/worker/update"))
            .bearer_auth(&token)
            .body(vec![1u8, 2, 3])
            .send()
            .await
            .unwrap();
        assert_eq!(upd.status(), StatusCode::CONFLICT);

        let new_build = b"#!/bin/sh\nexit 0\n".to_vec();
        let forced = client
            .post(format!("http://{addr}/worker/update?force=true"))
            .bearer_auth(&token)
            .header(
                crate::self_update::BUILD_HEADER,
                crate::self_update::fingerprint(&new_build),
            )
            .body(new_build)
            .send()
            .await
            .unwrap();
        assert_eq!(forced.status(), StatusCode::OK);
        for _ in 0..100 {
            if restarted.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(restarted.load(std::sync::atomic::Ordering::SeqCst));

        let _ = state.terminals.delete_session("hold-upd").await;
        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn key_files_reach_the_command_and_no_other_variable_does() {
        let dir = std::env::temp_dir().join(format!("roger-wterm-keys-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("key");
        let mgr = WorkerTerminalManager::with_config(WorkerTerminalConfig::default());
        let open = |id: &str, name: &str| WorkerCreateTerminalReq {
            block: None,
            folder: None,
            id: id.to_string(),
            command: Some("echo fake-worker-value > \"$ROGER_KEY_FILE_DEMO_SESSION\"".to_string()),
            cols: 80,
            rows: 24,
            idle_timeout_secs: None,
            install: None,
            run_as_action: false,
            key_files: [(name.to_string(), file.to_string_lossy().into_owned())].into(),
        };
        assert!(mgr.create_session(open("bad", "LD_PRELOAD")).await.is_err());
        mgr.create_session(open("good", "ROGER_KEY_FILE_DEMO_SESSION"))
            .await
            .unwrap();
        let mut written = String::new();
        for _ in 0..300 {
            written = std::fs::read_to_string(&file).unwrap_or_default();
            if !written.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(written.trim(), "fake-worker-value");
        mgr.delete_session("good").await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
