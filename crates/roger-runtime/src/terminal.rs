use crate::locate::augmented_path_os;
use crate::acp_transport::BACKEND_AUTH_TOKEN_ENV;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::Utc;
use roger_backend_models::events::{CoreEvent, CoreEventPublisher};
use roger_protocol::{ActionState, BlockDelivery};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};
use tokio::sync::{Mutex, OnceCell};
use uuid::Uuid;

pub const MAX_SCROLLBACK_BYTES: usize = 256 * 1024;
const PTY_BATCH_WINDOW: Duration = Duration::from_millis(16);
const PTY_BATCH_MAX_BYTES: usize = 16 * 1024;
const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const SCRIPT_PATH_MARKER: &str = "__ROGER_SCRIPT_PATH__";
const SCRIPT_PATH_TIMEOUT: Duration = Duration::from_secs(10);
pub const PROMPT_WAIT_LIMIT: Duration = Duration::from_secs(10);

const BRACKETED_PASTE_WAIT_LIMIT: Duration = Duration::from_secs(3);
const BRACKETED_PASTE_ON: &[u8] = b"\x1b[?2004h";
const BRACKETED_PASTE_OFF: &[u8] = b"\x1b[?2004l";
const UNPASTEABLE_BLOCK_NOTICE: &str = "\r\nRoger didn't send this block: this shell can't receive a multi-line paste. Use Copy instead.\r\n";

static SCRIPT_SEARCH_PATH: OnceCell<OsString> = OnceCell::const_new();

pub use roger_protocol::{TerminalBufferResponse, TerminalSessionInfo};

#[derive(Debug, Clone, Deserialize)]
pub struct CreateTerminalReq {
    pub chat_id: Option<String>,
    pub cwd: Option<String>,
    pub initial_command: Option<String>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct PendingBlock {
    pub code: String,
    pub delivery: BlockDelivery,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BlockInput {
    Type(Vec<u8>),
    Refuse(&'static str),
}

pub fn bracketed_paste_enabled(output: &[u8]) -> bool {
    let last = |needle: &[u8]| output.windows(needle.len()).rposition(|w| w == needle);
    last(BRACKETED_PASTE_ON) > last(BRACKETED_PASTE_OFF)
}

pub async fn block_input(
    block: &PendingBlock,
    mut paste_enabled: impl FnMut() -> Option<bool> + Send,
) -> Option<BlockInput> {
    let started = tokio::time::Instant::now();
    let mut bracketed = paste_enabled()?;
    while !bracketed && started.elapsed() < BRACKETED_PASTE_WAIT_LIMIT {
        tokio::time::sleep(Duration::from_millis(10)).await;
        bracketed = paste_enabled()?;
    }
    let run = block.delivery == BlockDelivery::Run;
    let (input, enter) = if bracketed {
        (format!("\x1b[200~{}\x1b[201~", block.code), "\r")
    } else if block.code.contains('\n') {
        return Some(BlockInput::Refuse(UNPASTEABLE_BLOCK_NOTICE));
    } else {
        (block.code.clone(), "\n")
    };
    let enter = if run { enter } else { "" };
    Some(BlockInput::Type(format!("{input}{enter}").into_bytes()))
}

pub type TerminalOutputCallback = Arc<dyn Fn(&[u8]) + Send + Sync>;

pub type ActionStateCallback = Arc<dyn Fn(ActionState) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionProgram {
    Shell(String),
    Install(roger_protocol::ToolInstall),
}

impl ActionProgram {
    pub fn display(&self) -> String {
        match self {
            Self::Shell(command) => command.clone(),
            Self::Install(install) => install.command_text(),
        }
    }

    pub fn first_line(&self) -> Vec<u8> {
        format!("$ {}\r\n", self.display()).into_bytes()
    }
}

const ACTION_POLL: Duration = Duration::from_millis(200);
#[cfg(not(any(test, feature = "test-support")))]
const ACTION_QUIET_AFTER: Duration = Duration::from_secs(30);
#[cfg(any(test, feature = "test-support"))]
const ACTION_QUIET_AFTER: Duration = Duration::from_secs(2);

pub fn running_action_state(master_fd: RawFd, quiet_for: Duration) -> ActionState {
    if pty_hides_typing(master_fd) {
        ActionState::NeedsPassword
    } else if quiet_for >= ACTION_QUIET_AFTER {
        ActionState::MayNeedInput
    } else {
        ActionState::Running
    }
}

pub fn watch_action(mut poll: impl FnMut() -> bool + Send + 'static) -> Result<(), String> {
    std::thread::Builder::new()
        .name("pty-action".to_string())
        .spawn(move || {
            while poll() {
                std::thread::sleep(ACTION_POLL);
            }
        })
        .map(drop)
        .map_err(|e| format!("failed to watch the terminal: {e}"))
}

pub struct CommandSessionParams {
    pub chat_id: Option<String>,
    pub cwd: Option<String>,
    pub command: String,
    pub env: Vec<(String, String)>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub on_output: Option<TerminalOutputCallback>,
    pub on_exit: Option<Arc<dyn Fn(Option<i32>) + Send + Sync>>,
}

struct SessionInner {
    info: TerminalSessionInfo,
    scrollback: Vec<u8>,
    write_file: Option<File>,
    child_pid: u32,
    temp_script_path: Option<PathBuf>,
    last_activity: Instant,
}

const ALLOWED_SHELL_INTERPRETERS: &[&str] = &["bash", "zsh", "sh", "dash", "ksh", "fish"];

/// Parses a `#!` shebang line and returns an allowlisted shell interpreter (`bash`, `zsh`, `sh`, etc.),
/// or `None` if no shell shebang is present.
pub fn detect_shell_shebang(content: &str) -> Option<String> {
    let first_line = content
        .trim_start_matches('\u{feff}')
        .lines()
        .next()?
        .trim();
    let rest = first_line.strip_prefix("#!")?.trim();
    if rest.is_empty() {
        return None;
    }
    let mut parts = rest.split_whitespace();
    let first = parts.next()?;
    let base = Path::new(first)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(first);

    let candidate = if base == "env" {
        parts
            .find(|tok| !tok.starts_with('-'))
            .and_then(|tok| Path::new(tok).file_name().and_then(|s| s.to_str()).or(Some(tok)))?
    } else {
        base
    };

    let lower = candidate.to_ascii_lowercase();
    if ALLOWED_SHELL_INTERPRETERS.contains(&lower.as_str()) {
        Some(lower)
    } else {
        None
    }
}

/// Returns the interpreter to run a shell script artifact with (from shebang, extension, or `bash`).
pub fn resolve_script_interpreter(path: Option<&str>, content: Option<&str>) -> String {
    if let Some(c) = content {
        if let Some(interp) = detect_shell_shebang(c) {
            return interp;
        }
    }
    if let Some(p) = path {
        let lower = p.trim().to_ascii_lowercase();
        if lower.ends_with(".zsh") {
            return "zsh".to_string();
        }
    }
    "bash".to_string()
}

pub fn has_shell_script_extension(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.ends_with(".sh")
        || lower.ends_with(".bash")
        || lower.ends_with(".zsh")
        || lower.ends_with(".command")
}

/// Returns true if an Orchestrator artifact is a runnable shell script (by extension or shebang).
pub fn is_shell_script_artifact(
    kind: &str,
    title: &str,
    path: Option<&str>,
    content: Option<&str>,
) -> bool {
    if !matches!(kind, "doc" | "spec") {
        return false;
    }
    if has_shell_script_extension(title) {
        return true;
    }
    if let Some(p) = path {
        if has_shell_script_extension(p) {
            return true;
        }
    }
    if let Some(c) = content {
        if detect_shell_shebang(c).is_some() {
            return true;
        }
    }
    false
}

/// Writes inline shell script content to a private `0700` temp file so PTY stdin stays attached
/// to the user's keyboard for interactive `read -s` prompts.
pub fn write_temp_shell_script(content: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("roger-scripts");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to prepare temp script directory: {e}"))?;
    let path = dir.join(format!("script-{}.sh", Uuid::new_v4()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&path)
        .map_err(|e| format!("failed to create temp script file: {e}"))?;
    // Normalize CRLF so bash/sh never chokes on `\r` in inline content artifacts.
    let normalized = content.replace("\r\n", "\n");
    file.write_all(normalized.as_bytes())
        .and_then(|_| file.flush())
        .map_err(|e| format!("failed to write temp script file: {e}"))?;
    Ok(path)
}

#[derive(Clone)]
pub struct TerminalManager {
    sessions: Arc<Mutex<HashMap<String, Arc<StdMutex<SessionInner>>>>>,
    events: Arc<dyn CoreEventPublisher>,
}

/// Filters out pure shell comment lines (`# ...`) and surrounding blank lines when auto-running
/// a markdown code block in an interactive shell (e.g. macOS zsh does not enable
/// `INTERACTIVE_COMMENTS` by default).
pub fn extract_runnable_command(raw: &str) -> Option<String> {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized
        .lines()
        .map(str::trim_end)
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(lines.join("\n"))
}

pub fn default_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && Path::new(s).exists())
        .unwrap_or_else(|| {
            if Path::new("/bin/zsh").exists() {
                "/bin/zsh".to_string()
            } else {
                "/bin/sh".to_string()
            }
        })
}

pub fn resolve_cwd(requested: Option<&str>) -> String {
    if let Some(dir) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        if Path::new(dir).is_dir() {
            return dir.to_string();
        }
    }
    dirs::home_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "/".to_string())
}

fn set_cloexec(fd: RawFd) {
    // SAFETY: `fd` is an open file descriptor owned by this process; `fcntl(F_GETFD/F_SETFD)` only updates FD_CLOEXEC.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
}

pub fn set_pty_size(fd: RawFd, cols: u16, rows: u16) -> Result<(), String> {
    let ws = libc::winsize {
        ws_row: rows.max(2),
        ws_col: cols.max(10),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `fd` is an open PTY fd and `&ws` is a valid `libc::winsize` pointer for `TIOCSWINSZ`.
    let rc = unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &ws) };
    if rc != 0 {
        return Err(format!(
            "TIOCSWINSZ failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

// zsh, bash and fish clear ICANON only once their line editor starts reading at the prompt. Output
// or a timer can't tell: prompt themes can draw a prompt before startup files finish.
pub fn pty_left_canonical_mode(master_fd: RawFd) -> bool {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `termios` is initialized by `tcgetattr` whenever it returns 0 before `assume_init` is called.
    unsafe {
        libc::tcgetattr(master_fd, termios.as_mut_ptr()) == 0
            && termios.assume_init().c_lflag & libc::ICANON == 0
    }
}

fn pty_hides_typing(master_fd: RawFd) -> bool {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `termios` is initialized by `tcgetattr` whenever it returns 0 before `assume_init` is called.
    unsafe {
        libc::tcgetattr(master_fd, termios.as_mut_ptr()) == 0
            && termios.assume_init().c_lflag & (libc::ICANON | libc::ECHO) == libc::ICANON
    }
}

fn posix_login_shell() -> (String, bool) {
    let preferred = default_shell();
    if preferred.ends_with("zsh") || preferred.ends_with("bash") {
        return (preferred, true);
    }
    if Path::new("/bin/zsh").exists() {
        return ("/bin/zsh".to_string(), true);
    }
    if Path::new("/bin/bash").exists() {
        return ("/bin/bash".to_string(), true);
    }
    ("/bin/sh".to_string(), false)
}

fn spawn_pty_process(
    mut cmd: Command,
    cols: u16,
    rows: u16,
    label: &str,
) -> Result<(RawFd, RawFd, Child), String> {
    let mut master_fd: RawFd = -1;
    let mut slave_fd: RawFd = -1;
    let mut ws = libc::winsize {
        ws_row: rows.max(2),
        ws_col: cols.max(10),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };

    // SAFETY: `master_fd`, `slave_fd`, and `ws` are valid writable stack pointers for `openpty`.
    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut ws,
        )
    };
    if rc != 0 {
        return Err(format!(
            "openpty failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    set_cloexec(master_fd);
    set_cloexec(slave_fd);

    // SAFETY: `master_fd` was just opened by `openpty` and is valid to duplicate.
    let read_fd = unsafe { libc::dup(master_fd) };
    if read_fd < 0 {
        let err = std::io::Error::last_os_error();
        // SAFETY: `master_fd` and `slave_fd` are uniquely owned open fds being cleaned up on error.
        unsafe {
            libc::close(master_fd);
            libc::close(slave_fd);
        }
        return Err(format!("dup(master_fd) failed: {}", err));
    }
    set_cloexec(read_fd);

    cmd.env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    // SAFETY: `pre_exec` closure only calls async-signal-safe libc syscalls (`setsid`, `ioctl`, `dup2`, `close`).
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(slave_fd, libc::TIOCSCTTY as libc::c_ulong, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::dup2(slave_fd, 0) < 0
                || libc::dup2(slave_fd, 1) < 0
                || libc::dup2(slave_fd, 2) < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if slave_fd > 2 {
                libc::close(slave_fd);
            }
            if master_fd > 2 {
                libc::close(master_fd);
            }
            if read_fd > 2 {
                libc::close(read_fd);
            }
            Ok(())
        });
    }

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            // SAFETY: Spawn failed, so all three PTY fds remain uniquely owned by this function.
            unsafe {
                libc::close(master_fd);
                libc::close(read_fd);
                libc::close(slave_fd);
            }
            return Err(format!("failed to spawn {}: {}", label, e));
        }
    };

    // Parent no longer needs the slave end; closing it ensures EOF on master when child exits.
    // SAFETY: `slave_fd` is owned by the parent and not wrapped in any other RAII handle.
    unsafe {
        libc::close(slave_fd);
    }

    Ok((master_fd, read_fd, child))
}

pub fn spawn_login_shell(
    cwd: &str,
    cols: u16,
    rows: u16,
    extra_env: &[(&str, &str)],
    for_block: bool,
) -> Result<(RawFd, RawFd, Child), String> {
    let shell = default_shell();
    let mut cmd = Command::new(&shell);
    if shell.ends_with("zsh") || shell.ends_with("bash") {
        cmd.arg("-l");
    }
    if for_block && shell.ends_with("zsh") {
        cmd.args(["-o", "interactivecomments"]);
    }
    cmd.current_dir(cwd)
        .env_remove(BACKEND_AUTH_TOKEN_ENV)
        .env_remove("ROGER_AUTH_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env_remove("ROGER_WORKER_TOKEN");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    spawn_pty_process(cmd, cols, rows, &format!("shell {shell}"))
}

pub fn run_pty_batch_reader(mut read_file: File, mut on_batch: impl FnMut(&[u8])) {
    let mut buf = [0u8; 4096];
    let mut pending = Vec::with_capacity(PTY_BATCH_MAX_BYTES);
    let fd = read_file.as_raw_fd();

    loop {
        if pending.is_empty() {
            match read_file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    if pending.len() >= PTY_BATCH_MAX_BYTES {
                        on_batch(&pending);
                        pending.clear();
                        continue;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }

        let deadline = std::time::Instant::now() + PTY_BATCH_WINDOW;
        let mut eof = false;
        while pending.len() < PTY_BATCH_MAX_BYTES {
            let Some(rem) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            let timeout_ms = rem.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` points to a single valid `libc::pollfd` for the duration of `poll`.
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                eof = true;
                break;
            }
            if rc == 0 {
                break;
            }
            let max_read = buf.len().min(PTY_BATCH_MAX_BYTES - pending.len());
            match read_file.read(&mut buf[..max_read]) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => pending.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => {
                    eof = true;
                    break;
                }
            }
        }

        if !pending.is_empty() {
            on_batch(&pending);
            pending.clear();
        }
        if eof {
            break;
        }
    }

    if !pending.is_empty() {
        on_batch(&pending);
    }
}

pub async fn terminate_pid_tree(pid: libc::pid_t, is_exited: impl Fn() -> bool) {
    let snapshot = crate::process_tree::snapshot_descendants(&[pid as u32]).await;
    // SAFETY: `pid > 0` is the session leader's PID from `setsid`; signaling `-pid` targets only its process group.
    unsafe {
        libc::kill(-pid, libc::SIGINT);
    }
    let int_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    while tokio::time::Instant::now() < int_deadline {
        let exited = is_exited();
        // SAFETY: `kill(-pid, 0)` only probes whether the child's process group still exists.
        let group_gone = unsafe { libc::kill(-pid, 0) != 0 };
        if exited && group_gone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // SAFETY: `kill(-pid, 0)` only probes whether the child's process group still exists.
    let group_alive = unsafe { libc::kill(-pid, 0) == 0 };
    if group_alive {
        // SAFETY: `pid > 0` is the spawned child/process group leader being terminated.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
            libc::kill(pid, libc::SIGTERM);
        }
        let term_deadline = tokio::time::Instant::now() + Duration::from_millis(1750);
        while tokio::time::Instant::now() < term_deadline {
            let exited = is_exited();
            // SAFETY: `kill(-pid, 0)` only probes whether the child's process group still exists.
            let group_gone = unsafe { libc::kill(-pid, 0) != 0 };
            if exited && group_gone {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // SAFETY: `kill(-pid, 0)` only probes whether the child's process group still exists.
    if unsafe { libc::kill(-pid, 0) == 0 } {
        // SAFETY: `pid > 0` is the spawned child/process group leader being force-killed after SIGTERM grace.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
            libc::kill(pid, libc::SIGKILL);
        }
    }
    snapshot.terminate().await;
}

fn spawn_pty_command(
    cwd: &str,
    command: &str,
    env: &[(String, String)],
    cols: u16,
    rows: u16,
) -> Result<(RawFd, RawFd, Child), String> {
    let (shell, supports_login_flag) = posix_login_shell();
    let mut cmd = Command::new(&shell);
    if supports_login_flag {
        cmd.arg("-l");
    }
    cmd.arg("-c")
        .arg(command)
        .current_dir(cwd)
        .env_remove(BACKEND_AUTH_TOKEN_ENV)
        .env_remove("ROGER_AUTH_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env_remove("ROGER_WORKER_TOKEN");
    for (k, v) in env {
        cmd.env(k, v);
    }
    spawn_pty_process(cmd, cols, rows, &format!("command via {shell}"))
}

pub fn spawn_action(
    cwd: &str,
    program: &ActionProgram,
    env: &[(&str, &str)],
    cols: u16,
    rows: u16,
) -> Result<(RawFd, RawFd, Child), String> {
    let mut cmd = match program {
        ActionProgram::Shell(command) => {
            let (shell, supports_login_flag) = posix_login_shell();
            let mut cmd = Command::new(shell);
            if supports_login_flag {
                cmd.arg("-l");
            }
            // why: `-i` reads the same startup files as a terminal the user opens, so aliases and
            // version managers work.
            cmd.args(["-i", "-c", command]);
            cmd
        }
        ActionProgram::Install(install) => {
            let mut cmd = Command::new(crate::toolchain::install_program()?);
            cmd.args(install.args()).env("PATH", augmented_path_os());
            cmd
        }
    };
    cmd.current_dir(cwd)
        .env_remove(BACKEND_AUTH_TOKEN_ENV)
        .env_remove("ROGER_AUTH_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env_remove("ROGER_WORKER_TOKEN");
    for (k, v) in env {
        cmd.env(k, v);
    }
    spawn_pty_process(cmd, cols, rows, "the action")
}

async fn read_marked_path(
    mut stdout: impl AsyncBufRead + Unpin,
) -> std::io::Result<Option<OsString>> {
    let mut line = Vec::new();
    // Stops at the marker rather than EOF: a daemon started by startup files can hold the pipe open.
    while stdout.read_until(b'\n', &mut line).await? > 0 {
        if let Some(path) = line.strip_prefix(SCRIPT_PATH_MARKER.as_bytes()) {
            let path = path.strip_suffix(b"\n").unwrap_or(path);
            return Ok(Some(OsString::from_vec(path.to_vec())));
        }
        line.clear();
    }
    Ok(None)
}

async fn read_login_shell_path() -> Result<OsString, String> {
    let (shell, supports_login_flag) = posix_login_shell();
    let mut cmd = tokio::process::Command::new(&shell);
    // Not `-i`: scripts have never seen interactive-only setup, and its plugins may need a TTY.
    if supports_login_flag {
        cmd.arg("-l");
    }
    // The leading newline keeps the marker at the start of a line after unterminated startup noise.
    cmd.arg("-c")
        .arg(format!(
            "printf '\\n%s%s\\n' {SCRIPT_PATH_MARKER} \"$PATH\""
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove(BACKEND_AUTH_TOKEN_ENV)
        .env_remove("ROGER_AUTH_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env_remove("ROGER_WORKER_TOKEN")
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn {shell}: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{shell} has no stdout pipe"))?;
    tokio::time::timeout(
        SCRIPT_PATH_TIMEOUT,
        read_marked_path(BufReader::new(stdout)),
    )
    .await
    .map_err(|_| format!("{shell} did not report PATH within {SCRIPT_PATH_TIMEOUT:?}"))?
    .map_err(|e| format!("failed to read PATH from {shell}: {e}"))?
    .ok_or_else(|| format!("{shell} exited without reporting PATH"))
}

fn merge_search_paths(login: Option<&OsStr>, fallback: &OsStr) -> OsString {
    let mut seen = HashSet::new();
    let dirs = login
        .into_iter()
        .chain([fallback])
        .flat_map(std::env::split_paths)
        .filter(|dir| !dir.as_os_str().is_empty() && seen.insert(dir.clone()));
    std::env::join_paths(dirs).unwrap_or_else(|_| fallback.to_os_string())
}

/// `PATH` for script artifacts, resolved once per process so runs don't pay for login shell startup.
pub async fn script_search_path() -> &'static OsString {
    SCRIPT_SEARCH_PATH
        .get_or_init(|| async {
            let login = read_login_shell_path()
                .await
                .inspect_err(|e| eprintln!("[terminal] failed to resolve login shell PATH: {e}"))
                .ok();
            merge_search_paths(login.as_deref(), &augmented_path_os())
        })
        .await
}

fn record_output(session: &StdMutex<SessionInner>, events: &dyn CoreEventPublisher, id: &str, chunk: &[u8]) {
    if let Ok(mut guard) = session.lock() {
        guard.last_activity = Instant::now();
        guard.scrollback.extend_from_slice(chunk);
        if guard.scrollback.len() > MAX_SCROLLBACK_BYTES {
            let excess = guard.scrollback.len() - MAX_SCROLLBACK_BYTES;
            guard.scrollback.drain(0..excess);
        }
    }
    events.publish_core(CoreEvent::TerminalOutput {
        id: id.to_string(),
        data_b64: STANDARD.encode(chunk),
    });
}

fn script_command(
    cwd: &str,
    script_path: &Path,
    interpreter: &str,
    search_path: &OsStr,
) -> Command {
    let safe_interp = if ALLOWED_SHELL_INTERPRETERS.contains(&interpreter) {
        interpreter
    } else {
        "bash"
    };
    let skip_startup_files: &[&str] = match safe_interp {
        "zsh" => &["--no-rcs"],
        "bash" => &["--noprofile", "--norc"],
        "fish" => &["--no-config"],
        _ => &[],
    };
    let mut cmd = Command::new(safe_interp);
    cmd.args(skip_startup_files)
        .arg("--")
        .arg(script_path)
        .current_dir(cwd)
        .env("PATH", search_path)
        .env_remove(BACKEND_AUTH_TOKEN_ENV)
        .env_remove("ROGER_AUTH_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env_remove("ROGER_WORKER_TOKEN");
    cmd
}

fn spawn_pty_script(
    cwd: &str,
    script_path: &Path,
    interpreter: &str,
    search_path: &OsStr,
    cols: u16,
    rows: u16,
) -> Result<(RawFd, RawFd, Child), String> {
    let cmd = script_command(cwd, script_path, interpreter, search_path);
    let label = format!("script via {}", cmd.get_program().to_string_lossy());
    spawn_pty_process(cmd, cols, rows, &label)
}

impl TerminalManager {
    pub fn new(events: Arc<dyn CoreEventPublisher>) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            events,
        }
    }

    pub async fn create_session(
        &self,
        req: CreateTerminalReq,
    ) -> Result<TerminalSessionInfo, String> {
        self.create_session_with_env(req, &[]).await
    }

    pub async fn create_session_with_env(
        &self,
        req: CreateTerminalReq,
        extra_env: &[(&str, &str)],
    ) -> Result<TerminalSessionInfo, String> {
        self.open_shell_session(req, extra_env, None).await
    }

    pub async fn create_block_session(
        &self,
        req: CreateTerminalReq,
        block: PendingBlock,
    ) -> Result<TerminalSessionInfo, String> {
        self.open_shell_session(req, &[], Some(block)).await
    }

    pub async fn create_action_session(
        &self,
        req: CreateTerminalReq,
        program: ActionProgram,
        extra_env: &[(&str, &str)],
        on_state: ActionStateCallback,
    ) -> Result<TerminalSessionInfo, String> {
        let cwd = resolve_cwd(req.cwd.as_deref());
        let cols = req.cols.unwrap_or(DEFAULT_COLS).clamp(10, 500);
        let rows = req.rows.unwrap_or(DEFAULT_ROWS).clamp(2, 200);
        let (master_fd, read_fd, mut child) = spawn_action(&cwd, &program, extra_env, cols, rows)?;
        // SAFETY: `master_fd` is a uniquely owned open fd returned by `spawn_action`.
        let write_file = unsafe { File::from_raw_fd(master_fd) };
        // SAFETY: `read_fd` is a distinct, uniquely owned open fd returned by `spawn_action`.
        let read_file = unsafe { File::from_raw_fd(read_fd) };

        let id = Uuid::new_v4().to_string();
        let info = TerminalSessionInfo {
            id: id.clone(),
            chat_id: req.chat_id,
            cwd,
            command: Some(program.display()),
            status: "running".to_string(),
            exit_code: None,
            created_at: Utc::now().to_rfc3339(),
        };
        let inner = Arc::new(StdMutex::new(SessionInner {
            info: info.clone(),
            scrollback: program.first_line(),
            write_file: Some(write_file),
            child_pid: child.id(),
            temp_script_path: None,
            last_activity: Instant::now(),
        }));
        self.sessions.lock().await.insert(id.clone(), inner.clone());

        let watched = inner.clone();
        let mut shown = ActionState::Running;
        watch_action(move || {
            let state = {
                let guard = watched.lock().unwrap_or_else(|e| e.into_inner());
                if guard.info.status == "exited" {
                    ActionState::from_exit(guard.info.exit_code)
                } else if let Some(file) = guard.write_file.as_ref() {
                    running_action_state(file.as_raw_fd(), guard.last_activity.elapsed())
                } else {
                    shown
                }
            };
            if state != shown {
                shown = state;
                on_state(state);
            }
            state.is_running()
        })?;

        let events = self.events.clone();
        std::thread::Builder::new()
            .name(format!("pty-act-{}", &id[..8]))
            .spawn(move || {
                run_pty_batch_reader(read_file, |chunk| {
                    record_output(&inner, events.as_ref(), &id, chunk);
                });
                let exit_code = child.wait().ok().map(|s| {
                    s.code()
                        .unwrap_or_else(|| s.signal().map(|sig| 128 + sig).unwrap_or(1))
                });
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    guard.info.status = "exited".to_string();
                    guard.info.exit_code = exit_code;
                    guard.write_file = None;
                }
                events.publish_core(CoreEvent::TerminalExit { id, exit_code });
            })
            .map_err(|e| format!("failed to spawn PTY reader thread: {e}"))?;

        Ok(info)
    }

    async fn open_shell_session(
        &self,
        req: CreateTerminalReq,
        extra_env: &[(&str, &str)],
        block: Option<PendingBlock>,
    ) -> Result<TerminalSessionInfo, String> {
        let cwd = resolve_cwd(req.cwd.as_deref());
        let cols = req.cols.unwrap_or(DEFAULT_COLS).clamp(10, 500);
        let rows = req.rows.unwrap_or(DEFAULT_ROWS).clamp(2, 200);
        let runnable_cmd = req
            .initial_command
            .as_deref()
            .and_then(extract_runnable_command);

        let (master_fd, read_fd, mut child) =
            spawn_login_shell(&cwd, cols, rows, extra_env, block.is_some())?;
        let child_pid = child.id();
        // SAFETY: `master_fd` and `read_fd` are distinct, uniquely owned open fds returned by `spawn_login_shell`.
        let write_file = unsafe { File::from_raw_fd(master_fd) };
        // SAFETY: `read_fd` is a distinct, uniquely owned open fd returned by `spawn_login_shell`.
        let read_file = unsafe { File::from_raw_fd(read_fd) };

        let id = Uuid::new_v4().to_string();
        let display_command = runnable_cmd
            .as_deref()
            .and_then(|s| s.lines().next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let info = TerminalSessionInfo {
            id: id.clone(),
            chat_id: req.chat_id,
            cwd,
            command: display_command,
            status: "running".to_string(),
            exit_code: None,
            created_at: Utc::now().to_rfc3339(),
        };

        let inner = Arc::new(StdMutex::new(SessionInner {
            info: info.clone(),
            scrollback: Vec::with_capacity(8192),
            write_file: Some(write_file),
            child_pid,
            temp_script_path: None,
            last_activity: Instant::now(),
        }));

        {
            let mut map = self.sessions.lock().await;
            map.insert(id.clone(), inner.clone());
        }

        let reader_inner = inner.clone();
        let reader_events = self.events.clone();
        let reader_id = id.clone();
        std::thread::Builder::new()
            .name(format!("pty-read-{}", &reader_id[..8]))
            .spawn(move || {
                run_pty_batch_reader(read_file, |chunk| {
                    record_output(&reader_inner, reader_events.as_ref(), &reader_id, chunk);
                });

                let exit_code = child.wait().ok().map(|s| {
                    s.code()
                        .unwrap_or_else(|| s.signal().map(|sig| 128 + sig).unwrap_or(1))
                });
                let temp_to_remove = if let Ok(mut guard) = reader_inner.lock() {
                    guard.info.status = "exited".to_string();
                    guard.info.exit_code = exit_code;
                    guard.write_file = None;
                    guard.temp_script_path.take()
                } else {
                    None
                };
                if let Some(p) = temp_to_remove {
                    let _ = std::fs::remove_file(p);
                }
                reader_events.publish_core(CoreEvent::TerminalExit {
                    id: reader_id,
                    exit_code,
                });
            })
            .map_err(|e| format!("failed to spawn PTY reader thread: {}", e))?;

        if let Some(cmd_text) = runnable_cmd {
            let mgr = self.clone();
            let sid = id.clone();
            tokio::spawn(async move {
                if mgr.wait_for_prompt(&sid).await {
                    let payload = format!("{}\n", cmd_text);
                    let _ = mgr.write_input(&sid, payload.as_bytes()).await;
                }
            });
        }

        if let Some(block) = block {
            let mgr = self.clone();
            let sid = id.clone();
            tokio::spawn(async move { mgr.deliver_block(&sid, block).await });
        }

        Ok(info)
    }

    async fn deliver_block(&self, id: &str, block: PendingBlock) {
        if !self.wait_for_prompt(id).await {
            return;
        }
        let Some(session) = self.sessions.lock().await.get(id).cloned() else {
            return;
        };
        let paste_enabled = || {
            let guard = session.lock().ok()?;
            guard.write_file.as_ref()?;
            Some(bracketed_paste_enabled(&guard.scrollback))
        };
        match block_input(&block, paste_enabled).await {
            Some(BlockInput::Type(bytes)) => {
                if let Err(err) = self.write_input(id, &bytes).await {
                    eprintln!("[terminal] could not send a block to {id}: {err}");
                }
            }
            Some(BlockInput::Refuse(notice)) => {
                record_output(&session, self.events.as_ref(), id, notice.as_bytes());
            }
            None => {}
        }
    }

    /// Returns false if the session ended first, so there is nothing left to type into.
    async fn wait_for_prompt(&self, id: &str) -> bool {
        let shell = default_shell();
        if !["zsh", "bash", "fish"]
            .iter()
            .any(|name| shell.ends_with(name))
        {
            // Other shells may never leave canonical mode, so there is no readiness signal.
            tokio::time::sleep(Duration::from_millis(120)).await;
            return true;
        }

        let started = tokio::time::Instant::now();
        while started.elapsed() < PROMPT_WAIT_LIMIT {
            let Some(session) = self.sessions.lock().await.get(id).cloned() else {
                return false;
            };
            // Released before sleeping: the reader thread needs this lock to drain output.
            let ready = match session.lock() {
                Ok(guard) => match guard.write_file.as_ref() {
                    Some(file) => pty_left_canonical_mode(file.as_raw_fd()),
                    None => return false,
                },
                Err(_) => return false,
            };
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        true
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    pub async fn create_script_session(
        &self,
        chat_id: Option<String>,
        cwd: Option<&str>,
        script_path: &Path,
        interpreter: &str,
        display_command: String,
        cols: Option<u16>,
        rows: Option<u16>,
        temp_script_path: Option<PathBuf>,
    ) -> Result<TerminalSessionInfo, String> {
        let resolved_cwd = resolve_cwd(cwd);
        let cols = cols.unwrap_or(DEFAULT_COLS).clamp(10, 500);
        let rows = rows.unwrap_or(DEFAULT_ROWS).clamp(2, 200);

        let search_path = script_search_path().await;

        let (master_fd, read_fd, mut child) = match spawn_pty_script(
            &resolved_cwd,
            script_path,
            interpreter,
            search_path,
            cols,
            rows,
        ) {
            Ok(v) => v,
            Err(e) => {
                if let Some(tmp) = temp_script_path {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(e);
            }
        };
        let child_pid = child.id();
        // SAFETY: `master_fd` is a uniquely owned open fd returned by `spawn_pty_script`.
        let write_file = unsafe { File::from_raw_fd(master_fd) };
        // SAFETY: `read_fd` is a distinct, uniquely owned open fd returned by `spawn_pty_script`.
        let read_file = unsafe { File::from_raw_fd(read_fd) };

        let id = Uuid::new_v4().to_string();
        let info = TerminalSessionInfo {
            id: id.clone(),
            chat_id,
            cwd: resolved_cwd,
            command: Some(display_command),
            status: "running".to_string(),
            exit_code: None,
            created_at: Utc::now().to_rfc3339(),
        };

        let inner = Arc::new(StdMutex::new(SessionInner {
            info: info.clone(),
            scrollback: Vec::with_capacity(8192),
            write_file: Some(write_file),
            child_pid,
            temp_script_path,
            last_activity: Instant::now(),
        }));

        {
            let mut map = self.sessions.lock().await;
            map.insert(id.clone(), inner.clone());
        }

        let reader_inner = inner.clone();
        let reader_events = self.events.clone();
        let reader_id = id.clone();
        std::thread::Builder::new()
            .name(format!("pty-script-{}", &reader_id[..8]))
            .spawn(move || {
                run_pty_batch_reader(read_file, |chunk| {
                    record_output(&reader_inner, reader_events.as_ref(), &reader_id, chunk);
                });

                let exit_code = child.wait().ok().map(|s| {
                    s.code()
                        .unwrap_or_else(|| s.signal().map(|sig| 128 + sig).unwrap_or(1))
                });
                if let Ok(mut guard) = reader_inner.lock() {
                    // Removed before the status changes, so "exited" always means cleaned up.
                    if let Some(p) = guard.temp_script_path.take() {
                        let _ = std::fs::remove_file(p);
                    }
                    guard.info.status = "exited".to_string();
                    guard.info.exit_code = exit_code;
                    guard.write_file = None;
                }
                reader_events.publish_core(CoreEvent::TerminalExit {
                    id: reader_id,
                    exit_code,
                });
            })
            .map_err(|e| format!("failed to spawn PTY script reader thread: {}", e))?;

        Ok(info)
    }

    pub async fn create_command_session(
        &self,
        params: CommandSessionParams,
    ) -> Result<TerminalSessionInfo, String> {
        let resolved_cwd = resolve_cwd(params.cwd.as_deref());
        let cols = params.cols.unwrap_or(DEFAULT_COLS).clamp(10, 500);
        let rows = params.rows.unwrap_or(DEFAULT_ROWS).clamp(2, 200);
        let command = params.command;

        let (master_fd, read_fd, mut child) =
            spawn_pty_command(&resolved_cwd, &command, &params.env, cols, rows)?;
        let child_pid = child.id();
        // SAFETY: `master_fd` is a uniquely owned open fd returned by `spawn_pty_command`.
        let write_file = unsafe { File::from_raw_fd(master_fd) };
        // SAFETY: `read_fd` is a distinct, uniquely owned open fd returned by `spawn_pty_command`.
        let read_file = unsafe { File::from_raw_fd(read_fd) };

        let id = Uuid::new_v4().to_string();
        let info = TerminalSessionInfo {
            id: id.clone(),
            chat_id: params.chat_id,
            cwd: resolved_cwd,
            command: Some(command),
            status: "running".to_string(),
            exit_code: None,
            created_at: Utc::now().to_rfc3339(),
        };

        let inner = Arc::new(StdMutex::new(SessionInner {
            info: info.clone(),
            scrollback: Vec::with_capacity(8192),
            write_file: Some(write_file),
            child_pid,
            temp_script_path: None,
            last_activity: Instant::now(),
        }));

        {
            let mut map = self.sessions.lock().await;
            map.insert(id.clone(), inner.clone());
        }

        let reader_inner = inner.clone();
        let reader_events = self.events.clone();
        let reader_id = id.clone();
        let on_output = params.on_output;
        let on_exit = params.on_exit;
        std::thread::Builder::new()
            .name(format!("pty-cmd-{}", &reader_id[..8]))
            .spawn(move || {
                run_pty_batch_reader(read_file, |chunk| {
                    if let Ok(mut guard) = reader_inner.lock() {
                        guard.last_activity = Instant::now();
                        guard.scrollback.extend_from_slice(chunk);
                        if guard.scrollback.len() > MAX_SCROLLBACK_BYTES {
                            let excess = guard.scrollback.len() - MAX_SCROLLBACK_BYTES;
                            guard.scrollback.drain(0..excess);
                        }
                    }
                    let data_b64 = STANDARD.encode(chunk);
                    reader_events.publish_core(CoreEvent::TerminalOutput {
                        id: reader_id.clone(),
                        data_b64,
                    });
                    if let Some(ref cb) = on_output {
                        cb(chunk);
                    }
                });

                let exit_code = child.wait().ok().map(|s| {
                    s.code()
                        .unwrap_or_else(|| s.signal().map(|sig| 128 + sig).unwrap_or(1))
                });
                if let Ok(mut guard) = reader_inner.lock() {
                    if let Some(p) = guard.temp_script_path.take() {
                        let _ = std::fs::remove_file(p);
                    }
                    guard.info.status = "exited".to_string();
                    guard.info.exit_code = exit_code;
                    guard.write_file = None;
                }
                reader_events.publish_core(CoreEvent::TerminalExit {
                    id: reader_id,
                    exit_code,
                });
                if let Some(cb) = on_exit {
                    cb(exit_code);
                }
            })
            .map_err(|e| format!("failed to spawn PTY command reader thread: {}", e))?;

        Ok(info)
    }

    pub async fn list_sessions(&self, chat_id: Option<&str>) -> Vec<TerminalSessionInfo> {
        let map = self.sessions.lock().await;
        let mut out: Vec<TerminalSessionInfo> = map
            .values()
            .filter_map(|s| s.lock().ok().map(|g| g.info.clone()))
            .filter(|info| match chat_id {
                Some(cid) => info.chat_id.as_deref() == Some(cid),
                None => true,
            })
            .collect();
        out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        out
    }

    pub async fn get_buffer(&self, id: &str) -> Option<TerminalBufferResponse> {
        let session = {
            let map = self.sessions.lock().await;
            map.get(id).cloned()
        }?;
        let guard = session.lock().ok()?;
        Some(TerminalBufferResponse {
            id: guard.info.id.clone(),
            data_b64: STANDARD.encode(&guard.scrollback),
            status: guard.info.status.clone(),
            exit_code: guard.info.exit_code,
        })
    }

    pub async fn idle_for(&self, id: &str) -> Option<Duration> {
        let session = self.sessions.lock().await.get(id).cloned()?;
        let guard = session.lock().ok()?;
        Some(guard.last_activity.elapsed())
    }

    pub async fn write_input(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let session = {
            let map = self.sessions.lock().await;
            map.get(id).cloned()
        }
        .ok_or_else(|| "terminal session not found".to_string())?;

        // The PTY write blocks once the shell stops reading input, and the shell stops reading
        // when its output isn't drained. The reader thread needs this lock to drain, so writing
        // while holding it deadlocks; writing on a runtime worker also stalls the whole server.
        let mut file = {
            let mut guard = session
                .lock()
                .map_err(|_| "terminal session lock poisoned".to_string())?;
            guard.last_activity = Instant::now();
            guard
                .write_file
                .as_ref()
                .ok_or_else(|| "terminal session has exited".to_string())?
                .try_clone()
                .map_err(|e| format!("failed to clone terminal handle: {}", e))?
        };
        let data = data.to_vec();
        tokio::task::spawn_blocking(move || file.write_all(&data).and_then(|_| file.flush()))
            .await
            .map_err(|e| format!("terminal write task failed: {}", e))?
            .map_err(|e| format!("failed to write to terminal: {}", e))
    }

    pub async fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let session = {
            let map = self.sessions.lock().await;
            map.get(id).cloned()
        }
        .ok_or_else(|| "terminal session not found".to_string())?;

        let guard = session
            .lock()
            .map_err(|_| "terminal session lock poisoned".to_string())?;
        if let Some(file) = guard.write_file.as_ref() {
            set_pty_size(file.as_raw_fd(), cols.clamp(10, 500), rows.clamp(2, 200))?;
        }
        Ok(())
    }

    pub async fn terminate_session_tree(&self, id: &str) -> bool {
        let session = {
            let mut map = self.sessions.lock().await;
            map.remove(id)
        };
        let Some(session) = session else {
            return false;
        };
        let (pid, was_running, temp_to_remove) = if let Ok(mut guard) = session.lock() {
            let pid = guard.child_pid as libc::pid_t;
            let was_running = guard.info.status == "running";
            guard.write_file = None;
            guard.scrollback.fill(0);
            guard.scrollback.clear();
            (pid, was_running, guard.temp_script_path.take())
        } else {
            (0, false, None)
        };

        if pid > 0 && was_running {
            terminate_pid_tree(pid, || {
                session
                    .lock()
                    .ok()
                    .is_some_and(|g| g.info.status != "running")
            })
            .await;
        }

        if let Some(p) = temp_to_remove {
            let _ = std::fs::remove_file(p);
        }
        true
    }

    pub async fn delete_session(&self, id: &str) -> bool {
        let session = {
            let mut map = self.sessions.lock().await;
            map.remove(id)
        };
        let Some(session) = session else {
            return false;
        };
        let temp_to_remove = if let Ok(mut guard) = session.lock() {
            let pid = guard.child_pid as libc::pid_t;
            guard.write_file = None;
            guard.scrollback.fill(0);
            guard.scrollback.clear();
            if pid > 0 && guard.info.status == "running" {
                // SAFETY: `pid > 0` is the spawned child/process group leader being shut down.
                unsafe {
                    libc::kill(-pid, libc::SIGHUP);
                    libc::kill(pid, libc::SIGTERM);
                }
            }
            guard.temp_script_path.take()
        } else {
            None
        };
        if let Some(p) = temp_to_remove {
            let _ = std::fs::remove_file(p);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_backend_models::events::CoreEventHub;

    #[test]
    fn extract_runnable_strips_comments_and_blanks() {
        let raw = "\nlinear auth login\n# or export LINEAR_API_KEY=\"lin_api_...\"\n\n";
        assert_eq!(
            extract_runnable_command(raw).as_deref(),
            Some("linear auth login")
        );
    }

    #[test]
    fn extract_runnable_returns_none_for_comments_only() {
        let raw = "# just a comment\n  # another\n";
        assert_eq!(extract_runnable_command(raw), None);
    }

    #[tokio::test]
    async fn pty_session_runs_command_and_captures_output() {
        let zdotdir = std::env::temp_dir().join(format!("roger-pty-zdot-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&zdotdir).expect("create temp ZDOTDIR");
        std::fs::write(zdotdir.join(".zshrc"), "").expect("write empty .zshrc");
        let zdotdir_str = zdotdir.to_string_lossy().to_string();
        let events = Arc::new(CoreEventHub::new());
        let mgr = TerminalManager::new(events);
        let info = mgr
            .create_session_with_env(
                CreateTerminalReq {
                    chat_id: Some("chat-1".to_string()),
                    cwd: Some("/tmp".to_string()),
                    initial_command: Some("echo ROGER_PTY_OK && exit 0".to_string()),
                    cols: Some(80),
                    rows: Some(24),
                },
                &[("ZDOTDIR", &zdotdir_str)],
            )
            .await
            .expect("create_session");

        assert_eq!(info.status, "running");
        assert_eq!(info.command.as_deref(), Some("echo ROGER_PTY_OK && exit 0"));

        // The login shell sources the user's profile, which takes seconds on a loaded machine.
        let mut saw_marker = false;
        for _ in 0..300 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = mgr.get_buffer(&info.id).await {
                let bytes = STANDARD.decode(&buf.data_b64).unwrap_or_default();
                let text = String::from_utf8_lossy(&bytes);
                if text.contains("ROGER_PTY_OK") && buf.status == "exited" {
                    saw_marker = true;
                    break;
                }
            }
        }
        let _ = std::fs::remove_dir_all(&zdotdir);
        assert!(saw_marker, "expected PTY output marker and clean exit");
        assert!(mgr.delete_session(&info.id).await);
    }

    async fn wait_for_state(
        states: &StdMutex<Vec<ActionState>>,
        wanted: impl Fn(&ActionState) -> bool,
    ) {
        for _ in 0..300 {
            if states.lock().expect("states").iter().any(&wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("states were {:?}", states.lock().expect("states"));
    }

    #[tokio::test]
    async fn an_action_reports_a_hidden_password_and_its_real_exit_code() {
        let tools = crate::toolchain::stand_ins::StandIns::new();
        tools.script(
            "roger-backend",
            "echo \"$@\"; stty -echo; read secret; stty echo; [ \"$secret\" = hunter2 ] && exit 0; exit 9",
        );
        let install = || {
            ActionProgram::Install(roger_protocol::ToolInstall {
                tools: vec![roger_protocol::ToolId::Git],
                sign_in: false,
            })
        };
        let mgr = TerminalManager::new(Arc::new(CoreEventHub::new()));
        for (typed, wanted) in [
            ("hunter2\n", ActionState::Succeeded),
            ("wrong\n", ActionState::Failed { exit_code: Some(9) }),
        ] {
            let states = Arc::new(StdMutex::new(Vec::new()));
            let seen = states.clone();
            let req = CreateTerminalReq {
                chat_id: None,
                cwd: None,
                initial_command: None,
                cols: None,
                rows: None,
            };
            let info = mgr
                .create_action_session(
                    req,
                    install(),
                    &[],
                    Arc::new(move |state| seen.lock().expect("states").push(state)),
                )
                .await
                .expect("start the action");

            wait_for_state(&states, |state| *state == ActionState::NeedsPassword).await;
            mgr.write_input(&info.id, typed.as_bytes()).await.expect("type the password");
            wait_for_state(&states, |state| !state.is_running()).await;

            assert_eq!(states.lock().expect("states").last(), Some(&wanted));
            let buffer = mgr.get_buffer(&info.id).await.expect("the output stays after the end");
            let text = STANDARD.decode(buffer.data_b64).expect("base64");
            let text = String::from_utf8_lossy(&text);
            assert!(text.contains("tools install git"), "{text}");
            assert!(!text.contains(typed.trim()), "{text}");
            assert!(mgr.delete_session(&info.id).await);
            assert!(mgr.get_buffer(&info.id).await.is_none());
        }
    }

    #[test]
    fn shell_script_shebang_and_artifact_detection() {
        assert_eq!(detect_shell_shebang("#!/usr/bin/env bash\nset -e").as_deref(), Some("bash"));
        assert_eq!(detect_shell_shebang("#!/bin/zsh\necho hi").as_deref(), Some("zsh"));
        assert_eq!(detect_shell_shebang("#!/usr/bin/env -S sh -e\n").as_deref(), Some("sh"));
        assert_eq!(detect_shell_shebang("#!/usr/bin/env python3\nprint(1)"), None);

        assert!(is_shell_script_artifact("doc", "set-keys.sh", None, None));
        assert!(is_shell_script_artifact("spec", "Helper", None, Some("#!/bin/bash\necho 1")));
        assert!(!is_shell_script_artifact("doc", "Plan.md", Some("docs/plan.md"), Some("# Plan")));
        assert!(!is_shell_script_artifact("mockup", "demo.sh", Some("demo.sh"), Some("#!/bin/sh")));
    }

    #[tokio::test]
    async fn pty_script_session_handles_interactive_read_s_and_cleans_up_temp_file() {
        let events = Arc::new(CoreEventHub::new());
        let mgr = TerminalManager::new(events);
        let script = r#"#!/usr/bin/env bash
set -euo pipefail
read -r -s -p "ENTER_SECRET:" SECRET_VAL
echo ""
if [ "$SECRET_VAL" = "hunter2_secret" ]; then
  echo "SECRET_OK"
  exit 0
else
  echo "SECRET_BAD"
  exit 2
fi
"#;
        let tmp_script = write_temp_shell_script(script).expect("write temp script");
        assert!(tmp_script.exists());

        let info = mgr
            .create_script_session(
                Some("otask_test".to_string()),
                Some("/tmp"),
                &tmp_script,
                "bash",
                "bash test.sh".to_string(),
                Some(80),
                Some(24),
                Some(tmp_script.clone()),
            )
            .await
            .expect("create_script_session");

        // Wait for the prompt to appear before typing masked secret input.
        let mut saw_prompt = false;
        for _ in 0..60 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = mgr.get_buffer(&info.id).await {
                let text = String::from_utf8_lossy(&STANDARD.decode(&buf.data_b64).unwrap_or_default()).to_string();
                if text.contains("ENTER_SECRET:") {
                    saw_prompt = true;
                    break;
                }
            }
        }
        assert!(saw_prompt, "expected interactive read -s prompt");

        mgr.write_input(&info.id, b"hunter2_secret\n")
            .await
            .expect("write secret to PTY");

        let mut exited_ok = false;
        let mut final_text = String::new();
        for _ in 0..60 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = mgr.get_buffer(&info.id).await {
                final_text = String::from_utf8_lossy(&STANDARD.decode(&buf.data_b64).unwrap_or_default()).to_string();
                if buf.status == "exited" && buf.exit_code == Some(0) && final_text.contains("SECRET_OK") {
                    exited_ok = true;
                    break;
                }
            }
        }
        assert!(exited_ok, "expected clean exit 0 after read -s input, got: {final_text}");
        assert!(
            !final_text.contains("hunter2_secret"),
            "read -s secret must remain masked in PTY output, got: {final_text}"
        );
        // Temp script must be cleaned up automatically on process exit.
        assert!(!tmp_script.exists(), "temp script file should be deleted after exit");
        assert!(mgr.delete_session(&info.id).await);
    }

    #[tokio::test]
    async fn pty_script_session_reports_exact_nonzero_exit_code() {
        let events = Arc::new(CoreEventHub::new());
        let mgr = TerminalManager::new(events);
        let tmp_script = write_temp_shell_script("#!/bin/sh\necho FAIL_MARKER\nexit 42\n")
            .expect("write temp script");

        let info = mgr
            .create_script_session(
                None,
                Some("/tmp"),
                &tmp_script,
                "sh",
                "sh fail.sh".to_string(),
                Some(80),
                Some(24),
                Some(tmp_script.clone()),
            )
            .await
            .expect("create_script_session");

        let mut exit_code = None;
        for _ in 0..60 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = mgr.get_buffer(&info.id).await {
                if buf.status == "exited" {
                    exit_code = buf.exit_code;
                    break;
                }
            }
        }
        assert_eq!(exit_code, Some(42));
        assert!(!tmp_script.exists());
        let _ = mgr.delete_session(&info.id).await;
    }

    #[test]
    fn script_commands_skip_user_startup_files() {
        let home = std::env::temp_dir().join(format!("roger-rc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&home).expect("create temp home");
        let sentinel = home.join("sourced");
        for rc in [
            ".zshenv",
            ".zprofile",
            ".zshrc",
            ".zlogin",
            ".profile",
            ".bash_profile",
            ".bashrc",
        ] {
            std::fs::write(
                home.join(rc),
                format!("echo {rc} >> '{}'\n", sentinel.display()),
            )
            .expect("write startup file");
        }
        let script = home.join("script.sh");
        std::fs::write(&script, "echo SCRIPT_OK\n").expect("write script");

        for interpreter in ["zsh", "bash"] {
            if interpreter == "zsh" && !Path::new("/bin/zsh").exists() {
                continue;
            }
            let output = script_command(
                &home.to_string_lossy(),
                &script,
                interpreter,
                &augmented_path_os(),
            )
            .env("HOME", &home)
            .env("ZDOTDIR", &home)
            .env_remove("BASH_ENV")
            .output()
            .expect("run script command");
            assert_eq!(String::from_utf8_lossy(&output.stdout), "SCRIPT_OK\n");
            assert!(!sentinel.exists(), "{interpreter} sourced a startup file");
        }
        std::fs::remove_dir_all(&home).expect("remove temp home");
    }

    #[test]
    fn merged_search_path_puts_login_dirs_first_and_keeps_fallback_dirs() {
        let merged = merge_search_paths(
            Some(OsStr::new("/login/a:/shared::/login/b:/login/a")),
            OsStr::new("/shared:/fallback"),
        );
        assert_eq!(merged, "/login/a:/shared:/login/b:/fallback");
        assert_eq!(
            merge_search_paths(None, OsStr::new("/fallback")),
            "/fallback"
        );
    }

    #[tokio::test]
    async fn marked_path_parsing_ignores_startup_noise() {
        let stdout = format!("Welcome!\nPATH=/noise\n\n{SCRIPT_PATH_MARKER}/a:/b\ntrailing\n");
        let path = read_marked_path(stdout.as_bytes()).await.expect("read");
        assert_eq!(path, Some(OsString::from("/a:/b")));
        let path = read_marked_path(&b"noise only\n"[..]).await.expect("read");
        assert_eq!(path, None);
    }

    #[tokio::test]
    async fn pty_script_session_receives_resolved_search_path() {
        let mgr = TerminalManager::new(Arc::new(CoreEventHub::new()));
        let tmp_script =
            write_temp_shell_script("echo \"SEARCH_PATH=$PATH\"\n").expect("write temp script");

        let info = mgr
            .create_script_session(
                None,
                Some("/tmp"),
                &tmp_script,
                "sh",
                "sh path.sh".to_string(),
                Some(80),
                Some(24),
                Some(tmp_script.clone()),
            )
            .await
            .expect("create_script_session");

        let expected = format!(
            "SEARCH_PATH={}\r\n",
            script_search_path().await.to_string_lossy()
        );
        let mut text = String::new();
        for _ in 0..60 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = mgr.get_buffer(&info.id).await {
                text = String::from_utf8_lossy(&STANDARD.decode(&buf.data_b64).unwrap_or_default())
                    .to_string();
                if buf.status == "exited" {
                    break;
                }
            }
        }
        assert!(
            text.contains(&expected),
            "expected {expected:?}, got: {text:?}"
        );
        let _ = mgr.delete_session(&info.id).await;
    }

    #[test]
    fn scripts_do_not_inherit_the_ui_token() {
        let cmd = script_command("/tmp", Path::new("run.sh"), "bash", OsStr::new("/usr/bin"));
        assert!(cmd
            .get_envs()
            .any(|(key, value)| key == BACKEND_AUTH_TOKEN_ENV && value.is_none()));
    }

    #[test]
    fn prompt_is_ready_only_after_startup_files_finish() {
        if !Path::new("/bin/zsh").exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("roger-prompt-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp ZDOTDIR");
        std::fs::write(dir.join(".zshrc"), "sleep 0.6\n").expect("write .zshrc");

        let mut cmd = Command::new("/bin/zsh");
        cmd.arg("-l").env("ZDOTDIR", &dir).current_dir(&dir);
        let started = std::time::Instant::now();
        let (master_fd, read_fd, mut child) =
            spawn_pty_process(cmd, 80, 24, "zsh").expect("spawn zsh");
        // SAFETY: `master_fd` is a uniquely owned open fd returned by `spawn_pty_process`.
        let master = unsafe { File::from_raw_fd(master_fd) };
        // SAFETY: `read_fd` is a distinct, uniquely owned open fd returned by `spawn_pty_process`.
        let mut output = unsafe { File::from_raw_fd(read_fd) };
        // zsh waits for pending output to drain before it changes the tty mode.
        let drain = std::thread::spawn(move || {
            let _ = std::io::copy(&mut output, &mut std::io::sink());
        });

        let mut ready_after = None;
        while ready_after.is_none() && started.elapsed() < PROMPT_WAIT_LIMIT {
            if pty_left_canonical_mode(master.as_raw_fd()) {
                ready_after = Some(started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // SAFETY: `child.id()` is the spawned test zsh session leader's PID.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
        child.wait().expect("reap zsh");
        drain.join().expect("join drain thread");
        drop(master);
        std::fs::remove_dir_all(&dir).expect("remove temp ZDOTDIR");

        let ready_after = ready_after.expect("zsh never left canonical mode");
        assert!(
            ready_after >= Duration::from_millis(600),
            "ready during startup files, after {ready_after:?}"
        );
    }
}
