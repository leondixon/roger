use super::loop_runner::{
    shell_command, spawn_pipe_collector, terminate_verify_child, truncate_output_tail,
    BoundedOutputBuffer,
};
use super::main_health;
use super::merging::{
    prepare_merge_worktree, resolve_task_auto_push_on_merge, resolve_task_merge_base,
    resolve_task_primary_repo_dir, UNCOMMITTED_CHECK_FILES_MESSAGE,
};
use super::nodes::cleanup_remote_merge_worktree;
use super::remote_exec;
use super::runner::spawn_task_turn;
use super::settle::settle_finished_task;
use super::store::{self, CreateOrchArtifactParams, UpdateOrchArtifactParams, UpdateOrchTaskParams};
use super::test_runner::strip_ansi_sequences;
use super::types::{MergeCheck, MergeCheckState, OrchEvent, OrchTask, OrchTaskStatus};
use crate::runtime::build_slots::{PRIORITY_ENV, PRIORITY_HIGH};
use crate::runtime::process_tree::ProcessSnapshot;
use crate::state::AppState;
use crate::worker::protocol::{WorkerExecState, WorkerExecStatus};
use crate::workspace::affected_tests::{
    parse_rules, AffectedCrates, CrateGraph, GateRules, MERGE_GATE_PATH,
};
use crate::workspace::cargo_seed;
use crate::workspace::gate_baseline::{self, Baseline};
use crate::workspace::gate_receipts::{ReceiptState, TestedMerge};
use crate::workspace::git_diff::{self, MergeBlockerCode, MergeBlockerInfo, MergeStrategy};
use crate::workspace::test_plan::{
    failed_tests, is_waiting_for_slot, junit_config, nextest_command, nextest_compile_command,
    nextest_filter_command, parse_crates, prepare_steps, sh_quote, METADATA_COMMAND,
    NEXTEST_BUILD_FAILED, NEXTEST_TESTS_FAILED,
};
use roger_protocol::{MissingTool, ToolId};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use uuid::Uuid;

pub(super) const MAX_GATE_ROUNDS: u32 = 3;
pub(super) const MAX_FIX_ATTEMPTS: u32 = 2;

const MAX_FAILED_TESTS: usize = 20;
const MAX_TAIL_BYTES: usize = 4096;
const MAX_REPORT_BYTES: usize = 500_000;
const TICK: Duration = Duration::from_millis(500);
const METADATA_TIMEOUT: Duration = Duration::from_secs(60);
const REPORT_SOURCE: &str = "merge_gate";

const WAITING: &str = "Waiting for a worker to test";

const COMMAND_NOT_FOUND: i32 = 127;

pub(super) enum Gate {
    Clear,
    Stopped,
    Conflict(MergeBlockerInfo),
    Refused(String),
    Held(MergeBlockerInfo),
}

enum Run {
    Finished { code: Option<i32>, output: String },
    TimedOut(String),
    NotStarted(String),
    Stopped,
}

enum Verdict {
    Passed,
    PassedWithBaseline { baseline_failures: Vec<String> },
    Failed {
        tests: Vec<String>,
        baseline_failures: Vec<String>,
        output: String,
    },
    Unavailable { reason: String, output: String },
    MissingTool { tool: ToolId, output: String },
    Stopped,
    Overridden,
}

enum Coverage {
    Covered,
    Partial {
        retest_crates: BTreeSet<String>,
        previous_crates: Vec<String>,
        previous_baseline_failures: Vec<String>,
    },
    Uncovered,
}

struct Place {
    repo_dir: PathBuf,
    branch: String,
    base_branch: String,
}

impl Place {
    async fn of(state: &AppState, task: &OrchTask) -> Option<Self> {
        let repo_dir = resolve_task_primary_repo_dir(state, task)?;
        let branch = task.branch.as_deref().map(str::trim)?;
        if branch.is_empty() {
            return None;
        }
        let base_branch = resolve_task_merge_base(state, task, &repo_dir).await;
        Some(Self {
            branch: branch.to_string(),
            base_branch,
            repo_dir,
        })
    }

    async fn base_ref(&self, state: &AppState, task: &OrchTask, fetch: bool) -> String {
        let syncs = resolve_task_auto_push_on_merge(state, task);
        git_diff::resolve_merge_base_ref(&self.repo_dir, &self.base_branch, syncs, fetch).await
    }
}

struct Checkout {
    repo_dir: PathBuf,
    path: PathBuf,
    is_threads_own: bool,
}

impl Checkout {
    async fn open(state: &AppState, task: &OrchTask, place: &Place) -> Result<Self, String> {
        let recorded = task.worktree_path.as_deref().map(str::trim).unwrap_or("");
        let path =
            prepare_merge_worktree(state, task, &place.repo_dir, recorded, &place.branch).await?;
        if !path.as_os_str().is_empty() {
            return Ok(Self {
                repo_dir: place.repo_dir.clone(),
                path,
                is_threads_own: true,
            });
        }
        // why: worktree cleanup only recognises temporary checkouts by this name.
        let path = state
            .db
            .worktrees_dir
            .join(format!("remote-merge-{}", task.id));
        cleanup_remote_merge_worktree(&place.repo_dir, &state.db.worktrees_dir, &path).await;
        git_diff::add_detached_worktree(&place.repo_dir, &path, &place.branch).await?;
        Ok(Self {
            repo_dir: place.repo_dir.clone(),
            path,
            is_threads_own: false,
        })
    }

    async fn close(self, state: &AppState) {
        if !self.is_threads_own {
            cleanup_remote_merge_worktree(&self.repo_dir, &state.db.worktrees_dir, &self.path)
                .await;
        }
    }
}

async fn is_place_gated(state: &AppState, task: &OrchTask, place: &Place) -> bool {
    let base_ref = place.base_ref(state, task, false).await;
    if git_diff::resolve_commit(&place.repo_dir, &base_ref)
        .await
        .is_err()
    {
        return false;
    }
    !matches!(
        git_diff::read_file_at(&place.repo_dir, &base_ref, MERGE_GATE_PATH).await,
        Ok(None)
    )
}

pub(super) async fn is_gated(state: &AppState, task: &OrchTask) -> bool {
    match Place::of(state, task).await {
        Some(place) => is_place_gated(state, task, &place).await,
        None => false,
    }
}

async fn read_rules(repo_dir: &Path, base_ref: &str) -> Result<GateRules, String> {
    let text = git_diff::read_file_at(repo_dir, base_ref, MERGE_GATE_PATH)
        .await?
        .ok_or_else(|| format!("{MERGE_GATE_PATH} is not on {base_ref}"))?;
    parse_rules(&text)
}

async fn read_crates(dir: &Path, tag: &str) -> Result<CrateGraph, String> {
    let out = tokio::time::timeout(
        METADATA_TIMEOUT,
        shell_command(METADATA_COMMAND, dir, tag).output(),
    )
    .await
    .map_err(|_| "cargo metadata took too long".to_string())?
    .map_err(|e| format!("could not run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(metadata_failure(&String::from_utf8_lossy(&out.stderr)));
    }
    parse_crates(&String::from_utf8_lossy(&out.stdout))
}

fn metadata_failure(output: &str) -> String {
    format!("cargo metadata failed: {}", output.trim())
}

fn crates_from(status: &WorkerExecStatus) -> Result<CrateGraph, String> {
    if status.state == WorkerExecState::TimedOut {
        return Err("cargo metadata took too long".to_string());
    }
    if status.exit_code != Some(0) {
        return Err(metadata_failure(&status.output));
    }
    parse_crates(&status.stdout)
}

/// why: only asked outside the repository lock, since a worker may take any length of time.
async fn read_crates_on_worker(
    state: &AppState,
    task: &OrchTask,
    dir: &Path,
) -> Result<CrateGraph, String> {
    let head = git_diff::resolve_commit(dir, "HEAD").await?;
    let job = remote_exec::Job::new(
        state,
        task,
        dir,
        head,
        METADATA_COMMAND.to_string(),
        METADATA_TIMEOUT,
    );
    let mut note = |waiting: Option<String>| {
        state
            .orchestrator
            .set_merge_run_waiting(&task.id, waiting.is_some());
        if let Ok(Some(mut current)) = store::get_task(&state.db, &task.id) {
            if current.current_activity != waiting {
                current.current_activity = waiting.clone();
                let patch = UpdateOrchTaskParams {
                    current_activity: Some(waiting),
                    ..Default::default()
                };
                if let Ok(Some(task)) = store::update_task(&state.db, &task.id, patch) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task });
                }
            }
        }
    };
    let run = remote_exec::run(state, &job, &mut note, WAITING);
    tokio::pin!(run);
    loop {
        tokio::select! {
            status = &mut run => return crates_from(&status?),
            () = tokio::time::sleep(TICK) => {
                if !is_wanted(state, &task.id).await {
                    return Err("The merge is no longer wanted".to_string());
                }
            }
        }
    }
}

async fn is_worktree_clean(task: &OrchTask) -> bool {
    match task.worktree_path.as_deref().map(str::trim) {
        Some(path) if !path.is_empty() && Path::new(path).is_dir() => {
            matches!(
                git_diff::worktree_has_uncommitted_files(Path::new(path)).await,
                Ok(false)
            )
        }
        _ => true,
    }
}

async fn check_coverage(
    state: &AppState,
    task: &OrchTask,
    place: &Place,
    head: &str,
    under_lock: bool,
) -> Coverage {
    let Some(check) = task.merge_check.as_ref().filter(|c| c.head_sha == head) else {
        return Coverage::Uncovered;
    };
    match check.state {
        MergeCheckState::Overridden => return Coverage::Covered,
        MergeCheckState::Passed => {}
        _ => return Coverage::Uncovered,
    }
    let base_ref = place.base_ref(state, task, true).await;
    let Ok(base) = git_diff::resolve_commit(&place.repo_dir, &base_ref).await else {
        return Coverage::Uncovered;
    };
    if base == check.base_sha || check.crates.is_empty() {
        return Coverage::Covered;
    }
    let is_remote = remote_exec::hub_runs_no_project_work(state);
    if is_remote && under_lock {
        return Coverage::Uncovered;
    }
    let moved = async {
        let files =
            git_diff::files_changed_since_fork(&place.repo_dir, &check.base_sha, &base).await?;
        let rules = read_rules(&place.repo_dir, &base_ref).await?;
        let dir = task
            .worktree_path
            .as_deref()
            .map(Path::new)
            .filter(|dir| dir.is_dir())
            .unwrap_or(&place.repo_dir);
        let graph = if is_remote {
            read_crates_on_worker(state, task, dir).await?
        } else {
            read_crates(dir, &run_tag(&task.id)).await?
        };
        graph.affected(&files, &rules)
    };
    match moved.await {
        Ok(moved) => {
            let moved_set: BTreeSet<String> = moved.into_iter().collect();
            let overlap: BTreeSet<String> = check
                .crates
                .iter()
                .filter(|name| moved_set.contains(*name))
                .cloned()
                .collect();
            if overlap.is_empty() {
                if is_remote {
                    // why: the check under the lock cannot ask a worker, so it has to find this base.
                    let check = MergeCheck {
                        base_sha: base,
                        ..check.clone()
                    };
                    save(state, &task.id, &check, None);
                }
                Coverage::Covered
            } else if !under_lock && overlap.len() < check.crates.len() {
                Coverage::Partial {
                    retest_crates: overlap,
                    previous_crates: check.crates.clone(),
                    previous_baseline_failures: check.baseline_failures.clone(),
                }
            } else {
                Coverage::Uncovered
            }
        }
        Err(e) => {
            eprintln!("[merge_gate] {} is tested again: {e}", task.id);
            Coverage::Uncovered
        }
    }
}

/// why: read again under the repository lock, since either branch may have moved during the tests.
pub(super) async fn still_clear(state: &AppState, task: &OrchTask) -> bool {
    let Some(place) = Place::of(state, task).await else {
        return true;
    };
    if !is_place_gated(state, task, &place).await {
        return true;
    }
    let Ok(head) = git_diff::resolve_commit(&place.repo_dir, &place.branch).await else {
        return true;
    };
    is_worktree_clean(task).await
        && matches!(
            check_coverage(state, task, &place, &head, true).await,
            Coverage::Covered
        )
}

pub(super) async fn tested_merge(state: &AppState, task: &OrchTask) -> Option<TestedMerge> {
    let check = task.merge_check.as_ref()?;
    let receipt = match check.state {
        MergeCheckState::Passed => ReceiptState::Passed,
        MergeCheckState::Overridden => ReceiptState::Overridden,
        MergeCheckState::Running
        | MergeCheckState::Failed
        | MergeCheckState::Unavailable
        | MergeCheckState::Unknown => return None,
    };
    let place = Place::of(state, task).await?;
    let head = git_diff::resolve_commit(&place.repo_dir, &place.branch)
        .await
        .ok()?;
    (head == check.head_sha).then(|| TestedMerge {
        state: receipt,
        crates: check.crates.clone(),
    })
}

fn is_overridden(state: &AppState, task_id: &str, head_sha: &str) -> bool {
    store::get_task(&state.db, task_id)
        .ok()
        .flatten()
        .and_then(|task| task.merge_check)
        .is_some_and(|c| c.state == MergeCheckState::Overridden && c.head_sha == head_sha)
}

fn run_tag(task_id: &str) -> String {
    format!("{task_id}:merge-gate")
}

async fn is_wanted(state: &AppState, task_id: &str) -> bool {
    let queued = store::get_task(&state.db, task_id)
        .ok()
        .flatten()
        .is_some_and(|task| task.merge_queued);
    queued && !state.orchestrator.is_task_active(task_id).await
}

fn save(state: &AppState, task_id: &str, check: &MergeCheck, activity: Option<String>) {
    let patch = UpdateOrchTaskParams {
        merge_check: Some(Some(check.clone())),
        current_activity: Some(activity),
        ..Default::default()
    };
    match store::update_task(&state.db, task_id, patch) {
        Ok(Some(task)) => state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task }),
        Ok(None) => {}
        Err(e) => eprintln!("[merge_gate] could not store the check of {task_id}: {e}"),
    }
}

fn forget_stopped_check(state: &AppState, task_id: &str, started_at: &str) {
    let Ok(Some(task)) = store::get_task(&state.db, task_id) else {
        return;
    };
    let is_ours = task
        .merge_check
        .as_ref()
        .is_some_and(|c| c.state == MergeCheckState::Running && c.started_at == started_at);
    if !is_ours {
        return;
    }
    let patch = UpdateOrchTaskParams {
        merge_check: Some(None),
        ..Default::default()
    };
    if let Ok(Some(task)) = store::update_task(&state.db, task_id, patch) {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
}

fn activity(check: &MergeCheck, base_branch: &str) -> String {
    if let Some(waiting) = &check.reason {
        return waiting.clone();
    }
    match check.crates.len() {
        0 => format!("Preparing tests before merging into {base_branch}"),
        1 => format!("Testing 1 crate before merging into {base_branch}"),
        n => format!("Testing {n} crates before merging into {base_branch}"),
    }
}

struct Session<'a> {
    state: &'a AppState,
    task: &'a OrchTask,
    repo_dir: &'a Path,
    base_branch: &'a str,
    high_priority: bool,
    check: MergeCheck,
    budget: Duration,
    budget_minutes: u64,
    ran_on: Option<remote_exec::RanOn>,
}

impl Session<'_> {
    fn save(&self) {
        let activity = (self.check.state == MergeCheckState::Running)
            .then(|| activity(&self.check, self.base_branch));
        save(self.state, &self.task.id, &self.check, activity);
    }

    fn note_waiting(&mut self, waiting: bool) {
        if waiting != self.check.reason.is_some() {
            self.check.reason = waiting.then(|| "Waiting for a build slot to run tests".to_string());
            self.save();
        }
    }

    async fn run_on_worker(
        &mut self,
        script: String,
        dir: &Path,
        timeout: Duration,
        collect: &[&str],
    ) -> Result<WorkerExecStatus, Verdict> {
        let head = git_diff::resolve_commit(dir, "HEAD")
            .await
            .map_err(unavailable)?;
        self.run_on_worker_at_head(script, dir, head, timeout, collect)
            .await
    }

    async fn run_on_worker_at_head(
        &mut self,
        script: String,
        dir: &Path,
        head: String,
        timeout: Duration,
        collect: &[&str],
    ) -> Result<WorkerExecStatus, Verdict> {
        let state = self.state;
        let task = self.task;
        let mut job = remote_exec::Job::new(state, task, dir, head, script, timeout);
        job.base_sha = Some(self.check.base_sha.clone());
        job.collect = collect.iter().map(|name| name.to_string()).collect();
        let checked_head = self.check.head_sha.clone();
        let base_branch = self.base_branch;
        let check = &mut self.check;
        let mut note = |waiting: Option<String>| {
            state
                .orchestrator
                .set_merge_run_waiting(&task.id, waiting.is_some());
            if check.reason != waiting && !is_overridden(state, &task.id, &check.head_sha) {
                check.reason = waiting;
                save(state, &task.id, check, Some(activity(check, base_branch)));
            }
        };
        let run = remote_exec::run_somewhere(state, &job, &mut note, WAITING);
        tokio::pin!(run);
        loop {
            tokio::select! {
                done = &mut run => {
                    let (status, ran_on) = done.map_err(unavailable)?;
                    self.ran_on = Some(ran_on);
                    return Ok(status);
                }
                () = tokio::time::sleep(TICK) => {
                    if is_overridden(state, &task.id, &checked_head) {
                        return Err(Verdict::Overridden);
                    }
                    if !is_wanted(state, &task.id).await {
                        return Err(Verdict::Stopped);
                    }
                }
            }
        }
    }

    async fn load_graph(&mut self, dir: &Path) -> Result<CrateGraph, Verdict> {
        if remote_exec::hub_runs_no_project_work(self.state) {
            let script = METADATA_COMMAND.to_string();
            let status = self
                .run_on_worker(script, dir, METADATA_TIMEOUT, &[])
                .await?;
            if status.exit_code == Some(COMMAND_NOT_FOUND) {
                return Err(Verdict::MissingTool {
                    tool: ToolId::Rust,
                    output: strip_ansi_sequences(&status.output),
                });
            }
            crates_from(&status).map_err(unavailable)
        } else {
            let graph = read_crates(dir, &run_tag(&self.task.id)).await;
            if graph.is_err() {
                if let Run::Finished {
                    code: Some(COMMAND_NOT_FOUND),
                    output,
                } = self.run("cargo --version", dir).await
                {
                    return Err(Verdict::MissingTool {
                        tool: ToolId::Rust,
                        output,
                    });
                }
            }
            graph.map_err(unavailable)
        }
    }

    async fn select_crates(
        &mut self,
        dir: &Path,
        changed: &[String],
        rules: &GateRules,
    ) -> Result<(CrateGraph, AffectedCrates), Verdict> {
        let graph = self.load_graph(dir).await?;
        let affected = graph.affected_split(changed, rules).map_err(unavailable)?;
        Ok((graph, affected))
    }

    /// why: one run, so the tests find what the prepare steps built.
    async fn run_tests_on_worker(
        &mut self,
        rules: &GateRules,
        dir: &Path,
        affected: &AffectedCrates,
    ) -> Verdict {
        let all_crates: Vec<String> = affected
            .test
            .iter()
            .chain(&affected.compile)
            .cloned()
            .collect();
        let steps = prepare_steps(rules, &all_crates);
        let mut script = String::new();
        if self.high_priority {
            script.push_str(&format!("export {PRIORITY_ENV}={PRIORITY_HIGH}\n"));
        }
        script.push_str(
            "unset GIT_EDITOR\n\
            echo nextest > \"$ROGER_EXEC_SCRATCH/step\"\n\
            cargo nextest --version || exit $?\n",
        );
        for (index, step) in steps.iter().enumerate() {
            script.push_str(&format!(
                "echo {index} > \"$ROGER_EXEC_SCRATCH/step\"\n(\n{step}\n) || exit $?\n"
            ));
        }
        if !affected.compile.is_empty() {
            script.push_str(&format!(
                "echo compile > \"$ROGER_EXEC_SCRATCH/step\"\n{} || exit $?\n",
                nextest_compile_command(&affected.compile)
            ));
        }
        if !affected.test.is_empty() {
            script.push_str(&format!(
                "echo tests > \"$ROGER_EXEC_SCRATCH/step\"\n\
                printf '[profile.default.junit]\\npath = \"%s/report.xml\"\\n' \"$ROGER_EXEC_SCRATCH\" > \"$ROGER_EXEC_SCRATCH/nextest.toml\"\n\
                {} --tool-config-file \"roger:$ROGER_EXEC_SCRATCH/nextest.toml\"\n",
                nextest_command(&affected.test)
            ));
        }
        let timeout = self.budget;
        let status = match self
            .run_on_worker(script, dir, timeout, &["step", "report.xml"])
            .await
        {
            Ok(status) => status,
            Err(verdict) => return verdict,
        };
        let report = status.files.get("report.xml");
        if let Some(report) = report {
            self.publish_report(report);
        }
        let output = strip_ansi_sequences(&status.output);
        if status.state == WorkerExecState::TimedOut {
            return self.unfinished(Run::TimedOut(output), "cargo nextest");
        }
        let code = status.exit_code;
        let step = status.files.get("step").map_or("", |step| step.trim());
        match (step, code) {
            (_, Some(0)) => Verdict::Passed,
            ("nextest", code) => self.no_nextest(code, output),
            ("compile", Some(NEXTEST_TESTS_FAILED | NEXTEST_BUILD_FAILED)) => Verdict::Failed {
                tests: Vec::new(),
                baseline_failures: Vec::new(),
                output,
            },
            ("tests", Some(NEXTEST_TESTS_FAILED | NEXTEST_BUILD_FAILED)) => Verdict::Failed {
                tests: report.map(|xml| failed_tests(xml)).unwrap_or_default(),
                baseline_failures: Vec::new(),
                output,
            },
            (step, code) => {
                let prepare = step
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| steps.get(index));
                match (prepare, code) {
                    (Some(_), Some(code)) if !matches!(code, 126 | 127) => Verdict::Failed {
                        tests: Vec::new(),
                        baseline_failures: Vec::new(),
                        output,
                    },
                    (Some(run), code) => {
                        self.unfinished(Run::Finished { code, output }, &format!("`{run}`"))
                    }
                    (None, code) => {
                        self.unfinished(Run::Finished { code, output }, "cargo nextest")
                    }
                }
            }
        }
    }

    async fn run(&mut self, script: &str, dir: &Path) -> Run {
        let tag = run_tag(&self.task.id);
        let mut command = shell_command(script, dir, &tag);
        // why: agents set GIT_EDITOR=false, which fails tests that let git open an editor.
        command.env_remove("GIT_EDITOR");
        // why: an inherited target dir skips the seeded worktree target and collides across runs.
        command.env_remove("CARGO_TARGET_DIR");
        command.env_remove("CARGO_BUILD_TARGET_DIR");
        if self.high_priority {
            command.env(PRIORITY_ENV, PRIORITY_HIGH);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return Run::NotStarted(format!("Could not start a shell: {e}")),
        };
        let buffer = Arc::new(StdMutex::new(BoundedOutputBuffer::new()));
        let pipes: Vec<_> = [
            child
                .stdout
                .take()
                .map(|pipe| spawn_pipe_collector(pipe, buffer.clone())),
            child
                .stderr
                .take()
                .map(|pipe| spawn_pipe_collector(pipe, buffer.clone())),
        ]
        .into_iter()
        .flatten()
        .collect();
        let output = || {
            let text = buffer
                .lock()
                .map(|b| b.to_string_lossy())
                .unwrap_or_default();
            strip_ansi_sequences(&text)
        };

        let status = loop {
            if let Ok(status) = tokio::time::timeout(TICK, child.wait()).await {
                break status;
            }
            if !is_wanted(self.state, &self.task.id).await {
                terminate_verify_child(&mut child, &tag).await;
                return Run::Stopped;
            }
            let waiting = is_waiting_for_slot(&output());
            self.note_waiting(waiting);
            if waiting {
                continue;
            }
            self.budget = self.budget.saturating_sub(TICK);
            if self.budget.is_zero() {
                terminate_verify_child(&mut child, &tag).await;
                return Run::TimedOut(output());
            }
        };
        self.note_waiting(false);
        for pipe in pipes {
            let _ = tokio::time::timeout(Duration::from_secs(2), pipe).await;
        }
        match status {
            Ok(status) => Run::Finished {
                code: status.code(),
                output: output(),
            },
            Err(e) => Run::NotStarted(format!("Could not wait for the tests: {e}")),
        }
    }

    fn no_nextest(&self, code: Option<i32>, output: String) -> Verdict {
        if code == Some(COMMAND_NOT_FOUND) {
            return Verdict::MissingTool {
                tool: ToolId::Rust,
                output,
            };
        }
        if output.contains("no such command") {
            return Verdict::MissingTool {
                tool: ToolId::CargoNextest,
                output,
            };
        }
        self.unfinished(Run::Finished { code, output }, "`cargo nextest --version`")
    }

    fn unfinished(&self, run: Run, what: &str) -> Verdict {
        match run {
            Run::Stopped => Verdict::Stopped,
            Run::NotStarted(reason) => Verdict::Unavailable {
                reason,
                output: String::new(),
            },
            Run::TimedOut(output) => Verdict::Unavailable {
                reason: format!(
                    "The tests did not finish within {} minutes.",
                    self.budget_minutes
                ),
                output,
            },
            Run::Finished { code, output } => Verdict::Unavailable {
                reason: match code {
                    Some(code) => format!("{what} stopped with exit code {code}."),
                    None => format!("{what} was killed."),
                },
                output,
            },
        }
    }

    async fn run_tests(
        &mut self,
        rules: &GateRules,
        dir: &Path,
        affected: &AffectedCrates,
    ) -> Verdict {
        if remote_exec::hub_runs_no_project_work(self.state) {
            return self.run_tests_on_worker(rules, dir, affected).await;
        }
        match self.run("cargo nextest --version", dir).await {
            Run::Finished { code: Some(0), .. } => {}
            Run::Finished { code, output } => return self.no_nextest(code, output),
            other => return self.unfinished(other, "cargo nextest"),
        }
        let all_crates: Vec<String> = affected
            .test
            .iter()
            .chain(&affected.compile)
            .cloned()
            .collect();
        for step in prepare_steps(rules, &all_crates) {
            match self.run(step, dir).await {
                Run::Finished { code: Some(0), .. } => {}
                Run::Finished {
                    code: Some(code),
                    output,
                } if !matches!(code, 126 | 127) => {
                    return Verdict::Failed {
                        tests: Vec::new(),
                        baseline_failures: Vec::new(),
                        output,
                    }
                }
                other => return self.unfinished(other, &format!("`{step}`")),
            }
        }
        if !affected.compile.is_empty() {
            let compile_cmd = nextest_compile_command(&affected.compile);
            match self.run(&compile_cmd, dir).await {
                Run::Finished { code: Some(0), .. } => {}
                Run::Finished {
                    code: Some(NEXTEST_TESTS_FAILED | NEXTEST_BUILD_FAILED),
                    output,
                } => {
                    return Verdict::Failed {
                        tests: Vec::new(),
                        baseline_failures: Vec::new(),
                        output,
                    }
                }
                other => return self.unfinished(other, "cargo nextest"),
            }
        }
        if affected.test.is_empty() {
            return Verdict::Passed;
        }

        let scratch = std::env::temp_dir().join(format!("roger-merge-gate-{}", Uuid::new_v4()));
        let report = scratch.join("report.xml");
        let config = scratch.join("nextest.toml");
        let written = std::fs::create_dir_all(&scratch).and_then(|()| {
            std::fs::write(&config, junit_config(&report.to_string_lossy()))
        });
        if let Err(e) = written {
            return Verdict::Unavailable {
                reason: format!("Could not write to {}: {e}", scratch.display()),
                output: String::new(),
            };
        }
        let script = format!(
            "{} --tool-config-file {}",
            nextest_command(&affected.test),
            sh_quote(&format!("roger:{}", config.display())),
        );
        let run = self.run(&script, dir).await;
        let report = std::fs::read_to_string(&report).ok();
        let _ = std::fs::remove_dir_all(&scratch);
        if let Some(report) = &report {
            self.publish_report(report);
        }
        match run {
            Run::Finished { code: Some(0), .. } => Verdict::Passed,
            Run::Finished {
                code: Some(NEXTEST_TESTS_FAILED | NEXTEST_BUILD_FAILED),
                output,
            } => Verdict::Failed {
                tests: report.as_deref().map(failed_tests).unwrap_or_default(),
                baseline_failures: Vec::new(),
                output,
            },
            other => self.unfinished(other, "cargo nextest"),
        }
    }

    async fn load_baseline(&self, graph: &CrateGraph, rules: &GateRules) -> Baseline {
        let base_sha = self.check.base_sha.as_str();
        if let Some(cached) = gate_baseline::read(self.repo_dir, base_sha).await {
            return cached;
        }
        let prev = git_diff::resolve_commit(self.repo_dir, &format!("{base_sha}^1"))
            .await
            .ok();
        let mut touched = BTreeSet::new();
        if let Some(prev_sha) = prev.as_deref() {
            if let Ok(files) =
                git_diff::files_changed_since_fork(self.repo_dir, prev_sha, base_sha).await
            {
                if let Ok(crates) = graph.affected(&files, rules) {
                    touched.extend(crates);
                }
            }
        }
        gate_baseline::read_or_carry_forward(self.repo_dir, base_sha, prev.as_deref(), &touched)
            .await
    }

    async fn run_base_tests(
        &mut self,
        rules: &GateRules,
        tests: &[String],
    ) -> Result<Option<Vec<String>>, Verdict> {
        let Some(filter_cmd) = nextest_filter_command(tests) else {
            return Ok(Some(Vec::new()));
        };
        let unknown_crates: Vec<String> = tests
            .iter()
            .filter_map(|t| gate_baseline::test_crate_name(t).map(str::to_string))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let steps = prepare_steps(rules, &unknown_crates);
        if remote_exec::hub_runs_no_project_work(self.state) {
            let mut script = String::new();
            if self.high_priority {
                script.push_str(&format!("export {PRIORITY_ENV}={PRIORITY_HIGH}\n"));
            }
            script.push_str("unset GIT_EDITOR\n");
            for step in &steps {
                script.push_str(&format!("(\n{step}\n) || exit $?\n"));
            }
            script.push_str(&format!(
                "printf '[profile.default.junit]\\npath = \"%s/report.xml\"\\n' \"$ROGER_EXEC_SCRATCH\" > \"$ROGER_EXEC_SCRATCH/nextest.toml\"\n\
                {filter_cmd} --tool-config-file \"roger:$ROGER_EXEC_SCRATCH/nextest.toml\"\n"
            ));
            let base_sha = self.check.base_sha.clone();
            let timeout = self.budget;
            let status = match self
                .run_on_worker_at_head(script, self.repo_dir, base_sha, timeout, &["report.xml"])
                .await
            {
                Ok(status) => status,
                Err(verdict @ (Verdict::Stopped | Verdict::Overridden)) => return Err(verdict),
                Err(_) => return Ok(None),
            };
            return match status.exit_code {
                Some(0) => Ok(Some(Vec::new())),
                Some(NEXTEST_TESTS_FAILED) => Ok(Some(
                    status
                        .files
                        .get("report.xml")
                        .map(|xml| failed_tests(xml))
                        .unwrap_or_default(),
                )),
                _ => Ok(None),
            };
        }

        let base_dir = self
            .state
            .db
            .worktrees_dir
            .join(format!("baseline-check-{}", Uuid::new_v4()));
        if let Err(e) =
            git_diff::add_detached_worktree(self.repo_dir, &base_dir, &self.check.base_sha).await
        {
            eprintln!("[merge_gate] could not check out base for baseline: {e}");
            return Ok(None);
        }
        cargo_seed::seed(self.repo_dir, &base_dir).await;
        let result = self.run_local_base_tests(&base_dir, &steps, &filter_cmd).await;
        cleanup_remote_merge_worktree(self.repo_dir, &self.state.db.worktrees_dir, &base_dir)
            .await;
        result
    }

    async fn run_local_base_tests(
        &mut self,
        base_dir: &Path,
        steps: &[&str],
        filter_cmd: &str,
    ) -> Result<Option<Vec<String>>, Verdict> {
        for step in steps {
            match self.run(step, base_dir).await {
                Run::Finished { code: Some(0), .. } => {}
                Run::Stopped => return Err(Verdict::Stopped),
                _ => return Ok(None),
            }
        }
        let scratch = std::env::temp_dir().join(format!("roger-baseline-{}", Uuid::new_v4()));
        let report = scratch.join("report.xml");
        let config = scratch.join("nextest.toml");
        let written = std::fs::create_dir_all(&scratch).and_then(|()| {
            std::fs::write(&config, junit_config(&report.to_string_lossy()))
        });
        if written.is_err() {
            return Ok(None);
        }
        let script = format!(
            "{filter_cmd} --tool-config-file {}",
            sh_quote(&format!("roger:{}", config.display())),
        );
        let run = self.run(&script, base_dir).await;
        let report = std::fs::read_to_string(&report).ok();
        let _ = std::fs::remove_dir_all(&scratch);
        match run {
            Run::Stopped => Err(Verdict::Stopped),
            Run::Finished { code: Some(0), .. } => Ok(Some(Vec::new())),
            Run::Finished {
                code: Some(NEXTEST_TESTS_FAILED),
                ..
            } => Ok(Some(report.as_deref().map(failed_tests).unwrap_or_default())),
            _ => Ok(None),
        }
    }

    async fn classify_failure(
        &mut self,
        graph: &CrateGraph,
        rules: &GateRules,
        tests: Vec<String>,
        output: String,
    ) -> Verdict {
        if tests.is_empty() {
            return Verdict::Failed {
                tests,
                baseline_failures: Vec::new(),
                output,
            };
        }
        let mut baseline = self.load_baseline(graph, rules).await;
        let unknown = baseline.unknown_tests(&tests);
        if !unknown.is_empty() {
            match self.run_base_tests(rules, &unknown).await {
                Ok(Some(still_failing)) => {
                    baseline.fold_results(&unknown, &still_failing);
                    if let Err(e) = gate_baseline::write(self.repo_dir, &baseline).await {
                        eprintln!("[merge_gate] could not cache baseline: {e}");
                    }
                }
                Ok(None) => {}
                Err(verdict) => return verdict,
            }
        }
        let classification = baseline.classify(&tests);
        if !classification.pre_existing.is_empty() && !self.high_priority {
            main_health::report(
                self.state,
                self.task,
                self.repo_dir,
                self.base_branch,
                &self.check.base_sha,
                &classification.pre_existing,
            )
            .await;
        }
        if self.high_priority {
            if !classification.regressions.is_empty() {
                return Verdict::Failed {
                    tests: classification.regressions,
                    baseline_failures: classification.pre_existing,
                    output,
                };
            }
            let tested_crates: BTreeSet<&str> =
                self.check.crates.iter().map(String::as_str).collect();
            let baseline_in_scope = baseline
                .failing
                .iter()
                .filter(|t| {
                    gate_baseline::test_crate_name(t)
                        .is_some_and(|c| tested_crates.contains(c))
                })
                .count();
            if classification.pre_existing.len() < baseline_in_scope {
                return Verdict::PassedWithBaseline {
                    baseline_failures: classification.pre_existing,
                };
            }
            return Verdict::Failed {
                tests: classification.pre_existing,
                baseline_failures: Vec::new(),
                output,
            };
        }
        if classification.regressions.is_empty() && !classification.pre_existing.is_empty() {
            return Verdict::PassedWithBaseline {
                baseline_failures: classification.pre_existing,
            };
        }
        Verdict::Failed {
            tests: classification.regressions,
            baseline_failures: classification.pre_existing,
            output,
        }
    }

    fn publish_report(&self, xml: &str) {
        if xml.len() > MAX_REPORT_BYTES {
            eprintln!(
                "[merge_gate] the report of {} is too large to attach",
                self.task.id
            );
            return;
        }
        let db = &self.state.db;
        let title = "Tests before merge".to_string();
        let known = store::list_artifacts(db, Some(&self.task.id))
            .unwrap_or_default()
            .into_iter()
            .find(|a| a.kind == "test_results" && a.metadata["source"] == REPORT_SOURCE);
        let task_title = self.task.title.clone();
        let event = match known {
            Some(known) => store::update_artifact(
                db,
                &known.id,
                UpdateOrchArtifactParams {
                    content: Some(xml.to_string()),
                    author: "roger".to_string(),
                    ..Default::default()
                },
            )
            .map(|artifact| {
                artifact.map(|artifact| OrchEvent::ArtifactUpdated {
                    artifact,
                    task_title,
                    by_roger: true,
                })
            }),
            None => store::create_artifact(
                db,
                CreateOrchArtifactParams {
                    task_id: self.task.id.clone(),
                    decision_id: None,
                    kind: "test_results".to_string(),
                    title,
                    path: None,
                    content: Some(xml.to_string()),
                    metadata: Some(json!({ "source": REPORT_SOURCE })),
                },
            )
            .map(|artifact| {
                Some(OrchEvent::ArtifactPublished {
                    artifact,
                    task_title,
                    by_roger: true,
                })
            }),
        };
        match event {
            Ok(Some(event)) => self.state.orchestrator.publish_event(self.state, event),
            Ok(None) => {}
            Err(e) => eprintln!(
                "[merge_gate] could not attach the report of {}: {e}",
                self.task.id
            ),
        }
    }

    fn finish(&mut self, verdict: Verdict) -> Gate {
        self.check.finished_at = Some(store::now_rfc3339());
        self.check.reason = None;
        let code = match verdict {
            Verdict::Stopped => return Gate::Stopped,
            Verdict::Overridden => return Gate::Clear,
            Verdict::Passed => {
                self.check.state = MergeCheckState::Passed;
                self.check.baseline_failures.clear();
                self.save();
                return Gate::Clear;
            }
            Verdict::PassedWithBaseline { baseline_failures } => {
                self.check.state = MergeCheckState::Passed;
                self.check.baseline_failures = baseline_failures;
                self.check.failed_tests.clear();
                self.check.failed_total = 0;
                self.save();
                return Gate::Clear;
            }
            Verdict::Failed {
                tests,
                baseline_failures,
                output,
            } => {
                self.check.state = MergeCheckState::Failed;
                self.check.failed_total = tests.len();
                self.check.failed_tests = tests.into_iter().take(MAX_FAILED_TESTS).collect();
                self.check.baseline_failures = baseline_failures;
                self.check.output_tail = truncate_output_tail(output.trim_end(), MAX_TAIL_BYTES);
                MergeBlockerCode::ChecksFailed
            }
            Verdict::MissingTool { tool, output } => {
                let (node_id, machine) = match &self.ran_on {
                    Some(ran_on) => (Some(ran_on.node_id.clone()), ran_on.name.clone()),
                    None => (None, "this machine".to_string()),
                };
                self.check.state = MergeCheckState::Unavailable;
                self.check.reason =
                    Some(format!("{} is not installed on {machine}.", tool.name()));
                self.check.missing_tool = Some(MissingTool {
                    tool,
                    node_id,
                    machine,
                });
                self.check.output_tail = truncate_output_tail(output.trim_end(), MAX_TAIL_BYTES);
                MergeBlockerCode::ChecksUnavailable
            }
            Verdict::Unavailable { reason, output } => {
                self.check.state = MergeCheckState::Unavailable;
                self.check.reason = Some(reason);
                self.check.output_tail = truncate_output_tail(output.trim_end(), MAX_TAIL_BYTES);
                MergeBlockerCode::ChecksUnavailable
            }
        };
        self.save();
        Gate::Held(self.blocker(code))
    }

    fn blocker(&self, code: MergeBlockerCode) -> MergeBlockerInfo {
        let summary = match (&self.check.reason, self.check.failed_total) {
            (Some(reason), _) => format!("Tests could not run: {reason}"),
            (None, 0) => "The tests did not build. Nothing was merged.".to_string(),
            (None, 1) => "1 affected test failed. Nothing was merged.".to_string(),
            (None, n) => format!("{n} affected tests failed. Nothing was merged."),
        };
        MergeBlockerInfo {
            code,
            summary,
            primary_branch: None,
            base_branch: Some(self.base_branch.to_string()),
            source_branch: self.task.branch.clone(),
            in_progress_op: None,
            files: vec![],
            total_files: 0,
            suggested_strategies: vec![],
            checks: Some(Box::new(self.check.clone())),
        }
    }
}

pub(super) async fn clear_to_merge(state: &AppState, task_id: &str) -> Gate {
    let Ok(Some(task)) = store::get_task(&state.db, task_id) else {
        return Gate::Stopped;
    };
    let Some(place) = Place::of(state, &task).await else {
        return Gate::Clear;
    };
    if !is_place_gated(state, &task, &place).await {
        return Gate::Clear;
    }
    if !is_wanted(state, task_id).await {
        return Gate::Stopped;
    }
    let checkout = match Checkout::open(state, &task, &place).await {
        Ok(checkout) if checkout.path.is_dir() => checkout,
        Ok(_) => return Gate::Clear,
        Err(e) => return Gate::Refused(e),
    };
    // why: a run cut off by a backend restart may still hold the build lock.
    let mut leftovers = ProcessSnapshot::default();
    leftovers.include_tagged(&run_tag(task_id)).await;
    leftovers.terminate().await;

    let started_at = store::now_rfc3339();
    let gate = test_checkout(state, &task, &place, &checkout, &started_at).await;
    checkout.close(state).await;
    if matches!(
        gate,
        Gate::Stopped | Gate::Conflict(_) | Gate::Refused(_)
    ) {
        forget_stopped_check(state, task_id, &started_at);
    }
    gate
}

async fn test_checkout(
    state: &AppState,
    task: &OrchTask,
    place: &Place,
    checkout: &Checkout,
    started_at: &str,
) -> Gate {
    let repo = place.repo_dir.as_path();
    let dir = checkout.path.as_path();
    if checkout.is_threads_own {
        match git_diff::unfinished_work(dir).await {
            Ok(None) => {}
            Ok(Some(op)) => {
                return Gate::Conflict(git_diff::resolution_incomplete_blocker(
                    &place.base_branch,
                    &place.branch,
                    &[],
                    format!("The worktree still has {op}."),
                ))
            }
            Err(e) => return Gate::Refused(e),
        }
        let subject = git_diff::thread_commit_subject(&task.title, &place.branch);
        if let Err(e) = git_diff::commit_pending(dir, &subject).await {
            return Gate::Refused(e);
        }
    }
    let head = match git_diff::resolve_commit(repo, &place.branch).await {
        Ok(head) => head,
        Err(e) => return Gate::Refused(e),
    };
    let coverage = check_coverage(state, task, place, &head, false).await;
    if matches!(coverage, Coverage::Covered) {
        return Gate::Clear;
    }
    let partial = match coverage {
        Coverage::Partial {
            retest_crates,
            previous_crates,
            previous_baseline_failures,
        } => Some((retest_crates, previous_crates, previous_baseline_failures)),
        Coverage::Covered | Coverage::Uncovered => None,
    };
    let base_ref = place.base_ref(state, task, false).await;
    let base_sha = match git_diff::resolve_commit(repo, &base_ref).await {
        Ok(sha) => sha,
        Err(e) => return Gate::Refused(e),
    };

    let mut session = Session {
        state,
        task,
        repo_dir: repo,
        base_branch: &place.base_branch,
        high_priority: main_health::is_main_health_task(task),
        check: MergeCheck {
            state: MergeCheckState::Running,
            head_sha: head.clone(),
            base_sha: base_sha.clone(),
            fix_attempts: task.merge_check.as_ref().map_or(0, |c| c.fix_attempts),
            started_at: started_at.to_string(),
            ..Default::default()
        },
        budget: Duration::ZERO,
        budget_minutes: 0,
        ran_on: None,
    };
    session.save();

    match git_diff::find_merge_conflicts(repo, &base_ref, &place.branch).await {
        Ok(conflicts) if !conflicts.is_empty() => {
            return Gate::Conflict(git_diff::merge_conflict_blocker(
                &place.base_branch,
                &place.branch,
                None,
                &conflicts,
            ))
        }
        Ok(_) => {}
        Err(e) => return Gate::Refused(e),
    }
    let rules = match read_rules(repo, &base_ref).await {
        Ok(rules) => rules,
        Err(reason) => return session.finish(unavailable(reason)),
    };
    session.budget_minutes = rules.timeout_minutes;
    session.budget = Duration::from_secs(rules.timeout_minutes * 60);
    let changed = match git_diff::files_changed_since_fork(repo, &base_ref, &head).await {
        Ok(changed) => changed,
        Err(e) => return Gate::Refused(e),
    };
    if changed.is_empty() {
        return session.finish(Verdict::Passed);
    }

    let (mut graph, mut affected) = match session.select_crates(dir, &changed, &rules).await {
        Ok(pair) => pair,
        Err(verdict) => return session.finish(verdict),
    };
    if affected.test.is_empty() && affected.compile.is_empty() {
        return session.finish(Verdict::Passed);
    }
    if !git_diff::is_ancestor(repo, &base_sha, &head).await {
        if let Err(e) = git_diff::merge_into_worktree(dir, &base_ref).await {
            return Gate::Refused(format!(
                "Could not bring {} into the thread before testing: {e}",
                place.base_branch
            ));
        }
        (graph, affected) = match session.select_crates(dir, &changed, &rules).await {
            Ok(pair) => pair,
            Err(verdict) => return session.finish(verdict),
        };
        if checkout.is_threads_own {
            session.check.head_sha = match git_diff::resolve_commit(repo, &place.branch).await {
                Ok(head) => head,
                Err(e) => return Gate::Refused(e),
            };
        }
    }
    let all_crates: Vec<String> = affected
        .test
        .iter()
        .chain(&affected.compile)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (run_affected, retained_crates, carried_baseline) = match partial {
        Some((retest_crates, previous_crates, previous_baseline_failures)) => {
            let narrowed = AffectedCrates {
                test: affected
                    .test
                    .iter()
                    .filter(|c| retest_crates.contains(*c))
                    .cloned()
                    .collect(),
                compile: affected
                    .compile
                    .iter()
                    .filter(|c| retest_crates.contains(*c))
                    .cloned()
                    .collect(),
            };
            let union_crates: Vec<String> = previous_crates
                .into_iter()
                .chain(all_crates.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let carried: Vec<String> = previous_baseline_failures
                .into_iter()
                .filter(|t| {
                    !gate_baseline::test_crate_name(t)
                        .is_some_and(|c| retest_crates.contains(c))
                })
                .collect();
            (narrowed, union_crates, carried)
        }
        None => (affected, all_crates, Vec::new()),
    };
    session.check.crates = run_affected
        .test
        .iter()
        .chain(&run_affected.compile)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    session.save();

    let mut verdict = session.run_tests(&rules, dir, &run_affected).await;
    if !is_wanted(state, &task.id).await {
        return Gate::Stopped;
    }
    if let Verdict::Failed { tests, output, .. } = verdict {
        verdict = session.classify_failure(&graph, &rules, tests, output).await;
    }
    if !is_wanted(state, &task.id).await {
        return Gate::Stopped;
    }
    if matches!(verdict, Verdict::Passed | Verdict::PassedWithBaseline { .. }) {
        session.check.crates = retained_crates;
        if !carried_baseline.is_empty() {
            verdict = match verdict {
                Verdict::Passed => Verdict::PassedWithBaseline {
                    baseline_failures: carried_baseline,
                },
                Verdict::PassedWithBaseline { baseline_failures } => {
                    let merged: Vec<String> = carried_baseline
                        .into_iter()
                        .chain(baseline_failures)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    Verdict::PassedWithBaseline {
                        baseline_failures: merged,
                    }
                }
                other => other,
            };
        }
    }
    let gate = session.finish(verdict);
    let left_files = checkout.is_threads_own
        && !matches!(
            git_diff::worktree_has_uncommitted_files(dir).await,
            Ok(false)
        );
    if matches!(gate, Gate::Clear) && left_files {
        return Gate::Refused(UNCOMMITTED_CHECK_FILES_MESSAGE.to_string());
    }
    gate
}

fn unavailable(reason: String) -> Verdict {
    Verdict::Unavailable {
        reason,
        output: String::new(),
    }
}

pub(super) fn moving_base_blocker(
    state: &AppState,
    task: &OrchTask,
    base_branch: &str,
) -> MergeBlockerInfo {
    let mut session = Session {
        state,
        task,
        repo_dir: Path::new(""),
        base_branch,
        high_priority: false,
        check: MergeCheck {
            missing_tool: None,
            ..task.merge_check.clone().unwrap_or_default()
        },
        budget: Duration::ZERO,
        budget_minutes: 0,
        ran_on: None,
    };
    let reason = format!(
        "{base_branch} changed during each of {MAX_GATE_ROUNDS} test runs, so no result still counts. Run them again."
    );
    match session.finish(unavailable(reason)) {
        Gate::Held(blocker) => blocker,
        _ => session.blocker(MergeBlockerCode::ChecksUnavailable),
    }
}

pub(super) async fn override_check(state: &AppState, task: &OrchTask) -> Result<OrchTask, String> {
    let held = task.merge_check.as_ref().filter(|c| match c.state {
        MergeCheckState::Failed | MergeCheckState::Unavailable => true,
        MergeCheckState::Running => c.reason.as_ref().is_some_and(|r| r.starts_with(WAITING)),
        _ => false,
    });
    let place = Place::of(state, task).await;
    let (Some(check), Some(place)) = (held, place) else {
        return Err("No test result is holding this merge".to_string());
    };
    let head = git_diff::resolve_commit(&place.repo_dir, &place.branch).await?;
    if head != check.head_sha || !is_worktree_clean(task).await {
        return Err(
            "The thread changed since its tests ran. Merge again to test it as it is now."
                .to_string(),
        );
    }
    let check = MergeCheck {
        state: MergeCheckState::Overridden,
        reason: check
            .reason
            .clone()
            .filter(|_| check.state != MergeCheckState::Running),
        ..check.clone()
    };
    save(state, &task.id, &check, None);
    store::get_task(&state.db, &task.id)?.ok_or_else(|| "Task not found".to_string())
}

fn fix_prompt(check: &MergeCheck, base_branch: &str) -> String {
    let failures = if check.failed_tests.is_empty() {
        String::new()
    } else {
        let mut lines: Vec<String> = check
            .failed_tests
            .iter()
            .map(|name| format!("- `{name}`"))
            .collect();
        let more = check.failed_total.saturating_sub(lines.len());
        if more > 0 {
            lines.push(format!("- and {more} more"));
        }
        format!("\n\nFailing tests:\n{}", lines.join("\n"))
    };
    let packages: String = check
        .crates
        .iter()
        .map(|name| format!(" -p {name}"))
        .collect();
    format!(
        "Roger ran the tests this branch affects before merging it into `{base_branch}`, and they did not pass. Nothing was merged. The branch already contains the latest `{base_branch}`.{failures}\n\n\
        End of the output:\n````text\n{}\n````\n\n\
        1. Reproduce the failure and fix its cause. Do not delete, skip or weaken a test to make it pass.\n\
        2. Run `cargo nextest run{packages}` until it passes.\n\
        3. Commit the fix. Do not merge into `{base_branch}` or push it yourself.\n\n\
        If the failure is not caused by this branch, or the right fix is unclear, call `task_request_decision` instead of guessing.\n\
        When the tests pass, call `task_complete` and say in one or two sentences what was wrong. Roger then tests the branch again and merges it.",
        check.output_tail
    )
}

pub(super) async fn start_fix(
    state: &AppState,
    task: &OrchTask,
    attempt: u32,
) -> Result<OrchTask, String> {
    let check = task
        .merge_check
        .clone()
        .filter(|c| c.state == MergeCheckState::Failed)
        .ok_or("This thread has no failed tests to fix")?;
    let base_branch = match Place::of(state, task).await {
        Some(place) => place.base_branch,
        None => "main".to_string(),
    };
    let prompt = fix_prompt(&check, &base_branch);
    let next_check = MergeCheck {
        fix_attempts: attempt,
        ..check
    };
    let updated = if let Some(unplaced) =
        super::ticket_manager::unplaced_on_hub(state, &task.id).await?
    {
        super::ticket_manager::place_merge_fix(state, &unplaced, &prompt, next_check).await?
    } else {
        spawn_task_turn(state.clone(), task.id.clone(), prompt).await?;
        let updated = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                merge_queued: Some(true),
                merge_queued_strategy: Some(Some(MergeStrategy::Default.as_str().to_string())),
                merge_check: Some(Some(next_check)),
                ..Default::default()
            },
        )?
        .ok_or("Task not found")?;
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskUpdated {
                task: updated.clone(),
            },
        );
        updated
    };
    // why: a very short turn may have ended before the merge was queued behind it.
    let ended = !state.orchestrator.is_task_active(&task.id).await
        && matches!(
            updated.status,
            OrchTaskStatus::Testing | OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
        );
    if ended {
        if let Some(settled) = settle_finished_task(state, &task.id, None).await? {
            return Ok(settled);
        }
    }
    Ok(updated)
}
