use crate::coordination::orchestrator::remote_exec;
use crate::coordination::orchestrator::types::{
    OrchEvent, OrchTask, ResolvedRunTarget, RunTargetSource, StartTaskTestRunReq,
    StartTaskTestRunResponse, TaskTestRun,
};
use crate::coordination::state::AppState;
use crate::models::{sanitize_run_commands, RunCommandSpec, UpdateProjectReq};
use crate::workspace::run_targets::resolve_task_run_targets;
use crate::worker::protocol::WorkerExecState;
use crate::workspace::terminal::{CommandSessionParams, TerminalManager};
use axum::http::StatusCode;
use chrono::Utc;
use futures_util::future::join_all;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use uuid::Uuid;

const OUTPUT_TAIL_BYTES: usize = 512;
const REMOTE_RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60 * 60);

struct ActiveTaskRun {
    run: TaskTestRun,
    url_from_output: bool,
}

#[derive(Default)]
struct EarlyRunEvents {
    ready: bool,
    detected_url: Option<String>,
    exit: Option<Option<i32>>,
}

#[derive(Clone, Default)]
pub struct TaskTestRunner {
    runs: Arc<StdMutex<HashMap<String, ActiveTaskRun>>>,
}

pub fn resolve_task_base_dir(state: &AppState, task: &OrchTask) -> Option<PathBuf> {
    if let Some(wt) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let wt_path = Path::new(wt);
        return wt_path.is_dir().then(|| wt_path.to_path_buf());
    }
    if let Some(pid) = task.project_id.as_deref() {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            let p = proj.path.trim();
            if !p.is_empty() && Path::new(p).is_dir() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

pub fn resolve_safe_subdir(
    base_dir: &Path,
    cwd_rel: Option<&str>,
) -> Result<(PathBuf, Option<String>), String> {
    let canon_base = std::fs::canonicalize(base_dir)
        .map_err(|e| format!("Base workspace directory is invalid: {e}"))?;
    let Some(raw) = cwd_rel.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((canon_base, None));
    };
    if raw.contains('\0') {
        return Err("Subdirectory path contains invalid characters".to_string());
    }
    let rel_path = Path::new(raw);
    if rel_path.is_absolute() {
        return Err("Subdirectory path must be relative to the workspace".to_string());
    }
    let mut normalized_parts = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => normalized_parts.push(part),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Subdirectory path cannot traverse outside the workspace".to_string());
            }
        }
    }
    if normalized_parts.is_empty() {
        return Ok((canon_base, None));
    }
    let mut joined = canon_base.clone();
    for part in &normalized_parts {
        joined.push(part);
    }
    let canon_target = std::fs::canonicalize(&joined)
        .map_err(|e| format!("Subdirectory '{raw}' does not exist: {e}"))?;
    if !canon_target.starts_with(&canon_base) {
        return Err("Subdirectory path escapes the workspace directory".to_string());
    }
    if !canon_target.is_dir() {
        return Err(format!("Subdirectory '{raw}' is not a directory"));
    }
    let normalized = normalized_parts
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/");
    Ok((canon_target, Some(normalized)))
}

pub fn strip_ansi_sequences(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'[' => {
                    i += 1;
                    while i < bytes.len() {
                        let b = bytes[i];
                        i += 1;
                        if (0x40..=0x7e).contains(&b) {
                            break;
                        }
                    }
                }
                b']' => {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                _ => {
                    i += 1;
                }
            }
        } else {
            let ch_str = &input[i..];
            if let Some(ch) = ch_str.chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    out
}

fn is_url_tail_char(ch: char) -> bool {
    !ch.is_whitespace()
        && !ch.is_control()
        && !matches!(
            ch,
            '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';'
        )
}

pub fn detect_localhost_url(chunk: &str) -> Option<String> {
    let cleaned = strip_ansi_sequences(chunk);
    let mut search_from = 0;
    while search_from < cleaned.len() {
        let rest = &cleaned[search_from..];
        let next_http = rest.find("http://");
        let next_https = rest.find("https://");
        let (rel_idx, scheme) = match (next_http, next_https) {
            (Some(a), Some(b)) if a <= b => (a, "http://"),
            (Some(_), Some(b)) => (b, "https://"),
            (Some(a), None) => (a, "http://"),
            (None, Some(b)) => (b, "https://"),
            (None, None) => return None,
        };
        let start = search_from + rel_idx;
        let after_scheme = &cleaned[start + scheme.len()..];
        search_from = start + scheme.len();

        let (matched_host, normalized_host) = if after_scheme.len() >= 9
            && after_scheme[..9].eq_ignore_ascii_case("localhost")
        {
            ("localhost", "localhost")
        } else if after_scheme.starts_with("127.0.0.1") {
            ("127.0.0.1", "127.0.0.1")
        } else if after_scheme.starts_with("0.0.0.0") {
            ("0.0.0.0", "localhost")
        } else {
            continue;
        };

        let after_host = &after_scheme[matched_host.len()..];
        let Some(after_colon) = after_host.strip_prefix(':') else {
            continue;
        };
        let port_len = after_colon
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if port_len == 0 || port_len > 5 {
            continue;
        }
        let Ok(port) = after_colon[..port_len].parse::<u16>() else {
            continue;
        };
        if port == 0 {
            continue;
        }
        let after_port = &after_colon[port_len..];
        let suffix: String = if let Some(first) = after_port.chars().next() {
            if first == '/' || first == '?' || first == '#' {
                after_port.chars().take_while(|&c| is_url_tail_char(c)).collect()
            } else if !is_url_tail_char(first) || first == '.' {
                String::new()
            } else {
                continue;
            }
        } else {
            String::new()
        };
        let mut url = format!("{scheme}{normalized_host}:{port}{suffix}");
        while url.ends_with('.') && url.len() > scheme.len() {
            url.pop();
        }
        return Some(url);
    }
    None
}

impl TaskTestRunner {
    pub fn get_run(&self, task_id: &str) -> Option<TaskTestRun> {
        self.runs
            .lock()
            .ok()
            .and_then(|map| map.get(task_id).map(|entry| entry.run.clone()))
    }

    pub async fn start_run(
        &self,
        state: &AppState,
        task: &OrchTask,
        req: StartTaskTestRunReq,
    ) -> Result<StartTaskTestRunResponse, (StatusCode, String)> {
        let base_dir = resolve_task_base_dir(state, task).ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "Task has no valid workspace or worktree directory on disk".to_string(),
            )
        })?;

        let project = task
            .project_id
            .as_deref()
            .and_then(|pid| state.db.get_project(pid).ok().flatten());
        let project_commands: &[RunCommandSpec] = project
            .as_ref()
            .map(|p| p.run_commands.as_slice())
            .unwrap_or(&[]);

        let resolved_targets =
            resolve_task_run_targets(&task.run_targets, project_commands, Some(&base_dir));

        let selected: ResolvedRunTarget = select_run_target(&resolved_targets, &req)?;
        let (resolved_cwd, normalized_cwd_rel) =
            resolve_safe_subdir(&base_dir, selected.cwd_rel.as_deref())
                .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

        let is_remote = remote_exec::hub_runs_no_project_work(state) && task.project_id.is_some();
        if let Some(url) = selected.url.as_deref().filter(|_| is_remote) {
            return Err((
                StatusCode::BAD_REQUEST,
                format!(
                    "This hub runs no project work, so it can't serve {} at {url}. Run it on a worker instead.",
                    selected.label
                ),
            ));
        }

        let saved_project = if req.remember_for_project {
            if let Some(proj) = project.clone() {
                let target_key = (
                    selected.command.trim().to_string(),
                    normalized_cwd_rel.as_deref().unwrap_or("").to_string(),
                );
                let already_exists = proj.run_commands.iter().any(|existing| {
                    (
                        existing.command.trim().to_string(),
                        existing.cwd_rel.as_deref().unwrap_or("").trim().to_string(),
                    ) == target_key
                });
                if already_exists {
                    Some(proj)
                } else {
                    let mut next = Vec::with_capacity(proj.run_commands.len() + 1);
                    next.push(RunCommandSpec {
                        id: selected.id.clone(),
                        label: selected.label.clone(),
                        command: selected.command.clone(),
                        cwd_rel: normalized_cwd_rel.clone(),
                        url: selected.url.clone(),
                    });
                    next.extend(proj.run_commands.clone());
                    let sanitized = sanitize_run_commands(next);
                    state
                        .db
                        .update_project(
                            &proj.id,
                            UpdateProjectReq {
                                run_commands: Some(sanitized),
                                ..Default::default()
                            },
                        )
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
                }
            } else {
                None
            }
        } else {
            None
        };

        self.stop_task_run(state, &task.id, None).await;

        let run_id = format!("trun_{}", Uuid::new_v4().simple());
        let task_id = task.id.clone();
        let early = Arc::new(StdMutex::new(EarlyRunEvents::default()));
        let output_tail = Arc::new(StdMutex::new(Vec::<u8>::new()));

        let out_runner = self.clone();
        let out_state = state.clone();
        let out_task_id = task_id.clone();
        let out_run_id = run_id.clone();
        let out_early = early.clone();
        let out_tail = output_tail.clone();
        let on_output: crate::workspace::terminal::TerminalOutputCallback = Arc::new(move |chunk: &[u8]| {
            let text = if let Ok(mut tail) = out_tail.lock() {
                tail.extend_from_slice(chunk);
                if tail.len() > OUTPUT_TAIL_BYTES {
                    let excess = tail.len() - OUTPUT_TAIL_BYTES;
                    tail.drain(0..excess);
                }
                String::from_utf8_lossy(&tail).to_string()
            } else {
                String::from_utf8_lossy(chunk).to_string()
            };
            let Some(found_url) = detect_localhost_url(&text) else {
                return;
            };
            let mut updated_run = None;
            if let Ok(mut early_guard) = out_early.lock() {
                if !early_guard.ready {
                    if early_guard.detected_url.is_none() {
                        early_guard.detected_url = Some(found_url);
                    }
                    return;
                }
            }
            if let Ok(mut map) = out_runner.runs.lock() {
                if let Some(entry) = map.get_mut(&out_task_id) {
                    if entry.run.id == out_run_id && !entry.url_from_output {
                        entry.url_from_output = true;
                        if entry.run.detected_url.as_deref() != Some(found_url.as_str()) {
                            entry.run.detected_url = Some(found_url);
                            updated_run = Some(entry.run.clone());
                        }
                    }
                }
            }
            if let Some(run) = updated_run {
                out_state.orchestrator.publish_event(
                    &out_state,
                    OrchEvent::TaskTestRunUpdated {
                        task_id: out_task_id.clone(),
                        run: Some(run),
                    },
                );
            }
        });

        let exit_runner = self.clone();
        let exit_state = state.clone();
        let exit_task_id = task_id.clone();
        let exit_run_id = run_id.clone();
        let exit_early = early.clone();
        let on_exit: Arc<dyn Fn(Option<i32>) + Send + Sync> = Arc::new(move |exit_code| {
            let mut updated_run = None;
            if let Ok(mut early_guard) = exit_early.lock() {
                if !early_guard.ready {
                    early_guard.exit = Some(exit_code);
                    return;
                }
            }
            if let Ok(mut map) = exit_runner.runs.lock() {
                if let Some(entry) = map.get_mut(&exit_task_id) {
                    if entry.run.id == exit_run_id {
                        entry.run.status = "exited".to_string();
                        entry.run.exit_code = exit_code;
                        entry.run.exited_at = Some(Utc::now().to_rfc3339());
                        updated_run = Some(entry.run.clone());
                    }
                }
            }
            if let Some(run) = updated_run {
                exit_state.orchestrator.publish_event(
                    &exit_state,
                    OrchEvent::TaskTestRunUpdated {
                        task_id: exit_task_id.clone(),
                        run: Some(run),
                    },
                );
                if exit_code == Some(0) {
                    let _ = super::work_types::reset_verification_failures(
                        &exit_state.db,
                        &exit_task_id,
                    );
                } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    let st = exit_state.clone();
                    let tid = exit_task_id.clone();
                    handle.spawn(async move {
                        let _ = super::work_types::record_verification_failure_and_maybe_escalate(
                            &st, &tid,
                        )
                        .await;
                    });
                }
            }
        });

        let remote = if is_remote {
            Some(
                RemoteRun::prepare(state, task, &base_dir, normalized_cwd_rel.as_deref(), &selected.command, &run_id)
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?,
            )
        } else {
            None
        };
        let command = remote
            .as_ref()
            .map_or_else(|| selected.command.clone(), RemoteRun::follow_script);
        let on_output = remote.is_none().then_some(on_output);

        let session = state
            .terminals
            .create_command_session(CommandSessionParams {
                chat_id: Some(task_id.clone()),
                cwd: Some(resolved_cwd.to_string_lossy().to_string()),
                command,
                env: vec![
                    ("ROGER_TEST_RUN_TASK_ID".to_string(), task_id.clone()),
                    ("ROGER_TEST_RUN_ID".to_string(), run_id.clone()),
                ],
                cols: req.cols,
                rows: req.rows,
                on_output,
                on_exit: Some(on_exit),
            })
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

        let mut run = TaskTestRun {
            id: run_id,
            task_id: task_id.clone(),
            terminal_id: session.id.clone(),
            target_id: selected.id,
            label: selected.label,
            command: selected.command,
            cwd: resolved_cwd.to_string_lossy().to_string(),
            cwd_rel: normalized_cwd_rel,
            source: selected.source,
            status: "running".to_string(),
            exit_code: None,
            detected_url: selected.url,
            started_at: Utc::now().to_rfc3339(),
            exited_at: None,
        };
        let mut url_from_output = false;

        let mut early_exit: Option<Option<i32>> = None;
        if let Ok(mut early_guard) = early.lock() {
            if let Some(detected) = early_guard.detected_url.take() {
                run.detected_url = Some(detected);
                url_from_output = true;
            }
            if let Some(exit_code) = early_guard.exit.take() {
                run.status = "exited".to_string();
                run.exit_code = exit_code;
                run.exited_at = Some(Utc::now().to_rfc3339());
                early_exit = Some(exit_code);
            }
            if let Ok(mut map) = self.runs.lock() {
                map.insert(
                    task_id.clone(),
                    ActiveTaskRun {
                        run: run.clone(),
                        url_from_output,
                    },
                );
            }
            early_guard.ready = true;
        }

        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskTestRunUpdated {
                task_id: task_id.clone(),
                run: Some(run.clone()),
            },
        );

        if let Some(remote) = remote {
            tokio::spawn(remote.run(self.clone(), state.clone()));
        }

        if let Some(exit_code) = early_exit {
            if exit_code == Some(0) {
                let _ = super::work_types::reset_verification_failures(&state.db, &task_id);
            } else {
                let _ = super::work_types::record_verification_failure_and_maybe_escalate(
                    state, &task_id,
                )
                .await;
            }
        }

        Ok(StartTaskTestRunResponse {
            run,
            session,
            saved_project,
        })
    }

    pub async fn stop_task_run(
        &self,
        state: &AppState,
        task_id: &str,
        run_id: Option<&str>,
    ) -> bool {
        let removed = {
            let Ok(mut map) = self.runs.lock() else {
                return false;
            };
            let matches = match (map.get(task_id), run_id) {
                (Some(entry), Some(rid)) => entry.run.id == rid,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if matches {
                map.remove(task_id)
            } else {
                None
            }
        };
        let Some(entry) = removed else {
            return false;
        };
        let terminal_id = entry.run.terminal_id;
        let _ = state.terminals.terminate_session_tree(&terminal_id).await;
        let _ = state.terminals.delete_session(&terminal_id).await;
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskTestRunUpdated {
                task_id: task_id.to_string(),
                run: None,
            },
        );
        true
    }

    pub async fn stop_all(&self, terminals: &TerminalManager) {
        let terminal_ids: Vec<String> = {
            let Ok(mut map) = self.runs.lock() else {
                return;
            };
            map.drain()
                .map(|(_, entry)| entry.run.terminal_id)
                .collect()
        };
        join_all(terminal_ids.into_iter().map(|tid| async move {
            let _ = terminals.terminate_session_tree(&tid).await;
            let _ = terminals.delete_session(&tid).await;
        }))
        .await;
    }
}

/// why: the run happens on a worker, and a terminal that follows it keeps the hub's test run,
/// its exit code and its stop button as they are.
struct RemoteRun {
    task_id: String,
    run_id: String,
    dir: PathBuf,
    job: remote_exec::Job,
}

impl RemoteRun {
    async fn prepare(
        state: &AppState,
        task: &OrchTask,
        base_dir: &Path,
        cwd_rel: Option<&str>,
        command: &str,
        run_id: &str,
    ) -> Result<Self, String> {
        let head = remote_exec::snapshot_head(base_dir).await?;
        let enter = cwd_rel
            .map(|cwd| format!("cd {} || exit 1\n", sh_quote(cwd)))
            .unwrap_or_default();
        let script = format!(
            "export ROGER_TEST_RUN_TASK_ID={}\nexport ROGER_TEST_RUN_ID={}\n{enter}{command}",
            sh_quote(&task.id),
            sh_quote(run_id),
        );
        let dir = std::env::temp_dir().join(format!("roger-remote-{run_id}"));
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        Ok(Self {
            task_id: task.id.clone(),
            run_id: run_id.to_string(),
            job: remote_exec::Job::new(state, task, base_dir, head, script, REMOTE_RUN_TIMEOUT),
            dir,
        })
    }

    fn follow_script(&self) -> String {
        let dir = sh_quote(&self.dir.to_string_lossy());
        format!(
            "d={dir}; echo 'This hub runs no project work: running on a worker.'; \
            until [ -f \"$d/code\" ]; do \
            if [ -f \"$d/waiting\" ] && [ -z \"$said\" ]; then cat \"$d/waiting\"; said=1; fi; \
            sleep 0.2; done; \
            cat \"$d/output\"; code=$(cat \"$d/code\"); rm -rf \"$d\"; exit \"$code\""
        )
    }

    fn write(&self, name: &str, content: &str) {
        let partial = self.dir.join(format!("{name}.partial"));
        if let Err(e) = std::fs::write(&partial, content)
            .and_then(|()| std::fs::rename(&partial, self.dir.join(name)))
        {
            eprintln!("[test_runner] could not record the run of {}: {e}", self.task_id);
        }
    }

    async fn run(self, runner: TaskTestRunner, state: AppState) {
        let mut note = |waiting: Option<String>| {
            if let Some(waiting) = waiting {
                self.write("waiting", &format!("{waiting}\n"));
            }
        };
        let work = remote_exec::run(&state, &self.job, &mut note, "Waiting for a worker to test");
        tokio::pin!(work);
        let status = loop {
            tokio::select! {
                status = &mut work => break status,
                () = tokio::time::sleep(std::time::Duration::from_millis(500)) => {
                    if runner.get_run(&self.task_id).is_none_or(|run| run.id != self.run_id) {
                        let _ = std::fs::remove_dir_all(&self.dir);
                        return;
                    }
                }
            }
        };
        let (output, code) = match status {
            Ok(status) if status.state == WorkerExecState::TimedOut => (
                format!("{}\n[the test run timed out]", status.output),
                1,
            ),
            Ok(status) => (status.output, status.exit_code.unwrap_or(1)),
            Err(e) => (format!("Could not run on a worker: {e}"), 1),
        };
        self.write("output", &output);
        self.write("code", &code.to_string());
    }
}

fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn select_run_target(
    resolved_targets: &[ResolvedRunTarget],
    req: &StartTaskTestRunReq,
) -> Result<ResolvedRunTarget, (StatusCode, String)> {
    let req_target_id = req
        .target_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let req_command = req
        .command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let req_label = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let req_cwd_rel = req
        .cwd_rel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let req_url = req
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"));

    if let Some(tid) = req_target_id {
        if let Some(base) = resolved_targets.iter().find(|t| t.id == tid) {
            return Ok(ResolvedRunTarget {
                id: base.id.clone(),
                label: req_label
                    .map(str::to_string)
                    .unwrap_or_else(|| base.label.clone()),
                command: req_command
                    .map(str::to_string)
                    .unwrap_or_else(|| base.command.clone()),
                cwd_rel: req_cwd_rel
                    .map(str::to_string)
                    .or_else(|| base.cwd_rel.clone()),
                url: req_url.map(str::to_string).or_else(|| base.url.clone()),
                source: req.source.unwrap_or(base.source),
                trusted: base.trusted,
            });
        }
    }

    if let Some(cmd) = req_command {
        let label = req_label
            .map(str::to_string)
            .unwrap_or_else(|| cmd.chars().take(48).collect());
        return Ok(ResolvedRunTarget {
            id: req_target_id
                .map(str::to_string)
                .unwrap_or_else(|| format!("custom_{}", Uuid::new_v4().simple())),
            label,
            command: cmd.to_string(),
            cwd_rel: req_cwd_rel.map(str::to_string),
            url: req_url.map(str::to_string),
            source: req.source.unwrap_or(RunTargetSource::Project),
            trusted: false,
        });
    }

    resolved_targets.first().cloned().ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "No run command found or provided for this task".to_string(),
        )
    })
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, reason = "test helpers")]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams};
    use crate::db::Database;
    use crate::models::CreateProjectReq;
    use crate::runtime::agent_registry::AgentRegistry;
    use std::time::Duration;

    fn make_test_state(prefix: &str) -> (AppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-test-runner-{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        (state, dir)
    }

    fn process_alive(pid: u32) -> bool {
        let output = std::process::Command::new("ps")
            .args(["-o", "state=", "-p", &pid.to_string()])
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                !s.is_empty() && !s.starts_with('Z')
            }
            _ => false,
        }
    }

    #[test]
    fn ansi_stripping_and_localhost_url_detection() {
        assert_eq!(
            detect_localhost_url("  \x1b[32m➜\x1b[0m  Local:   \x1b[36mhttp://localhost:5173/\x1b[0m\r\n")
                .as_deref(),
            Some("http://localhost:5173/")
        );
        assert_eq!(
            detect_localhost_url("listening on http://0.0.0.0:3000 (dev)").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(
            detect_localhost_url("ready at https://127.0.0.1:8443/app?v=1").as_deref(),
            Some("https://127.0.0.1:8443/app?v=1")
        );
        assert_eq!(
            detect_localhost_url("ignoring https://example.com:443"),
            None
        );
        assert_eq!(detect_localhost_url("no url here"), None);
    }

    #[test]
    fn cwd_rel_rejects_traversal_and_symlink_escape() {
        let root = std::env::temp_dir().join(format!("roger-cwd-test-{}", Uuid::new_v4()));
        let workspace = root.join("workspace");
        let outside = root.join("outside");
        std::fs::create_dir_all(workspace.join("apps/web")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let (ok_path, norm) = resolve_safe_subdir(&workspace, Some("apps/web")).unwrap();
        assert_eq!(ok_path, std::fs::canonicalize(workspace.join("apps/web")).unwrap());
        assert_eq!(norm.as_deref(), Some("apps/web"));

        assert!(resolve_safe_subdir(&workspace, Some("../outside")).is_err());
        assert!(resolve_safe_subdir(&workspace, Some("/etc")).is_err());
        assert!(resolve_safe_subdir(&workspace, Some("apps/../../outside")).is_err());

        std::os::unix::fs::symlink(&outside, workspace.join("escape")).unwrap();
        assert!(resolve_safe_subdir(&workspace, Some("escape")).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn stop_task_run_terminates_descendant_process_tree() {
        let (state, dir) = make_test_state("tree");
        let proj = state
            .db
            .create_project(CreateProjectReq {
                name: "demo".into(),
                description: String::new(),
                path: Some(dir.to_string_lossy().to_string()),
                github: None,
                color: String::new(),
                default_use_worktree: Some(false),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
                ..Default::default()
            })
            .unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Test runner tree".into(),
                goal: "Spawn child".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let pid_file = dir.join("child.pid");
        let cmd = format!(
            "sleep 60 & echo $! > '{}' && echo READY && wait",
            pid_file.display()
        );
        let resp = state
            .test_runner
            .start_run(
                &state,
                &task,
                StartTaskTestRunReq {
                    command: Some(cmd),
                    label: Some("Tree test".into()),
                    ..Default::default()
                },
            )
            .await
            .expect("start_run");

        let mut child_pid = None;
        for _ in 0..100 {
            if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                if let Ok(parsed) = raw.trim().parse::<u32>() {
                    child_pid = Some(parsed);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let child_pid = child_pid.expect("child pid should be written");
        assert!(process_alive(child_pid), "child sleep should be running");

        let stopped = state
            .test_runner
            .stop_task_run(&state, &task.id, Some(&resp.run.id))
            .await;
        assert!(stopped);
        assert!(state.test_runner.get_run(&task.id).is_none());

        let mut dead = false;
        for _ in 0..40 {
            if !process_alive(child_pid) {
                dead = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(dead, "child process {child_pid} should be dead after stop_task_run");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_worktree_does_not_fall_back_to_project_path() {
        let (state, dir) = make_test_state("missing-wt");
        let proj = state
            .db
            .create_project(CreateProjectReq {
                name: "demo".into(),
                description: String::new(),
                path: Some(dir.to_string_lossy().to_string()),
                github: None,
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
                ..Default::default()
            })
            .unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Missing worktree".into(),
                goal: "Check base dir".into(),
                project_id: Some(proj.id.clone()),
                worktree_path: Some(dir.join("gone-worktree").to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(resolve_task_base_dir(&state, &task).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_hub_with_no_project_work_runs_tests_on_a_worker() {
        use crate::coordination::orchestrator::lifecycle_tests::fixture;
        use crate::coordination::orchestrator::merge_gate_tests::{
            pair, run_no_project_work, FakeWorker,
        };

        let f = fixture().await;
        let (worker, url) = FakeWorker::start(&f).await;
        pair(&f.state, &url);
        run_no_project_work(&f.state);
        let (task, _dir) = f.thread("tested remotely", None).await;
        let runner = TaskTestRunner::default();
        let request = |command: &str, url: Option<&str>| StartTaskTestRunReq {
            command: Some(command.to_string()),
            url: url.map(str::to_string),
            ..Default::default()
        };

        let refused = runner
            .start_run(&f.state, &task, request("serve", Some("http://localhost:3000")))
            .await;
        assert!(refused.is_err_and(|(_, e)| e.contains("runs no project work")));

        runner
            .start_run(&f.state, &task, request("exit 4", None))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(30), async {
            while runner.get_run(&task.id).is_some_and(|run| run.status != "exited") {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the run should end");
        assert_eq!(runner.get_run(&task.id).unwrap().exit_code, Some(4));
        assert_eq!(worker.exec_count(), 1);
    }
}
