use super::bus::LoopCheckAbortReason;
use super::merging::resolve_task_merge_base;
use super::remote_exec;
use super::runner::{resolve_task_workspace, COMPUTE_PAUSE_RESUME_PROMPT};
use super::settle;
use super::store::{self, CreateOrchDecisionParams, QueuedStart, UpdateOrchTaskParams};
use super::test_runner::{resolve_task_base_dir, strip_ansi_sequences};
use super::ticket_manager;
use super::types::{
    LoopMode, LoopPhase, LoopStopReason, OrchDecision, OrchDecisionOption, OrchEvent,
    OrchLoopCheckResult, OrchLoopConfig, OrchLoopState, OrchTask, OrchTaskStatus,
    MAX_LOOP_ITERATIONS,
};
use crate::state::AppState;
use crate::models::Attachment;
use crate::runtime::{build_slots, locate};
use crate::runtime::process_tree::{self, ProcessSnapshot};
use crate::worker::protocol::WorkerExecState;
use crate::workspace::git_diff;
use axum::http::StatusCode;
use ring::digest;
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

pub use roger_protocol::LOOP_STOP_DECISION_PREFIX;
const MAX_OUTPUT_TAIL_BYTES: usize = 4096;
const MAX_CAPTURE_BYTES: usize = 128 * 1024;
const FINGERPRINT_TAIL_LINES: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopDecision {
    PassAndSettle,
    RetryNext { next_iteration: u32 },
    StopAndSurface { reason: LoopStopReason },
}

enum ShellVerifyOutcome {
    Completed(OrchLoopCheckResult),
    Aborted(LoopCheckAbortReason),
}

enum StopDecisionChoice {
    Finish,
    Extend { extra: u32, note: Option<String> },
}

pub fn is_loop_stop_decision(decision: &OrchDecision) -> bool {
    decision.is_loop_stop()
}

pub fn worker_context_section(task: &OrchTask) -> Option<String> {
    if !task.has_active_loop() {
        return None;
    }
    let config = task.loop_config.as_ref()?;
    let iteration = task
        .loop_state
        .as_ref()
        .map(|s| s.iteration.max(1))
        .unwrap_or(1);
    let stop_note = task
        .loop_state
        .as_ref()
        .is_some_and(|s| s.stop_after_current)
        .then_some("\n- The user requested stopping the loop after this iteration completes.");
    let body = match config.mode {
        LoopMode::Off => return None,
        LoopMode::ShellCheck => {
            let cmd = config.verify_command.as_deref().unwrap_or_default();
            format!(
                "## Repeat-Until-Check Loop (Active — Iteration {iteration}/{})\n\
                 Mode: `shell_check`\n\
                 Verification command: `{cmd}`\n\
                 - After you finish this turn (or call `task_complete`), Roger will automatically run the verification command above in this workspace.\n\
                 - If the check passes (exit code 0), the thread settles normally. If it fails, Roger will automatically start the next iteration with the failure output.\n\
                 - Focus on making the verification command pass cleanly.{}",
                config.max_iterations,
                stop_note.unwrap_or("")
            )
        }
        LoopMode::SelfCheck => {
            let criteria_line = config
                .check_criteria
                .as_deref()
                .map(|c| format!("Check criteria: {c}\n"))
                .unwrap_or_default();
            format!(
                "## Repeat-Until-Check Loop (Active — Iteration {iteration}/{})\n\
                 Mode: `self_check`\n\
                 {criteria_line}\
                 - Verify your work against the criteria above before finishing.\n\
                 - Call `task_complete` once all criteria are verified and satisfied.\n\
                 - If more work or another pass is needed, call `task_loop_retry` with `reason` (and optional `next_focus` / `failure_key`), then stop your turn immediately so Roger dispatches the next iteration.{}",
                config.max_iterations,
                stop_note.unwrap_or("")
            )
        }
    };
    Some(body)
}

pub fn truncate_output_tail(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }
    let mut start = raw.len().saturating_sub(max_bytes);
    while start < raw.len() && !raw.is_char_boundary(start) {
        start += 1;
    }
    raw[start..].to_string()
}

fn is_ascii_hex_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn normalize_iso_timestamps(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        if i + 19 <= len
            && bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && bytes[i + 4] == b'-'
            && bytes[i + 5..i + 7].iter().all(u8::is_ascii_digit)
            && bytes[i + 7] == b'-'
            && bytes[i + 8..i + 10].iter().all(u8::is_ascii_digit)
            && matches!(bytes[i + 10], b'T' | b't' | b' ')
            && bytes[i + 11..i + 13].iter().all(u8::is_ascii_digit)
            && bytes[i + 13] == b':'
            && bytes[i + 14..i + 16].iter().all(u8::is_ascii_digit)
            && bytes[i + 16] == b':'
            && bytes[i + 17..i + 19].iter().all(u8::is_ascii_digit)
        {
            let mut end = i + 19;
            if end < len && bytes[end] == b'.' {
                end += 1;
                while end < len && bytes[end].is_ascii_digit() {
                    end += 1;
                }
            }
            if end < len && matches!(bytes[end], b'Z' | b'z') {
                end += 1;
            } else if end + 6 <= len
                && matches!(bytes[end], b'+' | b'-')
                && bytes[end + 1..end + 3].iter().all(u8::is_ascii_digit)
                && bytes[end + 3] == b':'
                && bytes[end + 4..end + 6].iter().all(u8::is_ascii_digit)
            {
                end += 6;
            } else if end + 5 <= len
                && matches!(bytes[end], b'+' | b'-')
                && bytes[end + 1..end + 5].iter().all(u8::is_ascii_digit)
            {
                end += 5;
            }
            out.push_str("<TS>");
            i = end;
            continue;
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize_hex_addresses(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        let prev_boundary = i == 0 || !is_ascii_hex_word_char(bytes[i - 1]);
        if prev_boundary
            && i + 3 <= len
            && bytes[i] == b'0'
            && matches!(bytes[i + 1], b'x' | b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let mut end = i + 2;
            while end < len && bytes[end].is_ascii_hexdigit() {
                end += 1;
            }
            let next_boundary = end == len || !is_ascii_hex_word_char(bytes[end]);
            if next_boundary {
                out.push_str("<HEX>");
                i = end;
                continue;
            }
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn match_duration_unit(rest: &str) -> Option<usize> {
    for unit in ["ms", "us", "ns", "µs", "s"] {
        if let Some(after) = rest.strip_prefix(unit) {
            let next_ok = after
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            if next_ok {
                return Some(unit.len());
            }
        }
    }
    None
}

fn normalize_durations(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
        if prev_ok && bytes[i].is_ascii_digit() {
            let mut end = i;
            while end < len && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end + 1 < len && bytes[end] == b'.' && bytes[end + 1].is_ascii_digit() {
                end += 1;
                while end < len && bytes[end].is_ascii_digit() {
                    end += 1;
                }
            }
            if let Some(unit_len) = match_duration_unit(&input[end..]) {
                out.push_str("<DUR>");
                i = end + unit_len;
                continue;
            }
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize_for_fingerprint(raw: &str) -> String {
    let stripped = strip_ansi_sequences(raw);
    let no_ts = normalize_iso_timestamps(&stripped);
    let no_hex = normalize_hex_addresses(&no_ts);
    let no_dur = normalize_durations(&no_hex);
    let lines: Vec<&str> = no_dur
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(FINGERPRINT_TAIL_LINES);
    lines[start..].join("\n")
}

pub fn fingerprint_failure(exit_code: Option<i32>, output: &str) -> String {
    let normalized = normalize_for_fingerprint(output);
    let mut ctx = digest::Context::new(&digest::SHA256);
    match exit_code {
        Some(code) => ctx.update(format!("exit:{code}\n").as_bytes()),
        None => ctx.update(b"exit:none\n"),
    }
    ctx.update(normalized.as_bytes());
    let hash = ctx.finish();
    let mut hex = String::with_capacity(hash.as_ref().len() * 2);
    for byte in hash.as_ref() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

pub fn evaluate_iteration(
    config: &OrchLoopConfig,
    state: &mut OrchLoopState,
    result: OrchLoopCheckResult,
) -> LoopDecision {
    state.iteration = state.iteration.max(1);
    state.last_check = Some(result.clone());

    if result.passed {
        state.phase = LoopPhase::Stopped;
        state.stop_reason = Some(LoopStopReason::Passed);
        state.stop_after_current = false;
        state.identical_failure_streak = 0;
        state.last_failure_fingerprint = None;
        return LoopDecision::PassAndSettle;
    }

    if result.fingerprint.is_some() && result.fingerprint == state.last_failure_fingerprint {
        state.identical_failure_streak = state.identical_failure_streak.saturating_add(1);
    } else {
        state.identical_failure_streak = 1;
        state.last_failure_fingerprint = result.fingerprint.clone();
    }

    if state.stop_after_current {
        state.phase = LoopPhase::Stopped;
        state.stop_reason = Some(LoopStopReason::UserStopped);
        state.stop_after_current = false;
        return LoopDecision::StopAndSurface {
            reason: LoopStopReason::UserStopped,
        };
    }

    if state.iteration >= config.max_iterations {
        let reason = if result.timed_out {
            LoopStopReason::CheckTimeout
        } else {
            LoopStopReason::MaxIterations
        };
        state.phase = LoopPhase::Stopped;
        state.stop_reason = Some(reason);
        return LoopDecision::StopAndSurface { reason };
    }

    if state.identical_failure_streak >= config.max_identical_failures {
        let reason = if result.timed_out {
            LoopStopReason::CheckTimeout
        } else {
            LoopStopReason::RepeatedFailure
        };
        state.phase = LoopPhase::Stopped;
        state.stop_reason = Some(reason);
        return LoopDecision::StopAndSurface { reason };
    }

    state.iteration = state.iteration.saturating_add(1);
    state.phase = LoopPhase::WaitingRetry;
    LoopDecision::RetryNext {
        next_iteration: state.iteration,
    }
}

pub(super) struct BoundedOutputBuffer {
    bytes: Vec<u8>,
}

impl BoundedOutputBuffer {
    pub(super) fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    fn push(&mut self, chunk: &[u8]) {
        if chunk.len() >= MAX_CAPTURE_BYTES {
            let start = chunk.len() - MAX_CAPTURE_BYTES;
            self.bytes.clear();
            self.bytes.extend_from_slice(&chunk[start..]);
            return;
        }
        self.bytes.extend_from_slice(chunk);
        if self.bytes.len() > MAX_CAPTURE_BYTES * 2 {
            let drain = self.bytes.len() - MAX_CAPTURE_BYTES;
            self.bytes.drain(0..drain);
        }
    }

    pub(super) fn to_string_lossy(&self) -> String {
        let slice = if self.bytes.len() > MAX_CAPTURE_BYTES {
            &self.bytes[self.bytes.len() - MAX_CAPTURE_BYTES..]
        } else {
            &self.bytes
        };
        String::from_utf8_lossy(slice).to_string()
    }
}

pub(super) fn spawn_pipe_collector<R>(mut reader: R, buf: Arc<StdMutex<BoundedOutputBuffer>>) -> tokio::task::JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = buf.lock() {
                        guard.push(&chunk[..n]);
                    }
                }
            }
        }
    })
}

pub(super) async fn terminate_verify_child(child: &mut tokio::process::Child, task_id: &str) {
    let mut snapshot = match child.id() {
        Some(pid) => process_tree::snapshot_descendants(&[pid]).await,
        None => ProcessSnapshot::default(),
    };
    snapshot.include_tagged(task_id).await;
    let _ = child.start_kill();
    snapshot.terminate().await;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
}

fn resolve_login_shell() -> (String, Vec<&'static str>) {
    let env_shell = std::env::var("SHELL").ok();
    resolve_login_shell_from(env_shell.as_deref(), |p| p.is_file())
}

fn resolve_login_shell_from(
    env_shell: Option<&str>,
    exists: impl Fn(&std::path::Path) -> bool,
) -> (String, Vec<&'static str>) {
    if let Some(shell) = env_shell.map(str::trim).filter(|s| !s.is_empty()) {
        let path = std::path::Path::new(shell);
        if exists(path) {
            let is_sh = path.file_name().and_then(|n| n.to_str()) == Some("sh");
            let args = if is_sh { vec!["-c"] } else { vec!["-l", "-c"] };
            return (shell.to_string(), args);
        }
    }
    if exists(std::path::Path::new("/bin/bash")) {
        return ("/bin/bash".to_string(), vec!["-l", "-c"]);
    }
    ("/bin/sh".to_string(), vec!["-c"])
}

pub(super) fn shell_command(script: &str, dir: &std::path::Path, tag: &str) -> Command {
    let (shell, shell_args) = resolve_login_shell();
    let mut cmd = Command::new(shell);
    cmd.args(shell_args)
        .arg(locate::with_tool_path(script))
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env_remove("ROGER_BACKEND_TOKEN")
        .env_remove("ROGER_SESSION_TOKEN")
        .env(process_tree::CHAT_ID_ENV, tag);
    cmd.env(locate::TOOL_PATH_ENV, locate::augmented_path_os());
    build_slots::forget_inherited_slot(&mut cmd);
    #[cfg(test)]
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", build_slots::path_without_shims(&path));
    }
    if let Some(shims) = build_slots::shim_dir() {
        cmd.env(
            "PATH",
            build_slots::path_with_shims(shims, std::env::var_os("PATH")),
        );
    }
    cmd
}

async fn run_shell_verify(
    state: &AppState,
    task: &OrchTask,
    iteration: u32,
    command: &str,
    timeout_secs: u64,
    mut cancel_rx: oneshot::Receiver<LoopCheckAbortReason>,
) -> ShellVerifyOutcome {
    let started = Instant::now();
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_base_dir(state, task)
        .unwrap_or_else(|| resolve_task_workspace(state, task, &settings));
    let is_project_work = task.project_id.as_deref().is_some_and(|id| !id.trim().is_empty());
    if settings.local_no_project_work && is_project_work {
        return tokio::select! {
            outcome = run_worker_verify(state, task, &workspace, iteration, command, timeout_secs) => outcome,
            abort = &mut cancel_rx => {
                ShellVerifyOutcome::Aborted(abort.unwrap_or(LoopCheckAbortReason::UserStopped))
            }
        };
    }

    let mut cmd = shell_command(command, &workspace, &task.id);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("Failed to spawn verification command: {err}");
            let output_tail = truncate_output_tail(&msg, MAX_OUTPUT_TAIL_BYTES);
            let fingerprint = Some(fingerprint_failure(None, &output_tail));
            return ShellVerifyOutcome::Completed(OrchLoopCheckResult {
                iteration,
                passed: false,
                exit_code: None,
                timed_out: false,
                duration_ms: started.elapsed().as_millis() as u64,
                output_tail,
                fingerprint,
                checked_at: store::now_rfc3339(),
            });
        }
    };

    let output_buf = Arc::new(StdMutex::new(BoundedOutputBuffer::new()));
    let stdout_handle = child
        .stdout
        .take()
        .map(|s| spawn_pipe_collector(s, output_buf.clone()));
    let stderr_handle = child
        .stderr
        .take()
        .map(|s| spawn_pipe_collector(s, output_buf.clone()));

    let wait_outcome = tokio::select! {
        res = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()) => {
            Ok(res)
        }
        abort = &mut cancel_rx => {
            Err(abort.unwrap_or(LoopCheckAbortReason::UserStopped))
        }
    };

    match wait_outcome {
        Err(reason) => {
            terminate_verify_child(&mut child, &task.id).await;
            if let Some(h) = stdout_handle {
                h.abort();
            }
            if let Some(h) = stderr_handle {
                h.abort();
            }
            ShellVerifyOutcome::Aborted(reason)
        }
        Ok(Ok(Ok(status))) => {
            if let Some(h) = stdout_handle {
                let _ = tokio::time::timeout(Duration::from_secs(2), h).await;
            }
            if let Some(h) = stderr_handle {
                let _ = tokio::time::timeout(Duration::from_secs(2), h).await;
            }
            let raw_output = output_buf
                .lock()
                .map(|b| b.to_string_lossy())
                .unwrap_or_default();
            let output_tail = truncate_output_tail(&raw_output, MAX_OUTPUT_TAIL_BYTES);
            let passed = status.success();
            let exit_code = status.code();
            let fingerprint = (!passed).then(|| fingerprint_failure(exit_code, &raw_output));
            ShellVerifyOutcome::Completed(OrchLoopCheckResult {
                iteration,
                passed,
                exit_code,
                timed_out: false,
                duration_ms: started.elapsed().as_millis() as u64,
                output_tail,
                fingerprint,
                checked_at: store::now_rfc3339(),
            })
        }
        Ok(Ok(Err(err))) => {
            terminate_verify_child(&mut child, &task.id).await;
            let raw_output = format!("Verification command wait error: {err}");
            let output_tail = truncate_output_tail(&raw_output, MAX_OUTPUT_TAIL_BYTES);
            let fingerprint = Some(fingerprint_failure(None, &raw_output));
            ShellVerifyOutcome::Completed(OrchLoopCheckResult {
                iteration,
                passed: false,
                exit_code: None,
                timed_out: false,
                duration_ms: started.elapsed().as_millis() as u64,
                output_tail,
                fingerprint,
                checked_at: store::now_rfc3339(),
            })
        }
        Ok(Err(_elapsed)) => {
            terminate_verify_child(&mut child, &task.id).await;
            if let Some(h) = stdout_handle {
                let _ = tokio::time::timeout(Duration::from_millis(500), h).await;
            }
            if let Some(h) = stderr_handle {
                let _ = tokio::time::timeout(Duration::from_millis(500), h).await;
            }
            let mut raw_output = output_buf
                .lock()
                .map(|b| b.to_string_lossy())
                .unwrap_or_default();
            if !raw_output.is_empty() && !raw_output.ends_with('\n') {
                raw_output.push('\n');
            }
            raw_output.push_str(&format!("[loop check timed out after {timeout_secs}s]"));
            let output_tail = truncate_output_tail(&raw_output, MAX_OUTPUT_TAIL_BYTES);
            let fingerprint = Some(fingerprint_failure(None, &raw_output));
            ShellVerifyOutcome::Completed(OrchLoopCheckResult {
                iteration,
                passed: false,
                exit_code: None,
                timed_out: true,
                duration_ms: started.elapsed().as_millis() as u64,
                output_tail,
                fingerprint,
                checked_at: store::now_rfc3339(),
            })
        }
    }
}

async fn run_worker_verify(
    state: &AppState,
    task: &OrchTask,
    workspace: &std::path::Path,
    iteration: u32,
    command: &str,
    timeout_secs: u64,
) -> ShellVerifyOutcome {
    let started = Instant::now();
    let checking = store::get_task(&state.db, &task.id)
        .ok()
        .flatten()
        .and_then(|task| task.current_activity);
    let mut note = |waiting: Option<String>| {
        let patch = UpdateOrchTaskParams {
            current_activity: Some(waiting.or_else(|| checking.clone())),
            ..Default::default()
        };
        if let Ok(Some(task)) = store::update_task(&state.db, &task.id, patch) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task });
        }
    };
    let status = async {
        let head = remote_exec::snapshot_head(workspace).await?;
        let base = resolve_task_merge_base(state, task, workspace).await;
        let mut job = remote_exec::Job::new(
            state,
            task,
            workspace,
            head,
            command.to_string(),
            Duration::from_secs(timeout_secs),
        );
        job.base_sha = git_diff::resolve_commit(workspace, &base).await.ok();
        remote_exec::run(state, &job, &mut note, "Waiting for a worker to run the check").await
    }
    .await;

    let (passed, exit_code, timed_out, raw_output) = match status {
        Ok(status) if status.state == WorkerExecState::TimedOut => {
            let mut output = status.output;
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&format!("[loop check timed out after {timeout_secs}s]"));
            (false, None, true, output)
        }
        Ok(status) => (
            status.exit_code == Some(0),
            status.exit_code,
            false,
            status.output,
        ),
        Err(e) => (
            false,
            None,
            false,
            format!("Could not run the check on a worker: {e}"),
        ),
    };
    ShellVerifyOutcome::Completed(OrchLoopCheckResult {
        iteration,
        passed,
        exit_code,
        timed_out,
        duration_ms: started.elapsed().as_millis() as u64,
        output_tail: truncate_output_tail(&raw_output, MAX_OUTPUT_TAIL_BYTES),
        fingerprint: (!passed).then(|| fingerprint_failure(exit_code, &raw_output)),
        checked_at: store::now_rfc3339(),
    })
}

fn take_queued_user_notes(state: &AppState, task_id: &str) -> (Option<String>, Vec<Attachment>) {
    let queued = match store::list_queued_messages(&state.db, task_id) {
        Ok(items) if !items.is_empty() => items,
        _ => return (None, Vec::new()),
    };
    let ids: Vec<String> = queued.iter().map(|m| m.id.clone()).collect();
    if store::delete_queued_messages_by_ids(&state.db, task_id, &ids).is_err() {
        return (None, Vec::new());
    }
    let combined = queued
        .iter()
        .map(|m| m.content.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let attachments: Vec<Attachment> = queued.into_iter().flat_map(|m| m.attachments).collect();
    let note = (!combined.is_empty()).then_some(combined);
    (note, attachments)
}

fn dispatch_next_iteration<'a>(
    state: &'a AppState,
    task_id: &'a str,
    prompt: String,
    attachments: Vec<Attachment>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<OrchTask, String>> + Send + 'a>> {
    Box::pin(async move {
        let _starts = state.orchestrator.lock_starts().await;
        let start = QueuedStart {
            attachments,
            restart_resume: false,
            held: None,
        };
        let task = ticket_manager::start_or_hold(state, task_id, prompt, start).await?;
        state.compute.notify_change();
        Ok(task)
    })
}

fn evaluate_iteration_with_escalation(
    config: &OrchLoopConfig,
    state: &mut OrchLoopState,
    result: OrchLoopCheckResult,
    escalated: bool,
) -> LoopDecision {
    if !escalated {
        return evaluate_iteration(config, state, result);
    }
    state.iteration = state.iteration.max(1);
    state.last_check = Some(result.clone());
    state.identical_failure_streak = 0;
    state.last_failure_fingerprint = None;

    if state.stop_after_current {
        state.phase = LoopPhase::Stopped;
        state.stop_reason = Some(LoopStopReason::UserStopped);
        state.stop_after_current = false;
        return LoopDecision::StopAndSurface {
            reason: LoopStopReason::UserStopped,
        };
    }

    if state.iteration >= config.max_iterations {
        let reason = if result.timed_out {
            LoopStopReason::CheckTimeout
        } else {
            LoopStopReason::MaxIterations
        };
        state.phase = LoopPhase::Stopped;
        state.stop_reason = Some(reason);
        return LoopDecision::StopAndSurface { reason };
    }

    state.iteration = state.iteration.saturating_add(1);
    state.phase = LoopPhase::WaitingRetry;
    LoopDecision::RetryNext {
        next_iteration: state.iteration,
    }
}

fn format_escalation_note(
    escalation: Option<&(super::types::RoutingSlot, super::types::RoutingSlot, String, String)>,
) -> Option<String> {
    escalation.map(|(from_slot, to_slot, _next_agent, next_model)| {
        format!(
            "Auto-escalated from `{}` to `{}` (`{next_model}`) after 2 failed verification attempts.",
            from_slot.as_str(),
            to_slot.as_str()
        )
    })
}

fn build_shell_retry_prompt(
    config: &OrchLoopConfig,
    next_iteration: u32,
    result: &OrchLoopCheckResult,
    user_note: Option<&str>,
    escalation_note: Option<&str>,
) -> String {
    let cmd = config.verify_command.as_deref().unwrap_or_default();
    let status_line = if result.timed_out {
        format!("Timed out after {}s", config.check_timeout_secs)
    } else if let Some(code) = result.exit_code {
        format!("Exited with status {code}")
    } else {
        "Failed to execute".to_string()
    };
    let mut parts = vec![format!(
        "Loop iteration {next_iteration}/{} — previous verification check failed.\n\
         Command: `{cmd}`\n\
         Result: {status_line} ({}ms)",
        config.max_iterations, result.duration_ms
    )];
    if let Some(esc) = escalation_note.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(esc.to_string());
    }
    if !result.output_tail.trim().is_empty() {
        parts.push(format!(
            "Verification output (tail):\n```\n{}\n```",
            result.output_tail.trim_end()
        ));
    }
    if let Some(note) = user_note.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("Additional user guidance:\n{note}"));
    }
    parts.push(
        "Diagnose the failure above, apply a clean fix, and end your turn so the verification check can re-run."
            .to_string(),
    );
    parts.join("\n\n")
}

fn build_self_check_retry_prompt(
    config: &OrchLoopConfig,
    next_iteration: u32,
    last_tail: Option<&str>,
    user_note: Option<&str>,
    escalation_note: Option<&str>,
) -> String {
    let mut parts = vec![format!(
        "Loop iteration {next_iteration}/{} — continuing self-check loop.",
        config.max_iterations
    )];
    if let Some(esc) = escalation_note.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(esc.to_string());
    }
    if let Some(criteria) = config.check_criteria.as_deref() {
        parts.push(format!("Check criteria: {criteria}"));
    }
    if let Some(tail) = last_tail.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("Previous iteration notes:\n{tail}"));
    }
    if let Some(note) = user_note.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("Additional user guidance:\n{note}"));
    }
    parts.push(
        "Continue working until all criteria are verified, then call `task_complete` (or `task_loop_retry` if another iteration is needed)."
            .to_string(),
    );
    parts.join("\n\n")
}

fn stop_reason_title(
    config: &OrchLoopConfig,
    loop_state: &OrchLoopState,
    reason: LoopStopReason,
) -> String {
    match reason {
        LoopStopReason::MaxIterations => format!(
            "{LOOP_STOP_DECISION_PREFIX} — reached {}/{} iterations",
            loop_state.iteration, config.max_iterations
        ),
        LoopStopReason::RepeatedFailure => format!(
            "{LOOP_STOP_DECISION_PREFIX} — same failure repeated {} times",
            loop_state.identical_failure_streak
        ),
        LoopStopReason::CheckTimeout => format!(
            "{LOOP_STOP_DECISION_PREFIX} — check timed out ({}s)",
            config.check_timeout_secs
        ),
        LoopStopReason::UserStopped => {
            format!("{LOOP_STOP_DECISION_PREFIX} — paused after current iteration")
        }
        LoopStopReason::TurnError => format!("{LOOP_STOP_DECISION_PREFIX} — worker turn failed"),
        LoopStopReason::Cancelled => format!("{LOOP_STOP_DECISION_PREFIX} — cancelled"),
        LoopStopReason::Passed => format!("{LOOP_STOP_DECISION_PREFIX} — check passed"),
    }
}

fn build_stop_decision_summary(
    config: &OrchLoopConfig,
    loop_state: &OrchLoopState,
    reason: LoopStopReason,
) -> String {
    let mut parts = Vec::new();
    match config.mode {
        LoopMode::ShellCheck => {
            if let Some(cmd) = config.verify_command.as_deref() {
                parts.push(format!("**Check command:** `{cmd}`"));
            }
        }
        LoopMode::SelfCheck => {
            if let Some(criteria) = config.check_criteria.as_deref() {
                parts.push(format!("**Criteria:** {criteria}"));
            }
        }
        LoopMode::Off => {}
    }
    parts.push(format!(
        "**Iteration:** {}/{} · **Reason:** `{:?}`",
        loop_state.iteration, config.max_iterations, reason
    ));
    if let Some(check) = &loop_state.last_check {
        let tail = truncate_output_tail(check.output_tail.trim(), 2048);
        if !tail.is_empty() {
            parts.push(format!("Latest check output:\n```\n{tail}\n```"));
        }
    }
    parts.join("\n\n")
}

async fn surface_loop_stop_decision(
    state: &AppState,
    task: &OrchTask,
    config: &OrchLoopConfig,
    loop_state: OrchLoopState,
    reason: LoopStopReason,
) -> Result<OrchDecision, String> {
    let prefer_retry_once = matches!(
        reason,
        LoopStopReason::RepeatedFailure | LoopStopReason::CheckTimeout
    );
    let options = vec![
        OrchDecisionOption {
            id: "extend_5".to_string(),
            label: "Add 5 more iterations".to_string(),
            description: Some("Increase the loop cap by 5 and continue fixing.".to_string()),
            recommended: !prefer_retry_once,
            terminal_command: None,
            routing: None,
        },
        OrchDecisionOption {
            id: "retry_once".to_string(),
            label: "Retry 1 more iteration".to_string(),
            description: Some("Run one more iteration with the latest failure output.".to_string()),
            recommended: prefer_retry_once,
            terminal_command: None,
            routing: None,
        },
        OrchDecisionOption {
            id: "finish".to_string(),
            label: "Keep current changes".to_string(),
            description: Some(
                "Stop looping and settle this thread with the current changes.".to_string(),
            ),
            recommended: false,
            terminal_command: None,
            routing: None,
        },
    ];
    let title = stop_reason_title(config, &loop_state, reason);
    let summary = build_stop_decision_summary(config, &loop_state, reason);
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".to_string()),
            title,
            question: "How would you like to proceed with this loop?".to_string(),
            summary,
            options,
            questions: Vec::new(),
        },
    )?;

    state.orchestrator.clear_queued_merge_state(&task.id).await;
    if let Some(updated) = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            loop_state: Some(Some(loop_state)),
            ..Default::default()
        },
    )? {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    }
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision: decision.clone(),
            task_title: task.title.clone(),
            artifacts: Vec::new(),
        },
    );
    Ok(decision)
}

pub async fn configure_loop(
    state: &AppState,
    task_id: &str,
    config: Option<OrchLoopConfig>,
) -> Result<OrchTask, (StatusCode, String)> {
    let task = store::get_task(&state.db, task_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{task_id}' not found")))?;

    if task.status == OrchTaskStatus::Cancelled {
        return Err((
            StatusCode::CONFLICT,
            "Cannot configure loop on a cancelled task".to_string(),
        ));
    }

    let normalized = match config {
        Some(cfg) => cfg.normalized().map_err(|e| (StatusCode::BAD_REQUEST, e))?,
        None => None,
    };

    let (loop_config_patch, loop_state_patch) = match normalized {
        None => {
            state
                .orchestrator
                .abort_loop_check(task_id, LoopCheckAbortReason::UserStopped)
                .await;
            let next_state = match task.loop_state {
                Some(mut existing) => {
                    if existing.phase != LoopPhase::Stopped {
                        existing.phase = LoopPhase::Stopped;
                        existing.stop_reason = Some(LoopStopReason::UserStopped);
                        existing.stop_after_current = false;
                    }
                    Some(Some(existing))
                }
                None => Some(None),
            };
            (Some(None), next_state)
        }
        Some(cfg) => {
            let active_or_queued = matches!(
                task.status,
                OrchTaskStatus::Running | OrchTaskStatus::Queued | OrchTaskStatus::Testing
            ) || state.orchestrator.is_task_active(task_id).await;
            let next_state = match task.loop_state {
                Some(mut existing) => {
                    if active_or_queued
                        && matches!(existing.phase, LoopPhase::Stopped | LoopPhase::Idle)
                    {
                        existing.iteration = existing.iteration.max(1);
                        existing.phase = LoopPhase::Running;
                        existing.stop_reason = None;
                        existing.stop_after_current = false;
                    }
                    Some(Some(existing))
                }
                None => {
                    if active_or_queued {
                        Some(Some(OrchLoopState::initial_running()))
                    } else {
                        Some(Some(OrchLoopState::default()))
                    }
                }
            };
            (Some(Some(cfg)), next_state)
        }
    };

    let updated = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            loop_config: loop_config_patch,
            loop_state: loop_state_patch,
            ..Default::default()
        },
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{task_id}' not found")))?;

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    Ok(updated)
}

pub async fn stop_loop(
    state: &AppState,
    task_id: &str,
    graceful: bool,
) -> Result<OrchTask, (StatusCode, String)> {
    let task = store::get_task(&state.db, task_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{task_id}' not found")))?;

    if graceful {
        let mut next_state = task
            .loop_state
            .unwrap_or_else(OrchLoopState::initial_running);
        if next_state.phase != LoopPhase::Stopped {
            next_state.stop_after_current = true;
        }
        let updated = store::update_task(
            &state.db,
            task_id,
            UpdateOrchTaskParams {
                loop_state: Some(Some(next_state)),
                ..Default::default()
            },
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{task_id}' not found")))?;
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskUpdated {
                task: updated.clone(),
            },
        );
        return Ok(updated);
    }

    let leftovers = state.acp_manager.snapshot_chat_processes(task_id).await;
    state
        .orchestrator
        .abort_loop_check(task_id, LoopCheckAbortReason::UserStopped)
        .await;
    state.orchestrator.stop_active_task(task_id).await;
    state.orchestrator.clear_queued_merge_state(task_id).await;
    state
        .acp_manager
        .terminate_chat_processes(task_id, leftovers)
        .await;
    let mut tagged = ProcessSnapshot::default();
    tagged.include_tagged(task_id).await;
    tagged.terminate().await;

    let mut next_state = task.loop_state.unwrap_or_default();
    next_state.phase = LoopPhase::Stopped;
    next_state.stop_reason = Some(LoopStopReason::UserStopped);
    next_state.stop_after_current = false;

    let should_pause = matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::Queued | OrchTaskStatus::Testing
    );
    if should_pause {
        let _ = store::set_queue_reason(&state.db, task_id, None);
    }

    let updated = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: should_pause.then_some(OrchTaskStatus::Paused),
            current_activity: should_pause.then(|| Some("Loop stopped".to_string())),
            merge_queued: should_pause.then_some(false),
            merge_queued_strategy: should_pause.then_some(None),
            loop_state: Some(Some(next_state)),
            ..Default::default()
        },
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{task_id}' not found")))?;

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    Ok(updated)
}

fn parse_stop_decision_choice(answer: Option<&str>) -> StopDecisionChoice {
    let raw = answer.unwrap_or("").trim();
    let lower = raw.to_ascii_lowercase();
    if lower == "finish"
        || lower == "keep current changes"
        || lower.starts_with("keep current changes")
    {
        return StopDecisionChoice::Finish;
    }
    if lower == "extend_5"
        || lower == "add 5 more iterations"
        || lower.starts_with("add 5 more iterations")
    {
        return StopDecisionChoice::Extend {
            extra: 5,
            note: None,
        };
    }
    if lower == "retry_once"
        || lower == "retry 1 more iteration"
        || lower.starts_with("retry 1 more iteration")
    {
        return StopDecisionChoice::Extend {
            extra: 1,
            note: None,
        };
    }
    let note = (!raw.is_empty()).then(|| raw.to_string());
    StopDecisionChoice::Extend { extra: 3, note }
}

pub async fn handle_loop_stop_decision_resolved(
    state: &AppState,
    task_id: &str,
    decision: &OrchDecision,
    answer: Option<&str>,
) -> Result<bool, String> {
    if !is_loop_stop_decision(decision) {
        return Ok(false);
    }
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(true);
    };
    if task.status == OrchTaskStatus::Cancelled {
        return Ok(true);
    }

    match parse_stop_decision_choice(answer) {
        StopDecisionChoice::Finish => {
            let mut next_state = task.loop_state.unwrap_or_default();
            next_state.phase = LoopPhase::Stopped;
            next_state.stop_after_current = false;
            if next_state.stop_reason.is_none() {
                next_state.stop_reason = Some(LoopStopReason::UserStopped);
            }
            if let Some(updated) = store::update_task(
                &state.db,
                task_id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Testing),
                    current_activity: Some(None),
                    loop_state: Some(Some(next_state)),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
            let _ = settle::settle_finished_task(state, task_id, None).await?;
            Ok(true)
        }
        StopDecisionChoice::Extend { extra, note } => {
            let mut config = task.loop_config.unwrap_or_default();
            let mut loop_state = task
                .loop_state
                .unwrap_or_else(OrchLoopState::initial_running);
            let current_iter = loop_state.iteration.max(1);
            config.max_iterations = current_iter
                .saturating_add(extra)
                .min(MAX_LOOP_ITERATIONS);
            let next_iter = current_iter.saturating_add(1).min(config.max_iterations);
            let last_check = loop_state.last_check.clone();

            loop_state.iteration = next_iter;
            loop_state.phase = LoopPhase::Running;
            loop_state.stop_reason = None;
            loop_state.stop_after_current = false;
            loop_state.identical_failure_streak = 0;
            loop_state.last_failure_fingerprint = None;

            if let Some(updated) = store::update_task(
                &state.db,
                task_id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Queued),
                    current_activity: Some(Some(format!(
                        "Starting iteration {}/{}…",
                        loop_state.iteration, config.max_iterations
                    ))),
                    loop_config: Some(Some(config.clone())),
                    loop_state: Some(Some(loop_state.clone())),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }

            let prompt = match config.mode {
                LoopMode::ShellCheck => match last_check.as_ref() {
                    Some(check) => build_shell_retry_prompt(
                        &config,
                        loop_state.iteration,
                        check,
                        note.as_deref(),
                        None,
                    ),
                    None => build_self_check_retry_prompt(
                        &config,
                        loop_state.iteration,
                        None,
                        note.as_deref(),
                        None,
                    ),
                },
                LoopMode::SelfCheck | LoopMode::Off => build_self_check_retry_prompt(
                    &config,
                    loop_state.iteration,
                    last_check.as_ref().map(|c| c.output_tail.as_str()),
                    note.as_deref(),
                    None,
                ),
            };
            dispatch_next_iteration(state, task_id, prompt, Vec::new()).await?;
            Ok(true)
        }
    }
}

pub async fn record_self_check_retry(
    state: &AppState,
    task_id: &str,
    reason: &str,
    next_focus: Option<&str>,
    failure_key: Option<&str>,
) -> Result<Value, String> {
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if !task.has_active_loop() || task.loop_mode() != LoopMode::SelfCheck {
        return Err(
            "task_loop_retry is only available when this thread has an active self_check loop"
                .to_string(),
        );
    }
    let config = task
        .loop_config
        .clone()
        .ok_or_else(|| "Loop configuration missing".to_string())?;
    let mut loop_state = task
        .loop_state
        .clone()
        .unwrap_or_else(OrchLoopState::initial_running);
    loop_state.iteration = loop_state.iteration.max(1);

    let escalation = super::work_types::record_verification_failure_and_maybe_escalate(state, task_id)
        .await
        .ok()
        .flatten();
    let escalation_note = format_escalation_note(escalation.as_ref());

    let trimmed_reason = reason.trim();
    let mut summary_text = match next_focus.map(str::trim).filter(|s| !s.is_empty()) {
        Some(focus) => format!("{trimmed_reason}\nNext focus: {focus}"),
        None => trimmed_reason.to_string(),
    };
    if let Some(note) = escalation_note.as_deref() {
        summary_text.push_str("\n\n");
        summary_text.push_str(note);
    }
    let fp_source = failure_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed_reason);
    let check_result = OrchLoopCheckResult {
        iteration: loop_state.iteration,
        passed: false,
        exit_code: None,
        timed_out: false,
        duration_ms: 0,
        output_tail: truncate_output_tail(&summary_text, MAX_OUTPUT_TAIL_BYTES),
        fingerprint: Some(fingerprint_failure(None, fp_source)),
        checked_at: store::now_rfc3339(),
    };

    let decision = evaluate_iteration_with_escalation(
        &config,
        &mut loop_state,
        check_result,
        escalation.is_some(),
    );
    state.orchestrator.mark_turn_handed_back(task_id).await;

    match decision {
        LoopDecision::RetryNext { next_iteration } => {
            if let Some(updated) = store::update_task(
                &state.db,
                task_id,
                UpdateOrchTaskParams {
                    current_activity: Some(Some(format!(
                        "Scheduling iteration {next_iteration}/{}…",
                        config.max_iterations
                    ))),
                    loop_state: Some(Some(loop_state)),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
            let instruction = match escalation_note.as_deref() {
                Some(note) => format!(
                    "{note} End your current turn immediately. Roger will automatically dispatch the next iteration."
                ),
                None => "End your current turn immediately. Roger will automatically dispatch the next iteration.".to_string(),
            };
            Ok(json!({
                "action": "retry_scheduled",
                "next_iteration": next_iteration,
                "max_iterations": config.max_iterations,
                "instruction": instruction
            }))
        }
        LoopDecision::StopAndSurface { reason: stop_reason } => {
            let decision_card =
                surface_loop_stop_decision(state, &task, &config, loop_state, stop_reason).await?;
            Ok(json!({
                "action": "stopped",
                "stop_reason": stop_reason,
                "decision_id": decision_card.id,
                "instruction": "Loop safety limit reached and a Decision Card has been presented to the user. End your current turn immediately."
            }))
        }
        LoopDecision::PassAndSettle => Ok(json!({
            "action": "passed"
        })),
    }
}

fn stop_loop_on_dispatch_error(
    state: &AppState,
    task_id: &str,
    mut loop_state: OrchLoopState,
    err: &str,
) -> Result<(), String> {
    loop_state.phase = LoopPhase::Stopped;
    loop_state.stop_reason = Some(LoopStopReason::TurnError);
    loop_state.stop_after_current = false;
    if let Some(updated) = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            current_activity: Some(None),
            error: Some(Some(err.to_string())),
            loop_state: Some(Some(loop_state)),
            ..Default::default()
        },
    )? {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    }
    Ok(())
}

pub async fn handle_turn_finished(
    state: &AppState,
    task_id: &str,
    final_content: &str,
    called_complete: bool,
) -> Result<bool, String> {
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(false);
    };
    if !task.has_active_loop() {
        return Ok(false);
    }
    let Some(config) = task.loop_config.clone() else {
        return Ok(false);
    };
    let mut loop_state = task
        .loop_state
        .clone()
        .unwrap_or_else(OrchLoopState::initial_running);
    loop_state.iteration = loop_state.iteration.max(1);

    match config.mode {
        LoopMode::Off => Ok(false),
        LoopMode::SelfCheck => {
            if called_complete {
                let _ = super::work_types::reset_verification_failures(&state.db, task_id);
                let summary_tail = if !task.latest_summary.trim().is_empty() {
                    &task.latest_summary
                } else {
                    final_content
                };
                let result = OrchLoopCheckResult {
                    iteration: loop_state.iteration,
                    passed: true,
                    exit_code: Some(0),
                    timed_out: false,
                    duration_ms: 0,
                    output_tail: truncate_output_tail(summary_tail, MAX_OUTPUT_TAIL_BYTES),
                    fingerprint: None,
                    checked_at: store::now_rfc3339(),
                };
                let _ = evaluate_iteration(&config, &mut loop_state, result);
                if let Some(updated) = store::update_task(
                    &state.db,
                    task_id,
                    UpdateOrchTaskParams {
                        loop_state: Some(Some(loop_state)),
                        ..Default::default()
                    },
                )? {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                }
                return Ok(false);
            }

            if loop_state.phase == LoopPhase::WaitingRetry {
                if loop_state.stop_after_current {
                    loop_state.phase = LoopPhase::Stopped;
                    loop_state.stop_reason = Some(LoopStopReason::UserStopped);
                    loop_state.stop_after_current = false;
                    if let Some(updated) = store::update_task(
                        &state.db,
                        task_id,
                        UpdateOrchTaskParams {
                            current_activity: Some(None),
                            loop_state: Some(Some(loop_state)),
                            ..Default::default()
                        },
                    )? {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    }
                    return Ok(false);
                }
                let (user_note, attachments) = take_queued_user_notes(state, task_id);
                let prompt = build_self_check_retry_prompt(
                    &config,
                    loop_state.iteration,
                    loop_state.last_check.as_ref().map(|c| c.output_tail.as_str()),
                    user_note.as_deref(),
                    None,
                );
                if let Err(err) = dispatch_next_iteration(state, task_id, prompt, attachments).await
                {
                    stop_loop_on_dispatch_error(state, task_id, loop_state, &err)?;
                }
                return Ok(true);
            }

            let escalation = super::work_types::record_verification_failure_and_maybe_escalate(
                state, task_id,
            )
            .await
            .ok()
            .flatten();
            let escalation_note = format_escalation_note(escalation.as_ref());

            let summary_src = if final_content.trim().is_empty() {
                "Worker exited without calling task_complete or task_loop_retry"
            } else {
                final_content
            };
            let result = OrchLoopCheckResult {
                iteration: loop_state.iteration,
                passed: false,
                exit_code: None,
                timed_out: false,
                duration_ms: 0,
                output_tail: truncate_output_tail(summary_src, MAX_OUTPUT_TAIL_BYTES),
                fingerprint: Some(fingerprint_failure(None, summary_src)),
                checked_at: store::now_rfc3339(),
            };
            match evaluate_iteration_with_escalation(
                &config,
                &mut loop_state,
                result,
                escalation.is_some(),
            ) {
                LoopDecision::PassAndSettle => {
                    if let Some(updated) = store::update_task(
                        &state.db,
                        task_id,
                        UpdateOrchTaskParams {
                            loop_state: Some(Some(loop_state)),
                            ..Default::default()
                        },
                    )? {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    }
                    Ok(false)
                }
                LoopDecision::RetryNext { next_iteration } => {
                    if let Some(updated) = store::update_task(
                        &state.db,
                        task_id,
                        UpdateOrchTaskParams {
                            current_activity: Some(Some(format!(
                                "Retrying ({next_iteration}/{})…",
                                config.max_iterations
                            ))),
                            loop_state: Some(Some(loop_state.clone())),
                            ..Default::default()
                        },
                    )? {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    }
                    let (user_note, attachments) = take_queued_user_notes(state, task_id);
                    let prompt = build_self_check_retry_prompt(
                        &config,
                        next_iteration,
                        loop_state.last_check.as_ref().map(|c| c.output_tail.as_str()),
                        user_note.as_deref(),
                        escalation_note.as_deref(),
                    );
                    if let Err(err) =
                        dispatch_next_iteration(state, task_id, prompt, attachments).await
                    {
                        stop_loop_on_dispatch_error(state, task_id, loop_state, &err)?;
                    }
                    Ok(true)
                }
                LoopDecision::StopAndSurface { reason } => {
                    surface_loop_stop_decision(state, &task, &config, loop_state, reason).await?;
                    Ok(true)
                }
            }
        }
        LoopMode::ShellCheck => {
            let Some(verify_command) = config
                .verify_command
                .clone()
                .filter(|s| !s.trim().is_empty())
            else {
                return Ok(false);
            };

            loop_state.phase = LoopPhase::Checking;
            if let Some(updated) = store::update_task(
                &state.db,
                task_id,
                UpdateOrchTaskParams {
                    current_activity: Some(Some(format!(
                        "Checking ({}/{})…",
                        loop_state.iteration, config.max_iterations
                    ))),
                    loop_state: Some(Some(loop_state.clone())),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }

            let mut cancel_rx = state.orchestrator.register_loop_check(task_id).await;
            let on_worker = state.db.get_settings().unwrap_or_default().local_no_project_work
                && task.project_id.as_deref().is_some_and(|id| !id.trim().is_empty());
            let held_abort = state
                .orchestrator
                .hold_loop_check(task_id, !on_worker, &mut cancel_rx)
                .await;
            let verify_outcome = match held_abort {
                Some(reason) => ShellVerifyOutcome::Aborted(reason),
                None => {
                    run_shell_verify(
                        state,
                        &task,
                        loop_state.iteration,
                        &verify_command,
                        config.check_timeout_secs,
                        cancel_rx,
                    )
                    .await
                }
            };
            state.orchestrator.unregister_loop_check(task_id).await;

            match verify_outcome {
                ShellVerifyOutcome::Aborted(LoopCheckAbortReason::ComputePaused) => {
                    let _ = store::hold_prompt(&state.db, task_id, COMPUTE_PAUSE_RESUME_PROMPT);
                    let _ = store::set_queue_reason(
                        &state.db,
                        task_id,
                        Some("Paused for compute during verification"),
                    );
                    loop_state.phase = LoopPhase::Idle;
                    if let Some(updated) = store::update_task(
                        &state.db,
                        task_id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Queued),
                            current_activity: Some(None),
                            compute_paused_at: Some(Some(store::now_rfc3339())),
                            loop_state: Some(Some(loop_state)),
                            ..Default::default()
                        },
                    )? {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    }
                    state.compute.notify_change();
                    Ok(true)
                }
                ShellVerifyOutcome::Aborted(LoopCheckAbortReason::DevReload) => {
                    if let Some(updated) = store::update_task(
                        &state.db,
                        task_id,
                        UpdateOrchTaskParams {
                            current_activity: Some(Some("Reloading backend…".to_string())),
                            ..Default::default()
                        },
                    )? {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    }
                    Ok(true)
                }
                ShellVerifyOutcome::Aborted(LoopCheckAbortReason::Cancelled) => {
                    if let Some(current) = store::get_task(&state.db, task_id)? {
                        if current
                            .loop_state
                            .as_ref()
                            .is_some_and(|s| s.phase == LoopPhase::Checking)
                        {
                            loop_state.phase = LoopPhase::Stopped;
                            loop_state.stop_reason = Some(LoopStopReason::Cancelled);
                            loop_state.stop_after_current = false;
                            if let Some(updated) = store::update_task(
                                &state.db,
                                task_id,
                                UpdateOrchTaskParams {
                                    loop_state: Some(Some(loop_state)),
                                    ..Default::default()
                                },
                            )? {
                                state
                                    .orchestrator
                                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                            }
                        }
                    }
                    Ok(true)
                }
                ShellVerifyOutcome::Aborted(LoopCheckAbortReason::UserStopped) => {
                    if let Some(current) = store::get_task(&state.db, task_id)? {
                        if current
                            .loop_state
                            .as_ref()
                            .is_some_and(|s| s.phase == LoopPhase::Checking)
                        {
                            loop_state.phase = LoopPhase::Stopped;
                            loop_state.stop_reason = Some(LoopStopReason::UserStopped);
                            loop_state.stop_after_current = false;
                            if let Some(updated) = store::update_task(
                                &state.db,
                                task_id,
                                UpdateOrchTaskParams {
                                    loop_state: Some(Some(loop_state)),
                                    ..Default::default()
                                },
                            )? {
                                state
                                    .orchestrator
                                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                            }
                        }
                    }
                    Ok(true)
                }
                ShellVerifyOutcome::Completed(result) => {
                    let Some(current) = store::get_task(&state.db, task_id)? else {
                        return Ok(true);
                    };
                    if current.status == OrchTaskStatus::Cancelled || !current.has_active_loop() {
                        return Ok(true);
                    }
                    let live_config = current.loop_config.clone().unwrap_or(config);
                    if let Some(live_state) = current.loop_state.as_ref() {
                        loop_state.stop_after_current = live_state.stop_after_current;
                    }

                    let escalation = if result.passed {
                        let _ = super::work_types::reset_verification_failures(&state.db, task_id);
                        None
                    } else {
                        super::work_types::record_verification_failure_and_maybe_escalate(
                            state, task_id,
                        )
                        .await
                        .ok()
                        .flatten()
                    };
                    let escalation_note = format_escalation_note(escalation.as_ref());

                    match evaluate_iteration_with_escalation(
                        &live_config,
                        &mut loop_state,
                        result.clone(),
                        escalation.is_some(),
                    ) {
                        LoopDecision::PassAndSettle => {
                            if let Some(updated) = store::update_task(
                                &state.db,
                                task_id,
                                UpdateOrchTaskParams {
                                    current_activity: Some(None),
                                    loop_state: Some(Some(loop_state)),
                                    ..Default::default()
                                },
                            )? {
                                state
                                    .orchestrator
                                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                            }
                            Ok(false)
                        }
                        LoopDecision::RetryNext { next_iteration } => {
                            if let Some(updated) = store::update_task(
                                &state.db,
                                task_id,
                                UpdateOrchTaskParams {
                                    current_activity: Some(Some(format!(
                                        "Retrying ({next_iteration}/{})…",
                                        live_config.max_iterations
                                    ))),
                                    loop_state: Some(Some(loop_state.clone())),
                                    ..Default::default()
                                },
                            )? {
                                state
                                    .orchestrator
                                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                            }
                            let (user_note, attachments) = take_queued_user_notes(state, task_id);
                            let prompt = build_shell_retry_prompt(
                                &live_config,
                                next_iteration,
                                &result,
                                user_note.as_deref(),
                                escalation_note.as_deref(),
                            );
                            if let Err(err) =
                                dispatch_next_iteration(state, task_id, prompt, attachments).await
                            {
                                stop_loop_on_dispatch_error(state, task_id, loop_state, &err)?;
                            }
                            Ok(true)
                        }
                        LoopDecision::StopAndSurface { reason } => {
                            surface_loop_stop_decision(
                                state,
                                &current,
                                &live_config,
                                loop_state,
                                reason,
                            )
                            .await?;
                            Ok(true)
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::types::{
        MAX_LOOP_CHECK_TIMEOUT_SECS, MIN_LOOP_CHECK_TIMEOUT_SECS,
    };

    fn shell_config(max_iterations: u32, max_identical_failures: u32) -> OrchLoopConfig {
        OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            max_iterations,
            verify_command: Some("cargo test".to_string()),
            check_criteria: None,
            check_timeout_secs: 60,
            max_identical_failures,
        }
    }

    fn failed_result(iteration: u32, fp: &str, timed_out: bool) -> OrchLoopCheckResult {
        OrchLoopCheckResult {
            iteration,
            passed: false,
            exit_code: (!timed_out).then_some(1),
            timed_out,
            duration_ms: 42,
            output_tail: format!("failure {fp}"),
            fingerprint: Some(fp.to_string()),
            checked_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    fn passed_result(iteration: u32) -> OrchLoopCheckResult {
        OrchLoopCheckResult {
            iteration,
            passed: true,
            exit_code: Some(0),
            timed_out: false,
            duration_ms: 15,
            output_tail: "ok".to_string(),
            fingerprint: None,
            checked_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn config_normalization_validates_and_clamps() {
        let off = OrchLoopConfig::default().normalized().unwrap();
        assert!(off.is_none());

        let missing_cmd = OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            verify_command: Some("   ".to_string()),
            ..Default::default()
        };
        assert!(missing_cmd.normalized().is_err());

        let clamped = OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            max_iterations: 999,
            verify_command: Some("  bun test  ".to_string()),
            check_criteria: Some("   ".to_string()),
            check_timeout_secs: 1,
            max_identical_failures: 0,
        }
        .normalized()
        .unwrap()
        .unwrap();
        assert_eq!(clamped.max_iterations, MAX_LOOP_ITERATIONS);
        assert_eq!(clamped.check_timeout_secs, MIN_LOOP_CHECK_TIMEOUT_SECS);
        assert_eq!(clamped.max_identical_failures, 1);
        assert_eq!(clamped.verify_command.as_deref(), Some("bun test"));
        assert_eq!(clamped.check_criteria, None);

        let high_timeout = OrchLoopConfig {
            mode: LoopMode::SelfCheck,
            max_iterations: 0,
            verify_command: None,
            check_criteria: Some("All checks green".to_string()),
            check_timeout_secs: 99_999,
            max_identical_failures: 50,
        }
        .normalized()
        .unwrap()
        .unwrap();
        assert_eq!(high_timeout.max_iterations, 1);
        assert_eq!(high_timeout.check_timeout_secs, MAX_LOOP_CHECK_TIMEOUT_SECS);
        assert_eq!(high_timeout.max_identical_failures, MAX_LOOP_ITERATIONS);
    }

    #[test]
    fn fingerprint_normalizes_ansi_timestamps_durations_and_hex() {
        let run_a = "\x1b[31mFAIL\x1b[0m 2026-04-12T10:23:45.123Z ptr=0x7fff1234abcd took 123ms (1.25s)\nassertion failed: expected 2, got 3";
        let run_b = "FAIL 2026-04-12T11:59:01.999999+02:00 ptr=0x0000deadbeef took 987ms (4.50s)\nassertion failed: expected 2, got 3";
        let run_c = "FAIL 2026-04-12T11:59:01Z ptr=0x0000deadbeef took 12ms\nassertion failed: expected 2, got 4";

        let fp_a = fingerprint_failure(Some(1), run_a);
        let fp_b = fingerprint_failure(Some(1), run_b);
        let fp_c = fingerprint_failure(Some(1), run_c);
        let fp_exit2 = fingerprint_failure(Some(2), run_a);

        assert_eq!(fp_a, fp_b);
        assert_ne!(fp_a, fp_c);
        assert_ne!(fp_a, fp_exit2);
        assert_eq!(fp_a.len(), 64);
    }

    #[test]
    fn evaluate_iteration_identical_failure_streak_and_reset() {
        let cfg = shell_config(5, 2);
        let mut st = OrchLoopState::initial_running();

        let d1 = evaluate_iteration(&cfg, &mut st, failed_result(1, "fp_a", false));
        assert_eq!(d1, LoopDecision::RetryNext { next_iteration: 2 });
        assert_eq!(st.identical_failure_streak, 1);
        assert_eq!(st.phase, LoopPhase::WaitingRetry);

        let d2 = evaluate_iteration(&cfg, &mut st, failed_result(2, "fp_b", false));
        assert_eq!(d2, LoopDecision::RetryNext { next_iteration: 3 });
        assert_eq!(st.identical_failure_streak, 1);
        assert_eq!(st.last_failure_fingerprint.as_deref(), Some("fp_b"));

        let d3 = evaluate_iteration(&cfg, &mut st, failed_result(3, "fp_b", false));
        assert_eq!(
            d3,
            LoopDecision::StopAndSurface {
                reason: LoopStopReason::RepeatedFailure
            }
        );
        assert_eq!(st.phase, LoopPhase::Stopped);
        assert_eq!(st.stop_reason, Some(LoopStopReason::RepeatedFailure));
        assert_eq!(st.identical_failure_streak, 2);
    }

    #[test]
    fn evaluate_iteration_stop_after_current_stops_before_retry() {
        let cfg = shell_config(5, 5);
        let mut st = OrchLoopState::initial_running();
        st.stop_after_current = true;

        assert_eq!(
            evaluate_iteration(&cfg, &mut st, failed_result(1, "fp_1", false)),
            LoopDecision::StopAndSurface {
                reason: LoopStopReason::UserStopped
            }
        );
        assert_eq!(st.phase, LoopPhase::Stopped);
        assert_eq!(st.stop_reason, Some(LoopStopReason::UserStopped));
        assert!(!st.stop_after_current);
    }

    #[test]
    fn evaluate_iteration_pass_settles_and_resets_streak() {
        let cfg = shell_config(5, 2);
        let mut st = OrchLoopState::initial_running();
        st.stop_after_current = true;
        st.identical_failure_streak = 1;
        st.last_failure_fingerprint = Some("fp_1".to_string());

        assert_eq!(
            evaluate_iteration(&cfg, &mut st, passed_result(1)),
            LoopDecision::PassAndSettle
        );
        assert_eq!(st.phase, LoopPhase::Stopped);
        assert_eq!(st.stop_reason, Some(LoopStopReason::Passed));
        assert_eq!(st.identical_failure_streak, 0);
        assert_eq!(st.last_failure_fingerprint, None);
        assert!(!st.stop_after_current);
    }

    #[test]
    fn evaluate_iteration_timeout_surfaces_check_timeout_on_cap_or_streak() {
        let cfg = shell_config(5, 2);
        let mut st = OrchLoopState::initial_running();

        assert_eq!(
            evaluate_iteration(&cfg, &mut st, failed_result(1, "fp_timeout", true)),
            LoopDecision::RetryNext { next_iteration: 2 }
        );
        assert_eq!(
            evaluate_iteration(&cfg, &mut st, failed_result(2, "fp_timeout", true)),
            LoopDecision::StopAndSurface {
                reason: LoopStopReason::CheckTimeout
            }
        );
        assert_eq!(st.stop_reason, Some(LoopStopReason::CheckTimeout));

        let single_cfg = shell_config(1, 3);
        let mut st2 = OrchLoopState::initial_running();
        assert_eq!(
            evaluate_iteration(&single_cfg, &mut st2, failed_result(1, "fp_timeout", true)),
            LoopDecision::StopAndSurface {
                reason: LoopStopReason::CheckTimeout
            }
        );
    }

    #[tokio::test]
    async fn configure_stop_and_autonomy_guard_work_end_to_end() {
        use crate::orchestrator::autonomy::{evaluate_decision, DecisionPolicy};
        use crate::orchestrator::store::CreateOrchTaskParams;
        use crate::orchestrator::types::AutonomyMode;
        use crate::db::Database;
        use crate::runtime::agent_registry::AgentRegistry;
        use uuid::Uuid;

        let dir = std::env::temp_dir().join(format!("roger-loop-runner-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Loop test task".to_string(),
                goal: "Pass check".to_string(),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let configured = configure_loop(
            &state,
            &task.id,
            Some(OrchLoopConfig {
                mode: LoopMode::SelfCheck,
                max_iterations: 4,
                verify_command: None,
                check_criteria: Some("All unit tests pass".to_string()),
                check_timeout_secs: 60,
                max_identical_failures: 2,
            }),
        )
        .await
        .unwrap();
        assert!(configured.has_active_loop());
        assert_eq!(configured.loop_mode(), LoopMode::SelfCheck);
        assert_eq!(
            configured.loop_state.as_ref().map(|s| s.phase),
            Some(LoopPhase::Running)
        );
        assert!(worker_context_section(&configured)
            .unwrap()
            .contains("task_loop_retry"));

        let graceful = stop_loop(&state, &task.id, true).await.unwrap();
        assert!(graceful.loop_state.as_ref().unwrap().stop_after_current);

        let stopped = stop_loop(&state, &task.id, false).await.unwrap();
        assert_eq!(stopped.status, OrchTaskStatus::Paused);
        assert_eq!(
            stopped.loop_state.as_ref().map(|s| (s.phase, s.stop_reason)),
            Some((LoopPhase::Stopped, Some(LoopStopReason::UserStopped)))
        );

        let auto_task = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                autonomy_mode: Some(AutonomyMode::Full),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        let stop_dec = OrchDecision {
            id: "odec_loop".to_string(),
            task_id: task.id.clone(),
            kind: "decision".to_string(),
            title: "Loop stopped — reached 4/4 iterations".to_string(),
            question: "How would you like to proceed?".to_string(),
            summary: String::new(),
            options: vec![],
            questions: vec![],
            status: "pending".to_string(),
            answer: None,
            outcome: None,
            created_at: String::new(),
            resolved_at: None,
        };
        assert_eq!(
            evaluate_decision(&auto_task, &stop_dec),
            DecisionPolicy::PauseForUser {
                reason: "loop_stop_requires_user"
            }
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn shell_verify_runs_command_captures_output_and_handles_timeout() {
        use crate::orchestrator::store::CreateOrchTaskParams;
        use crate::db::Database;
        use crate::runtime::agent_registry::AgentRegistry;
        use uuid::Uuid;

        let dir = std::env::temp_dir().join(format!("roger-loop-shell-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Shell verify test".to_string(),
                goal: "Verify shell check".to_string(),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let (_tx1, rx1) = oneshot::channel();
        match run_shell_verify(&state, &task, 1, "echo hello-loop && exit 0", 10, rx1).await {
            ShellVerifyOutcome::Completed(res) => {
                assert!(res.passed);
                assert_eq!(res.exit_code, Some(0));
                assert!(!res.timed_out);
                assert!(res.output_tail.contains("hello-loop"));
            }
            ShellVerifyOutcome::Aborted(r) => panic!("unexpected abort: {r:?}"),
        }

        let (_tx2, rx2) = oneshot::channel();
        match run_shell_verify(&state, &task, 1, "echo boom-err >&2 && exit 3", 10, rx2).await {
            ShellVerifyOutcome::Completed(res) => {
                assert!(!res.passed);
                assert_eq!(res.exit_code, Some(3));
                assert!(res.fingerprint.is_some());
                assert!(res.output_tail.contains("boom-err"));
            }
            ShellVerifyOutcome::Aborted(r) => panic!("unexpected abort: {r:?}"),
        }

        let (_tx3, rx3) = oneshot::channel();
        match run_shell_verify(&state, &task, 1, "sleep 5", 1, rx3).await {
            ShellVerifyOutcome::Completed(res) => {
                assert!(!res.passed);
                assert!(res.timed_out);
                assert!(res.output_tail.contains("timed out"));
            }
            ShellVerifyOutcome::Aborted(r) => panic!("unexpected abort: {r:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_hub_with_no_project_work_verifies_on_a_worker() {
        use crate::orchestrator::lifecycle_fixture::fixture;
        use crate::orchestrator::merge_gate_tests::{
            pair, run_no_project_work, FakeWorker,
        };

        let f = fixture().await;
        let (worker, url) = FakeWorker::start(&f).await;
        pair(&f.state, &url);
        run_no_project_work(&f.state);
        let (task, dir) = f.thread("verified remotely", None).await;
        std::fs::write(dir.join("uncommitted.txt"), "only on the hub\n").unwrap();

        let (_tx, rx) = oneshot::channel();
        let command = "cat uncommitted.txt && exit 3";
        match run_shell_verify(&f.state, &task, 1, command, 30, rx).await {
            ShellVerifyOutcome::Completed(result) => {
                assert_eq!(result.exit_code, Some(3), "{result:?}");
                assert!(result.output_tail.contains("only on the hub"), "{result:?}");
            }
            ShellVerifyOutcome::Aborted(reason) => panic!("aborted: {reason:?}"),
        }
        assert_eq!(worker.exec_count(), 1);

        let (tx, rx) = oneshot::channel();
        let stop = async {
            while worker.exec_count() < 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            tx.send(LoopCheckAbortReason::UserStopped).unwrap();
        };
        let (outcome, ()) = tokio::join!(
            run_shell_verify(&f.state, &task, 2, "sleep 30", 60, rx),
            stop
        );
        assert!(matches!(outcome, ShellVerifyOutcome::Aborted(_)));
        tokio::time::timeout(Duration::from_secs(10), async {
            while worker.deleted.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the worker should be told to stop");
    }

    #[tokio::test]
    async fn handle_turn_finished_surfaces_stop_decision_and_finish_settles() {
        use crate::orchestrator::store::CreateOrchTaskParams;
        use crate::db::Database;
        use crate::runtime::agent_registry::AgentRegistry;
        use uuid::Uuid;

        let dir = std::env::temp_dir().join(format!("roger-loop-stop-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Loop stop card test".to_string(),
                goal: "Check stop decision".to_string(),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let _ = configure_loop(
            &state,
            &task.id,
            Some(OrchLoopConfig {
                mode: LoopMode::ShellCheck,
                max_iterations: 5,
                verify_command: Some("echo failing-check && exit 1".to_string()),
                check_criteria: None,
                check_timeout_secs: 15,
                max_identical_failures: 1,
            }),
        )
        .await
        .unwrap();

        let handled = handle_turn_finished(&state, &task.id, "attempted fix", false)
            .await
            .unwrap();
        assert!(handled);

        let after_stop = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(after_stop.status, OrchTaskStatus::NeedsDecision);
        assert_eq!(
            after_stop.loop_state.as_ref().and_then(|s| s.stop_reason),
            Some(LoopStopReason::RepeatedFailure)
        );
        let decisions = store::list_decisions(&state.db, Some(&task.id)).unwrap();
        assert_eq!(decisions.len(), 1);
        assert!(is_loop_stop_decision(&decisions[0]));

        let resolved_handled =
            handle_loop_stop_decision_resolved(&state, &task.id, &decisions[0], Some("finish"))
                .await
                .unwrap();
        assert!(resolved_handled);

        let settled = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(settled.status, OrchTaskStatus::Completed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn self_check_retry_schedules_and_stops_at_cap() {
        use crate::orchestrator::store::CreateOrchTaskParams;
        use crate::db::Database;
        use crate::runtime::agent_registry::AgentRegistry;
        use uuid::Uuid;

        let dir = std::env::temp_dir().join(format!("roger-loop-self-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Self-check loop test".to_string(),
                goal: "Iterate until clean".to_string(),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let _ = configure_loop(
            &state,
            &task.id,
            Some(OrchLoopConfig {
                mode: LoopMode::SelfCheck,
                max_iterations: 2,
                verify_command: None,
                check_criteria: Some("Visual polish complete".to_string()),
                check_timeout_secs: 60,
                max_identical_failures: 2,
            }),
        )
        .await
        .unwrap();

        let r1 = record_self_check_retry(
            &state,
            &task.id,
            "Contrast still low",
            Some("Adjust badge border"),
            Some("contrast-1"),
        )
        .await
        .unwrap();
        assert_eq!(r1["action"], "retry_scheduled");
        assert_eq!(r1["next_iteration"], 2);

        let mid = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(
            mid.loop_state.as_ref().map(|s| (s.iteration, s.phase)),
            Some((2, LoopPhase::WaitingRetry))
        );

        let r2 = record_self_check_retry(
            &state,
            &task.id,
            "Spacing misaligned",
            None,
            Some("spacing-2"),
        )
        .await
        .unwrap();
        assert_eq!(r2["action"], "stopped");
        assert_eq!(r2["stop_reason"], "max_iterations");

        let ended = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(ended.status, OrchTaskStatus::NeedsDecision);
        assert_eq!(
            ended.loop_state.as_ref().and_then(|s| s.stop_reason),
            Some(LoopStopReason::MaxIterations)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
