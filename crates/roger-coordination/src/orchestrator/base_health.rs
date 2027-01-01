use super::checkout_queue::resolve_task_repo_name;
use super::loop_runner::shell_command;
use super::merging::canonical_repo_lock_key;
use super::nodes::slugify_branch_hint;
use super::remote_exec;
use super::runner::promote_task_worktree;
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::ticket_manager;
use super::types::{AutonomyMode, OrchEvent, OrchTask, OrchTaskStatus};
use super::waits::{self, WaitRule};
use super::work_types::resolve_work_type_routing;
use crate::db::{BaseHealthRecord, BaseHealthStatus};
use crate::runtime::build_slots;
use crate::state::AppState;
use crate::worker::protocol::WorkerExecState;
use crate::workspace::affected_tests::GateRules;
use crate::workspace::git_diff;
use crate::workspace::test_plan::{
    build_check_command, failed_tests, junit_config, nextest_filtered_command, partition_failures,
    prepare_steps, NEXTEST_BUILD_FAILED, NEXTEST_TESTS_FAILED,
};
use roger_protocol::MERGE_PRIORITY_MAIN_FIX;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

pub const MAIN_FIX_WORK_KEY_PREFIX: &str = "main-fix/";

const PROBE_TIMEOUT_CAP_MINUTES: u64 = 15;
const REMOTE_SCRATCH_PLACEHOLDER: &str = "__ROGER_EXEC_SCRATCH__";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailureTriage {
    BranchRegression {
        regressions: Vec<String>,
    },
    BaseBroken {
        fix_task_id: Option<String>,
        preexisting: Vec<String>,
        build_failed: bool,
    },
}

pub fn record_passed(
    state: &AppState,
    repo_key: &str,
    base_branch: &str,
    base_sha: &str,
    crates: &[String],
) {
    if crates.is_empty() {
        return;
    }
    let checked_at = store::now_rfc3339();
    let records: Vec<BaseHealthRecord> = crates
        .iter()
        .map(|crate_name| BaseHealthRecord {
            repo_key: repo_key.to_string(),
            base_branch: base_branch.to_string(),
            base_sha: base_sha.to_string(),
            crate_name: crate_name.clone(),
            status: BaseHealthStatus::Passed,
            failed_tests: Vec::new(),
            fix_task_id: None,
            checked_at: checked_at.clone(),
        })
        .collect();
    if let Err(e) = state.db.upsert_base_health(&records) {
        eprintln!("[base_health] failed to record passed base health: {e}");
    }
}

pub async fn on_base_advanced(
    state: &AppState,
    repo_key: &str,
    base_branch: &str,
    new_base_sha: &str,
) {
    if new_base_sha.trim().is_empty() {
        return;
    }
    if let Err(e) = state
        .db
        .prune_old_base_health(repo_key, base_branch, new_base_sha)
    {
        eprintln!("[base_health] failed to prune old base health: {e}");
    }
}

fn all_crates_passed(rows: &[BaseHealthRecord], crates: &[String]) -> bool {
    !crates.is_empty()
        && crates.iter().all(|name| {
            rows.iter()
                .any(|row| row.crate_name == *name && row.status == BaseHealthStatus::Passed)
        })
}

fn collect_broken_state(rows: &[BaseHealthRecord]) -> (Vec<String>, bool) {
    let mut failed = BTreeSet::new();
    let mut any_build_failed = false;
    for row in rows {
        if row.status == BaseHealthStatus::BuildFailed {
            any_build_failed = true;
        }
        if row.status.is_broken() {
            for test in &row.failed_tests {
                failed.insert(test.clone());
            }
        }
    }
    (failed.into_iter().collect(), any_build_failed)
}

fn cache_answers_failure(
    rows: &[BaseHealthRecord],
    crates: &[String],
    branch_failed_tests: &[String],
    build_failed: bool,
) -> bool {
    if all_crates_passed(rows, crates) {
        return true;
    }
    let (base_failed, any_build_failed) = collect_broken_state(rows);
    if build_failed {
        return any_build_failed;
    }
    if branch_failed_tests.is_empty() {
        return true;
    }
    let base_set: BTreeSet<&str> = base_failed.iter().map(String::as_str).collect();
    branch_failed_tests
        .iter()
        .all(|test| base_set.contains(test.as_str()))
}

enum ProbeResult {
    Passed,
    TestsFailed(Vec<String>),
    BuildFailed,
    Unavailable,
}

async fn run_local_probe(
    state: &AppState,
    repo_dir: &Path,
    base_sha: &str,
    rules: &GateRules,
    crates: &[String],
    branch_failed_tests: &[String],
    build_failed: bool,
) -> ProbeResult {
    let probe_id = Uuid::new_v4().simple().to_string();
    let probe_dir = state
        .db
        .worktrees_dir
        .join(format!("base-probe-{probe_id}"));
    if let Err(e) = git_diff::add_detached_worktree(repo_dir, &probe_dir, base_sha).await {
        eprintln!("[base_health] could not create probe worktree: {e}");
        return ProbeResult::Unavailable;
    }
    let timeout = Duration::from_secs(rules.timeout_minutes.min(PROBE_TIMEOUT_CAP_MINUTES) * 60);
    let tag = format!("base-probe:{probe_id}");
    let outcome = run_local_probe_in_dir(
        &probe_dir,
        rules,
        crates,
        branch_failed_tests,
        build_failed,
        timeout,
        &tag,
    )
    .await;
    let _ = git_diff::remove_git_worktree(repo_dir, &state.db.worktrees_dir, &probe_dir, None).await;
    let _ = std::fs::remove_dir_all(&probe_dir);
    outcome
}

async fn run_local_probe_in_dir(
    probe_dir: &Path,
    rules: &GateRules,
    crates: &[String],
    branch_failed_tests: &[String],
    build_failed: bool,
    timeout: Duration,
    tag: &str,
) -> ProbeResult {
    for step in prepare_steps(rules, crates) {
        let mut cmd = shell_command(step, probe_dir, tag);
        cmd.env_remove("GIT_EDITOR");
        cmd.env_remove("CARGO_TARGET_DIR");
        cmd.env_remove("CARGO_BUILD_TARGET_DIR");
        build_slots::set_high_priority(&mut cmd);
        match tokio::time::timeout(timeout, cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => {}
            Ok(Ok(_)) => return ProbeResult::BuildFailed,
            _ => return ProbeResult::Unavailable,
        }
    }

    if build_failed {
        let script = build_check_command(crates);
        let mut cmd = shell_command(&script, probe_dir, tag);
        cmd.env_remove("GIT_EDITOR");
        cmd.env_remove("CARGO_TARGET_DIR");
        cmd.env_remove("CARGO_BUILD_TARGET_DIR");
        build_slots::set_high_priority(&mut cmd);
        return match tokio::time::timeout(timeout, cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => ProbeResult::Passed,
            Ok(Ok(_)) => ProbeResult::BuildFailed,
            _ => ProbeResult::Unavailable,
        };
    }

    let scratch = std::env::temp_dir().join(format!("roger-base-probe-{}", Uuid::new_v4()));
    let report = scratch.join("report.xml");
    let config = scratch.join("nextest.toml");
    let written = std::fs::create_dir_all(&scratch)
        .and_then(|()| std::fs::write(&config, junit_config(&report.to_string_lossy())));
    if written.is_err() {
        return ProbeResult::Unavailable;
    }
    let script = nextest_filtered_command(crates, branch_failed_tests, &config);
    let mut cmd = shell_command(&script, probe_dir, tag);
    cmd.env_remove("GIT_EDITOR");
    cmd.env_remove("CARGO_TARGET_DIR");
    cmd.env_remove("CARGO_BUILD_TARGET_DIR");
    build_slots::set_high_priority(&mut cmd);
    let out = tokio::time::timeout(timeout, cmd.output()).await;
    let xml = std::fs::read_to_string(&report).ok();
    let _ = std::fs::remove_dir_all(&scratch);
    match out {
        Ok(Ok(out)) if out.status.success() => ProbeResult::Passed,
        Ok(Ok(out)) if out.status.code() == Some(NEXTEST_BUILD_FAILED) => ProbeResult::BuildFailed,
        Ok(Ok(out)) if out.status.code() == Some(NEXTEST_TESTS_FAILED) => {
            ProbeResult::TestsFailed(xml.as_deref().map(failed_tests).unwrap_or_default())
        }
        _ => ProbeResult::Unavailable,
    }
}

#[expect(clippy::too_many_arguments, reason = "internal probe helper")]
async fn run_remote_probe(
    state: &AppState,
    task: &OrchTask,
    repo_dir: &Path,
    base_sha: &str,
    rules: &GateRules,
    crates: &[String],
    branch_failed_tests: &[String],
    build_failed: bool,
) -> ProbeResult {
    let mut script = "unset GIT_EDITOR\n".to_string();
    for step in prepare_steps(rules, crates) {
        script.push_str(&format!("(\n{step}\n) || exit $?\n"));
    }
    let collect = if build_failed {
        script.push_str(&format!("{}\n", build_check_command(crates)));
        Vec::new()
    } else {
        let placeholder_cfg = Path::new(REMOTE_SCRATCH_PLACEHOLDER).join("nextest.toml");
        let cmd = nextest_filtered_command(crates, branch_failed_tests, &placeholder_cfg).replace(
            &format!("'roger:{REMOTE_SCRATCH_PLACEHOLDER}/nextest.toml'"),
            "\"roger:$ROGER_EXEC_SCRATCH/nextest.toml\"",
        );
        script.push_str(&format!(
            "printf '[profile.default.junit]\\npath = \"%s/report.xml\"\\n' \"$ROGER_EXEC_SCRATCH\" > \"$ROGER_EXEC_SCRATCH/nextest.toml\"\n\
             {cmd}\n"
        ));
        vec!["report.xml".to_string()]
    };
    let timeout = Duration::from_secs(rules.timeout_minutes.min(PROBE_TIMEOUT_CAP_MINUTES) * 60);
    let mut job = remote_exec::Job::new(
        state,
        task,
        repo_dir,
        base_sha.to_string(),
        script,
        timeout,
    );
    job.collect = collect;
    let status = match remote_exec::run(state, &job, &mut |_| {}, "Probing base branch health").await
    {
        Ok(status) => status,
        Err(_) => return ProbeResult::Unavailable,
    };
    if status.state == WorkerExecState::TimedOut {
        return ProbeResult::Unavailable;
    }
    match status.exit_code {
        Some(0) => ProbeResult::Passed,
        Some(NEXTEST_BUILD_FAILED) => ProbeResult::BuildFailed,
        Some(NEXTEST_TESTS_FAILED) => {
            let tests = status
                .files
                .get("report.xml")
                .map(|xml| failed_tests(xml))
                .unwrap_or_default();
            ProbeResult::TestsFailed(tests)
        }
        Some(_) if build_failed => ProbeResult::BuildFailed,
        _ => ProbeResult::Unavailable,
    }
}

fn attribute_failed_tests(crates: &[String], tests: &[String]) -> HashMap<String, Vec<String>> {
    let mut by_crate: HashMap<String, Vec<String>> = HashMap::new();
    let mut unattributed = Vec::new();
    for test in tests {
        let suite = test.split_once(' ').map_or(test.as_str(), |(s, _)| s);
        let crate_prefix = suite.split("::").next().unwrap_or(suite);
        if let Some(matched) = crates
            .iter()
            .find(|c| c.as_str() == crate_prefix || c.replace('-', "_") == crate_prefix)
        {
            by_crate.entry(matched.clone()).or_default().push(test.clone());
        } else {
            unattributed.push(test.clone());
        }
    }
    if !unattributed.is_empty() {
        for crate_name in crates {
            by_crate
                .entry(crate_name.clone())
                .or_default()
                .extend(unattributed.iter().cloned());
        }
    }
    by_crate
}

fn upsert_probe_result(
    state: &AppState,
    repo_key: &str,
    base_branch: &str,
    base_sha: &str,
    crates: &[String],
    existing: &[BaseHealthRecord],
    probe: &ProbeResult,
) {
    let checked_at = store::now_rfc3339();
    let existing_by_crate: HashMap<&str, &BaseHealthRecord> = existing
        .iter()
        .map(|row| (row.crate_name.as_str(), row))
        .collect();
    let records: Vec<BaseHealthRecord> = match probe {
        ProbeResult::BuildFailed => crates
            .iter()
            .map(|crate_name| BaseHealthRecord {
                repo_key: repo_key.to_string(),
                base_branch: base_branch.to_string(),
                base_sha: base_sha.to_string(),
                crate_name: crate_name.clone(),
                status: BaseHealthStatus::BuildFailed,
                failed_tests: existing_by_crate
                    .get(crate_name.as_str())
                    .map(|r| r.failed_tests.clone())
                    .unwrap_or_default(),
                fix_task_id: existing_by_crate
                    .get(crate_name.as_str())
                    .and_then(|r| r.fix_task_id.clone()),
                checked_at: checked_at.clone(),
            })
            .collect(),
        ProbeResult::TestsFailed(probed_tests) => {
            let attributed = attribute_failed_tests(crates, probed_tests);
            crates
                .iter()
                .filter_map(|crate_name| {
                    let newly_failed = attributed.get(crate_name)?;
                    let mut merged: BTreeSet<String> = existing_by_crate
                        .get(crate_name.as_str())
                        .map(|r| r.failed_tests.iter().cloned().collect())
                        .unwrap_or_default();
                    merged.extend(newly_failed.iter().cloned());
                    Some(BaseHealthRecord {
                        repo_key: repo_key.to_string(),
                        base_branch: base_branch.to_string(),
                        base_sha: base_sha.to_string(),
                        crate_name: crate_name.clone(),
                        status: BaseHealthStatus::Failed,
                        failed_tests: merged.into_iter().collect(),
                        fix_task_id: existing_by_crate
                            .get(crate_name.as_str())
                            .and_then(|r| r.fix_task_id.clone()),
                        checked_at: checked_at.clone(),
                    })
                })
                .collect()
        }
        ProbeResult::Passed | ProbeResult::Unavailable => return,
    };
    if let Err(e) = state.db.upsert_base_health(&records) {
        eprintln!("[base_health] failed to upsert probe results: {e}");
    }
}

fn repo_slug_for(state: &AppState, task: &OrchTask, repo_dir: &Path) -> String {
    let name = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| resolve_task_repo_name(&p, task.repo_id.as_deref()).to_string())
        .or_else(|| {
            repo_dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "repo".to_string());
    let slug = slugify_branch_hint(&name);
    if slug.is_empty() {
        "repo".to_string()
    } else {
        slug
    }
}

fn is_reusable_main_fix(task: &OrchTask) -> bool {
    task.status != OrchTaskStatus::Cancelled && task.merged_at.is_none()
}

#[expect(clippy::too_many_arguments, reason = "internal main-fix helper")]
async fn ensure_main_fix_task(
    state: &AppState,
    task: &OrchTask,
    repo_dir: &Path,
    repo_key: &str,
    base_branch: &str,
    base_sha: &str,
    preexisting: &[String],
    build_failed: bool,
) -> Option<String> {
    if let Ok(broken) = state
        .db
        .list_broken_base_health(repo_key, base_branch, base_sha)
    {
        for rec in broken {
            if let Some(existing_id) = rec.fix_task_id {
                if let Ok(Some(existing_task)) = store::get_task(&state.db, &existing_id) {
                    if is_reusable_main_fix(&existing_task) {
                        return Some(existing_id);
                    }
                }
            }
        }
    }

    let repo_slug = repo_slug_for(state, task, repo_dir);
    let sha_short = &base_sha[..base_sha.len().min(8)];
    let prefix = format!("{MAIN_FIX_WORK_KEY_PREFIX}{repo_slug}/");
    let work_key = format!("{prefix}{sha_short}");

    if let Ok(existing) = store::list_tasks_by_work_key_prefix(&state.db, &prefix) {
        if let Some(reusable) = existing
            .into_iter()
            .find(|t| t.work_key.as_deref() == Some(work_key.as_str()) && is_reusable_main_fix(t))
        {
            let _ = state
                .db
                .set_base_health_fix_task(repo_key, base_branch, base_sha, &reusable.id);
            return Some(reusable.id);
        }
    }

    let resolved = resolve_work_type_routing(
        &state.db,
        Some("stateful_bug"),
        false,
        None,
        None,
        None,
        None,
        "stateful_bug",
    )
    .ok()?;
    let title = format!("Fix broken {base_branch} ({sha_short})");
    let goal = if build_failed {
        format!("Repair pre-existing build failure on `{base_branch}` at `{sha_short}` so queued branches can merge.")
    } else {
        format!("Repair pre-existing test failures on `{base_branch}` at `{sha_short}` so queued branches can merge.")
    };
    let created = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title,
            goal: goal.clone(),
            project_id: task.project_id.clone(),
            repo_id: task.repo_id.clone(),
            base_branch: Some(base_branch.to_string()),
            agent_id: resolved.agent_id,
            model: resolved.model,
            work_type: Some(resolved.work_type),
            routing_slot: Some(resolved.slot),
            base_routing_slot: Some(resolved.base_slot),
            slot_escalation_reason: resolved.escalation_reason,
            is_writer: true,
            work_key: Some(work_key),
            allow_duplicate_work_key: true,
            source_task_ids: vec![task.id.clone()],
            ..Default::default()
        },
    )
    .ok()?;

    let created = store::update_task(
        &state.db,
        &created.id,
        UpdateOrchTaskParams {
            merge_priority: Some(MERGE_PRIORITY_MAIN_FIX),
            autonomy_mode: Some(AutonomyMode::Full),
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or(created);

    let created = match promote_task_worktree(state, &created.id, None, None).await {
        Ok(promoted) => promoted.task,
        Err(e) => {
            eprintln!("[base_health] failed to create worktree for main-fix {}: {e}", created.id);
            let _ = store::delete_task(&state.db, &created.id);
            return None;
        }
    };

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: created.clone(),
        },
    );
    let _ = state
        .db
        .set_base_health_fix_task(repo_key, base_branch, base_sha, &created.id);

    let failure_list = if preexisting.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = preexisting
            .iter()
            .take(20)
            .map(|t| format!("- `{t}`"))
            .collect();
        format!("\n\nFailing tests on `{base_branch}`:\n{}", items.join("\n"))
    };
    let prompt = format!(
        "`{base_branch}` at `{sha_short}` has pre-existing {} blocking other branches from merging.{failure_list}\n\n\
         1. Reproduce the failure on `{base_branch}` and fix its root cause without skipping or weakening tests.\n\
         2. Verify the affected crates build and pass `cargo nextest run`.\n\
         3. Commit the fix and call `task_complete`. Do not merge into `{base_branch}` or push it yourself.",
        if build_failed { "build failures" } else { "test failures" }
    );
    if let Err(e) = ticket_manager::send_message(state, &created.id, prompt, Vec::new()).await {
        eprintln!("[base_health] failed to start main-fix {}: {e}", created.id);
    }

    Some(created.id)
}

#[expect(
    clippy::too_many_arguments,
    reason = "baseline triage requires full repo, base, and failure context"
)]
pub async fn triage_failure(
    state: &AppState,
    task: &OrchTask,
    repo_dir: &Path,
    base_branch: &str,
    _base_ref: &str,
    base_sha: &str,
    rules: &GateRules,
    crates: &[String],
    branch_failed_tests: &[String],
    build_failed: bool,
) -> FailureTriage {
    if task
        .work_key
        .as_deref()
        .is_some_and(|k| k.starts_with(MAIN_FIX_WORK_KEY_PREFIX))
        || crates.is_empty()
        || (!build_failed && branch_failed_tests.is_empty())
    {
        return FailureTriage::BranchRegression {
            regressions: branch_failed_tests.to_vec(),
        };
    }

    let repo_key = canonical_repo_lock_key(repo_dir);
    let cached = state
        .db
        .get_base_health(&repo_key, base_branch, base_sha, crates)
        .unwrap_or_default();
    if all_crates_passed(&cached, crates) {
        return FailureTriage::BranchRegression {
            regressions: branch_failed_tests.to_vec(),
        };
    }

    let probe_lock = state
        .orchestrator
        .base_probe_lock_for(&repo_key, base_sha)
        .await;
    let _probe_guard = probe_lock.lock().await;

    let cached = state
        .db
        .get_base_health(&repo_key, base_branch, base_sha, crates)
        .unwrap_or_default();
    if !cache_answers_failure(&cached, crates, branch_failed_tests, build_failed) {
        let probe = if remote_exec::hub_runs_no_project_work(state) {
            run_remote_probe(
                state,
                task,
                repo_dir,
                base_sha,
                rules,
                crates,
                branch_failed_tests,
                build_failed,
            )
            .await
        } else {
            run_local_probe(
                state,
                repo_dir,
                base_sha,
                rules,
                crates,
                branch_failed_tests,
                build_failed,
            )
            .await
        };
        upsert_probe_result(
            state,
            &repo_key,
            base_branch,
            base_sha,
            crates,
            &cached,
            &probe,
        );
    }

    let rows = state
        .db
        .get_base_health(&repo_key, base_branch, base_sha, crates)
        .unwrap_or_default();
    let (base_failed, any_build_failed) = collect_broken_state(&rows);

    if build_failed {
        if any_build_failed {
            let fix_task_id = ensure_main_fix_task(
                state,
                task,
                repo_dir,
                &repo_key,
                base_branch,
                base_sha,
                &base_failed,
                true,
            )
            .await;
            if let Some(ref fix_id) = fix_task_id {
                let _ = waits::add_waits(
                    &state.db,
                    &task.id,
                    std::slice::from_ref(fix_id),
                    WaitRule::BaseFixed,
                );
            }
            return FailureTriage::BaseBroken {
                fix_task_id,
                preexisting: base_failed,
                build_failed: true,
            };
        }
        return FailureTriage::BranchRegression {
            regressions: branch_failed_tests.to_vec(),
        };
    }

    let (regressions, preexisting) = partition_failures(branch_failed_tests, &base_failed);
    if !regressions.is_empty() {
        return FailureTriage::BranchRegression { regressions };
    }
    if !preexisting.is_empty() {
        let fix_task_id = ensure_main_fix_task(
            state,
            task,
            repo_dir,
            &repo_key,
            base_branch,
            base_sha,
            &preexisting,
            false,
        )
        .await;
        if let Some(ref fix_id) = fix_task_id {
            let _ = waits::add_waits(
                &state.db,
                &task.id,
                std::slice::from_ref(fix_id),
                WaitRule::BaseFixed,
            );
        }
        return FailureTriage::BaseBroken {
            fix_task_id,
            preexisting,
            build_failed: false,
        };
    }

    FailureTriage::BranchRegression {
        regressions: branch_failed_tests.to_vec(),
    }
}
