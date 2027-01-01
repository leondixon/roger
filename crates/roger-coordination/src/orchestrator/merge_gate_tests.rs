use super::lifecycle_fixture::{commit_file, fixture, git, Fixture};
use super::store::{self, UpdateOrchTaskParams};
use super::types::{MergeCheckState, OrchEvent, OrchTask, OrchTaskStatus};
use crate::workspace::affected_tests::MERGE_GATE_PATH;
use crate::worker::protocol::{WorkerExecReq, WorkerExecState, WorkerExecStatus};
use crate::workspace::git_diff::MergeBlockerCode;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use roger_backend_models::worker_types::{WorkerNodeRecord, WorkerNodeStatus};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(super) const RULES: &str = "selector = \"cargo\"\n\n[[paths]]\nmatch = [\"docs/**\", \"*.md\"]\ncrates = []\n";

const FAILING: &str = "#[test]\nfn stays_right() {\n    assert_eq!(1, 2);\n}\n";
pub(super) const PASSING: &str = "#[test]\nfn stays_right() {}\n";

pub(super) async fn within_deadline(test: impl std::future::Future<Output = ()>) {
    tokio::time::timeout(Duration::from_secs(150), Box::pin(test))
        .await
        .expect("merge gate test hung");
}

fn write(dir: &Path, name: &str, content: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub(super) fn commit(dir: &Path, name: &str, content: &str) {
    write(dir, name, content);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", name]);
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}\n")
}

// why: the gate drops the inherited build slot, so its cargo would queue in the machine's
// real pool behind the very test run that started it.
fn leave_the_real_build_queue() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).filter(|dir| !dir.ends_with("build-slots/bin"));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
}

// why: every fixture has crates of the same names, so in one shared folder they run each other's builds.
fn leave_the_shared_target_folder() {
    for name in ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"] {
        std::env::remove_var(name);
    }
}

pub(super) async fn gated(rules: &str) -> Fixture {
    leave_the_real_build_queue();
    leave_the_shared_target_folder();
    let f = fixture().await;
    write(
        &f.repo,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"base\", \"user\", \"other\"]\n",
    );
    write(&f.repo, "base/Cargo.toml", &manifest("base", ""));
    write(&f.repo, "base/src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n");
    write(
        &f.repo,
        "user/Cargo.toml",
        &manifest("user", "base = { path = \"../base\" }"),
    );
    write(
        &f.repo,
        "user/src/lib.rs",
        "#[test]\nfn agrees() {\n    assert_eq!(base::answer(), 42);\n}\n",
    );
    write(&f.repo, "other/Cargo.toml", &manifest("other", ""));
    write(&f.repo, "other/src/lib.rs", FAILING);
    write(&f.repo, ".gitignore", "target\n");
    write(&f.repo, MERGE_GATE_PATH, rules);
    let out = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(&f.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "a gated workspace"]);
    f
}

pub(super) async fn ready(f: &Fixture, title: &str) -> (OrchTask, PathBuf) {
    let (task, dir) = f.thread(title, None).await;
    f.set_status(&task.id, OrchTaskStatus::ReadyToShip);
    (task, dir)
}

fn is_settled(task: &OrchTask) -> bool {
    task.merged_at.is_some() || task.merge_blocker.is_some()
}

pub(super) async fn settled(f: &Fixture, id: &str) -> OrchTask {
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let task = f.get(id);
            if is_settled(&task) && task.status != OrchTaskStatus::Shipping {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never settled: {:?}", f.get(id)))
}

fn code(task: &OrchTask) -> Option<MergeBlockerCode> {
    task.merge_blocker.as_ref().map(|b| b.code.clone())
}

fn state_of(task: &OrchTask) -> Option<MergeCheckState> {
    task.merge_check.as_ref().map(|c| c.state)
}

#[tokio::test]
async fn a_failing_dependent_holds_the_merge_until_it_is_fixed() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "changes the answer").await;
        write(&dir, "base/src/lib.rs", "pub fn answer() -> u32 {\n    41\n}\n");
        let main = git(&f.repo, &["rev-parse", "HEAD"]);
        let mut events = f.state.orchestrator.subscribe();

        let (status, body) = f.merge(&task.id, None).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["task"]["status"], "shipping");

        let held = settled(&f, &task.id).await;
        assert_eq!(held.status, OrchTaskStatus::ReadyToShip);
        assert_eq!(code(&held), Some(MergeBlockerCode::ChecksFailed));
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD"]), main);
        let check = held.merge_check.clone().unwrap();
        assert_eq!(check.crates, ["base", "user"]);
        assert_eq!(check.failed_tests, ["user agrees"]);
        assert_eq!(check.head_sha, git(&dir, &["rev-parse", "HEAD"]));
        assert_eq!(held.merge_blocker.unwrap().checks.as_deref(), Some(&check));
        let blocked = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|e| matches!(e, OrchEvent::TaskMergeBlocked { .. }))
            .count();
        assert_eq!(blocked, 1);
        let reports = store::list_artifacts(&f.state.db, Some(&task.id)).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].content.as_deref().unwrap().contains("agrees"));

        commit(&dir, "base/src/lib.rs", "pub fn answer() -> u32 {\n    40 + 2\n}\n");
        f.merge(&task.id, None).await;
        let merged = settled(&f, &task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(state_of(&merged), Some(MergeCheckState::Passed));
        let tested = merged.merge_check.unwrap().head_sha;
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD^2"]), tested);
        assert_eq!(store::list_artifacts(&f.state.db, Some(&task.id)).unwrap().len(), 1);
    })
    .await;
}

#[tokio::test]
async fn documents_merge_without_tests_and_other_repos_are_untouched() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "writes a guide").await;
        commit(&dir, "docs/guide.md", "words\n");
        f.merge(&task.id, None).await;
        let merged = settled(&f, &task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert!(merged.merge_check.unwrap().crates.is_empty());

        let plain = fixture().await;
        let (task, dir) = ready(&plain, "no rule file").await;
        commit_file(&dir, "mine.txt", "mine\n");
        let (status, body) = plain.merge(&task.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(plain.get(&task.id).merge_check, None);
    })
    .await;
}

#[tokio::test]
async fn a_build_error_fails_and_a_missing_answer_is_unavailable() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (broken, dir) = ready(&f, "does not build").await;
        commit(&dir, "user/src/lib.rs", "fn broken( {\n");
        f.merge(&broken.id, None).await;
        let held = settled(&f, &broken.id).await;
        assert_eq!(code(&held), Some(MergeBlockerCode::ChecksFailed));
        assert!(held.merge_check.unwrap().output_tail.contains("error"));

        let bad = gated("selector = \"bazel\"\n").await;
        let (task, dir) = ready(&bad, "cannot loosen its own gate").await;
        write(&dir, MERGE_GATE_PATH, RULES);
        commit(&dir, "user/src/lib.rs", PASSING);
        bad.merge(&task.id, None).await;
        let held = settled(&bad, &task.id).await;
        assert_eq!(code(&held), Some(MergeBlockerCode::ChecksUnavailable));
        assert!(held.merge_check.unwrap().reason.unwrap().contains("bazel"));
    })
    .await;
}

#[tokio::test]
async fn an_override_covers_one_commit_only() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "overridden").await;
        let anyway = || Some(json!({ "override_checks": true }));
        commit(&dir, "other/src/lib.rs", "#[test]\nfn still_wrong() {\n    panic!();\n}\n");
        assert_eq!(f.merge(&task.id, anyway()).await.0, 409);

        f.merge(&task.id, None).await;
        assert_eq!(code(&settled(&f, &task.id).await), Some(MergeBlockerCode::ChecksFailed));
        commit(&dir, "docs/note.md", "one more commit\n");
        assert_eq!(f.merge(&task.id, anyway()).await.0, 409);
        assert!(f.get(&task.id).merged_at.is_none());

        f.merge(&task.id, None).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(code(&settled(&f, &task.id).await), Some(MergeBlockerCode::ChecksFailed));
        assert_eq!(f.merge(&task.id, anyway()).await.0, 202);
        let merged = f
            .wait_for(&task.id, "the overridden merge", |t| t.merged_at.is_some())
            .await;
        assert_eq!(state_of(&merged), Some(MergeCheckState::Overridden));
    })
    .await;
}

fn receipt(f: &Fixture, sha: &str) -> serde_json::Value {
    let path = f.repo.join(format!(".git/roger/gate/{sha}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[tokio::test]
async fn the_app_pushes_main_only_when_every_commit_on_it_was_tested() {
    within_deadline(async {
        let f = gated(RULES).await;
        let remote = f.tmp.join("remote.git");
        let remote_main = || git(&remote, &["rev-parse", "main"]);
        git(&f.tmp, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        git(&f.repo, &["remote", "add", "origin", &remote.to_string_lossy()]);
        git(&f.repo, &["push", "-q", "-u", "origin", "main"]);
        let hook = f.repo.join(".githooks/pre-push");
        write(&f.repo, ".githooks/pre-push", "#!/bin/sh\nexit 1\n");
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(f.repo.join(".git/info/exclude"), ".githooks\n").unwrap();
        git(&f.repo, &["config", "core.hooksPath", ".githooks"]);

        let (task, dir) = ready(&f, "tested").await;
        commit(&dir, "base/src/extra.rs", "");
        f.merge(&task.id, None).await;
        let merged = settled(&f, &task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(merged.merge_push_error, None);
        let landed = git(&f.repo, &["rev-parse", "main"]);
        assert_eq!(remote_main(), landed);
        let passed = receipt(&f, &landed);
        assert_eq!(passed["state"], "passed");
        assert_eq!(passed["source"], "app");
        assert_eq!(passed["crates"], json!(["base", "user"]));

        let (task, dir) = ready(&f, "overridden").await;
        commit(&dir, "other/src/lib.rs", "#[test]\nfn still_wrong() {\n    panic!();\n}\n");
        f.merge(&task.id, None).await;
        assert_eq!(code(&settled(&f, &task.id).await), Some(MergeBlockerCode::ChecksFailed));
        f.merge(&task.id, Some(json!({ "override_checks": true }))).await;
        f.wait_for(&task.id, "the overridden merge", |t| t.merged_at.is_some())
            .await;
        let landed = git(&f.repo, &["rev-parse", "main"]);
        assert_eq!(remote_main(), landed);
        assert_eq!(receipt(&f, &landed)["state"], "overridden");

        commit(&f.repo, "docs/direct.md", "words\n");
        let (task, dir) = ready(&f, "after a document").await;
        commit(&dir, "docs/note.md", "words\n");
        f.merge(&task.id, None).await;
        assert_eq!(settled(&f, &task.id).await.merge_push_error, None);
        let pushed = remote_main();
        assert_eq!(pushed, git(&f.repo, &["rev-parse", "main"]));

        commit(&f.repo, "base/src/direct.rs", "");
        let (task, dir) = ready(&f, "after a direct commit").await;
        commit(&dir, "docs/more.md", "words\n");
        f.merge(&task.id, None).await;
        let held = settled(&f, &task.id).await;
        assert!(held.merged_at.is_some(), "{held:?}");
        let error = held.merge_push_error.unwrap_or_default();
        assert!(error.contains("base/src/direct.rs"), "{error}");
        assert!(error.contains("git push origin main"), "{error}");
        assert_eq!(remote_main(), pushed);
    })
    .await;
}

#[tokio::test]
async fn a_branch_behind_main_is_tested_with_main_and_main_can_break_it() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "fine alone").await;
        commit(&dir, "user/src/extra.rs", "");
        commit(&f.repo, "base/src/lib.rs", "pub fn answer() -> u32 {\n    7\n}\n");
        let main = git(&f.repo, &["rev-parse", "HEAD"]);

        f.merge(&task.id, None).await;
        let held = settled(&f, &task.id).await;
        assert_eq!(code(&held), Some(MergeBlockerCode::BaseBranchBroken));
        let check = held.merge_check.unwrap();
        assert_eq!(check.base_sha, main);
        assert!(check.fix_task_id.is_some());
        assert_eq!(check.fix_attempts, 0);
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD"]), main);
    })
    .await;
}

fn waiting_test(release: &Path, runs: &Path) -> String {
    format!(
        "#[test]\nfn waits() {{\n    use std::io::Write;\n    let mut runs = std::fs::OpenOptions::new().create(true).append(true).open({runs:?}).unwrap();\n    writeln!(runs, \"run\").unwrap();\n    while !std::path::Path::new({release:?}).exists() {{\n        std::thread::sleep(std::time::Duration::from_millis(20));\n    }}\n}}\n"
    )
}

fn runs_in(path: &Path) -> usize {
    std::fs::read_to_string(path).map_or(0, |text| text.lines().count())
}

async fn started(runs: &Path) {
    tokio::time::timeout(Duration::from_secs(90), async {
        while runs_in(runs) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the tests should start");
}

#[tokio::test]
async fn main_moving_during_a_run_repeats_it_only_when_a_tested_crate_is_touched() {
    within_deadline(async {
        for (touched, expected_runs) in [("other/src/more.rs", 1), ("base/src/more.rs", 2)] {
            let f = gated(RULES).await;
            let (task, dir) = ready(&f, "slow tests").await;
            let (release, runs) = (f.tmp.join("release"), f.tmp.join("runs"));
            commit(&dir, "user/src/lib.rs", &waiting_test(&release, &runs));
            f.merge(&task.id, None).await;
            started(&runs).await;
            let running = f.get(&task.id);
            assert_eq!(running.status, OrchTaskStatus::Shipping);
            assert_eq!(state_of(&running), Some(MergeCheckState::Running));
            assert_eq!(
                running.current_activity.as_deref(),
                Some("Testing 1 crate before merging into main")
            );

            commit(&f.repo, touched, "");
            std::fs::write(&release, "").unwrap();
            let merged = settled(&f, &task.id).await;
            assert!(merged.merged_at.is_some(), "{merged:?}");
            assert_eq!(runs_in(&runs), expected_runs, "{touched}");
        }
    })
    .await;
}

#[tokio::test]
async fn cancelling_or_a_new_message_stops_the_tests() {
    within_deadline(async {
        let f = gated(RULES).await;
        for by_message in [false, true] {
            let (task, dir) = ready(&f, "stopped").await;
            let (release, runs) = (
                f.tmp.join("never"),
                f.tmp.join(format!("runs-{by_message}")),
            );
            commit(&dir, "user/src/lib.rs", &waiting_test(&release, &runs));
            f.merge(&task.id, None).await;
            started(&runs).await;
            if by_message {
                f.open_turn(&task.id, "waitcancel look again").await;
            } else {
                assert_eq!(f.merge(&task.id, Some(json!({ "cancel": true }))).await.0, 200);
            }
            tokio::time::timeout(Duration::from_secs(20), async {
                while f.state.orchestrator.has_queued_merge_runner(&task.id).await {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the run should stop");
            let after = f.get(&task.id);
            assert_eq!(after.merge_check, None);
            assert!(!after.merge_queued);
            let expected = if by_message {
                OrchTaskStatus::Running
            } else {
                OrchTaskStatus::ReadyToShip
            };
            assert_eq!(after.status, expected);
            if by_message {
                f.post(&format!("/api/orchestrator/tasks/{}/stop", task.id), None)
                    .await;
            }
        }
    })
    .await;
}

#[tokio::test]
async fn fix_and_merge_ships_after_the_agents_turn() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "fixed by the agent").await;
        let fix = || Some(json!({ "strategy": "fix_checks" }));
        commit(&dir, "user/src/lib.rs", FAILING);
        assert_eq!(f.merge(&task.id, fix()).await.0, 409);
        f.merge(&task.id, None).await;
        assert_eq!(code(&settled(&f, &task.id).await), Some(MergeBlockerCode::ChecksFailed));

        let (status, body) = f.merge(&task.id, fix()).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["task"]["merge_queued"], true);
        assert_eq!(body["task"]["merge_check"]["fix_attempts"], 1);
        commit(&dir, "user/src/lib.rs", PASSING);
        let merged = settled(&f, &task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        let prompt = store::list_task_messages(&f.state.db, &task.id)
            .unwrap()
            .into_iter()
            .find(|m| m.role == "user")
            .unwrap()
            .content;
        assert!(prompt.contains("user stays_right"), "{prompt}");
    })
    .await;
}

#[tokio::test]
async fn an_agent_that_cannot_fix_the_tests_gives_the_thread_back() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "never fixed").await;
        commit(&dir, "user/src/lib.rs", FAILING);
        let main = git(&f.repo, &["rev-parse", "HEAD"]);
        f.merge(&task.id, None).await;
        settled(&f, &task.id).await;
        f.merge(&task.id, Some(json!({ "strategy": "fix_checks" }))).await;
        let held = f
            .wait_for(&task.id, "the last attempt", |t| {
                t.merge_blocker.is_some()
                    && t.merge_check.as_ref().is_some_and(|c| c.fix_attempts == 2)
            })
            .await;
        assert_eq!(code(&held), Some(MergeBlockerCode::ChecksFailed));
        assert!(!held.merge_queued);
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD"]), main);
        let prompts = store::list_task_messages(&f.state.db, &task.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .count();
        assert_eq!(prompts, 2);
    })
    .await;
}

#[tokio::test]
async fn a_restart_during_the_tests_runs_them_again() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (task, dir) = ready(&f, "restarted").await;
        commit(&dir, "user/src/lib.rs", PASSING);
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Shipping),
                merge_queued: Some(true),
                merge_check: Some(Some(super::types::MergeCheck {
                    head_sha: git(&dir, &["rev-parse", "HEAD"]),
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        super::routes::reconcile_interrupted_tasks(&f.state, &Default::default()).await;
        let merged = settled(&f, &task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(state_of(&merged), Some(MergeCheckState::Passed));
    })
    .await;
}

pub(super) const TOKEN: &str = "rgw_test";

#[derive(Clone, Default)]
pub(super) struct FakeWorker {
    repo: PathBuf,
    pub(super) execs: Arc<Mutex<Vec<WorkerExecReq>>>,
    pub(super) deleted: Arc<Mutex<Vec<String>>>,
    runs: Arc<Mutex<HashMap<String, Run>>>,
    pub(super) forget_next: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Run {
    status: Arc<Mutex<WorkerExecStatus>>,
    handle: tokio::task::AbortHandle,
}

fn bearer_is_right(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|v| v.to_str().ok() == Some(&format!("Bearer {TOKEN}")))
}

async fn execute(dir: PathBuf, request: WorkerExecReq) -> WorkerExecStatus {
    let scratch = dir.with_extension(&request.exec_id);
    std::fs::create_dir_all(&scratch).unwrap();
    for (name, content) in &request.inputs {
        std::fs::write(scratch.join(name), content).unwrap();
    }
    let run = tokio::process::Command::new("/bin/sh")
        .args(["-c", &request.script])
        .current_dir(&dir)
        .env("ROGER_EXEC_SCRATCH", &scratch)
        .env_remove("GIT_EDITOR")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .kill_on_drop(true)
        .output();
    let Ok(out) = tokio::time::timeout(Duration::from_secs(request.timeout_secs), run).await else {
        return WorkerExecStatus {
            state: WorkerExecState::TimedOut,
            ..Default::default()
        };
    };
    let out = out.unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    WorkerExecStatus {
        state: WorkerExecState::Finished,
        exit_code: out.status.code(),
        output: format!("{stdout}{}", String::from_utf8_lossy(&out.stderr)),
        stdout,
        files: request
            .collect
            .iter()
            .filter_map(|name| {
                let content = std::fs::read_to_string(scratch.join(name)).ok()?;
                Some((name.clone(), content))
            })
            .collect(),
    }
}

async fn start_exec(
    State(worker): State<FakeWorker>,
    headers: HeaderMap,
    Json(request): Json<WorkerExecReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !bearer_is_right(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "bad token" })));
    }
    if let Some(bundle) = &request.bundle_b64 {
        let path = worker.repo.with_extension("bundle");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(bundle)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        let _ = std::process::Command::new("git")
            .args(["bundle", "unbundle"])
            .arg(&path)
            .current_dir(&worker.repo)
            .output();
    }
    let checkout = std::process::Command::new("git")
        .args(["checkout", "-q", "-f", "--detach", &request.head_sha])
        .current_dir(&worker.repo)
        .output()
        .unwrap();
    if !checkout.status.success() {
        return (StatusCode::CONFLICT, Json(json!({ "error": "lacks head_sha" })));
    }
    git(&worker.repo, &["clean", "-q", "-f", "-d"]);
    worker.execs.lock().unwrap().push(request.clone());
    let status = Arc::new(Mutex::new(WorkerExecStatus::default()));
    let (dir, slot, id) = (worker.repo.clone(), status.clone(), request.exec_id.clone());
    let handle = tokio::spawn(async move {
        let done = execute(dir, request).await;
        *slot.lock().unwrap() = done;
    })
    .abort_handle();
    if !worker.forget_next.swap(false, Ordering::SeqCst) {
        worker.runs.lock().unwrap().insert(id, Run { status, handle });
    }
    (StatusCode::ACCEPTED, Json(json!({})))
}

async fn read_exec(
    State(worker): State<FakeWorker>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<WorkerExecStatus>, StatusCode> {
    let runs = worker.runs.lock().unwrap();
    let run = runs.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    let status = run.status.lock().unwrap().clone();
    Ok(Json(status))
}

async fn delete_exec(State(worker): State<FakeWorker>, UrlPath(id): UrlPath<String>) {
    if let Some(run) = worker.runs.lock().unwrap().remove(&id) {
        run.handle.abort();
    }
    worker.deleted.lock().unwrap().push(id);
}

impl FakeWorker {
    /// why: cloned before the threads commit, so their commits only arrive in a bundle.
    pub(super) async fn start(f: &Fixture) -> (Self, String) {
        let repo = f.tmp.join(format!("worker-{}", uuid::Uuid::new_v4()));
        git(
            &f.tmp,
            &[
                "clone",
                "-q",
                "--no-local",
                &f.repo.to_string_lossy(),
                &repo.to_string_lossy(),
            ],
        );
        let worker = Self {
            repo,
            ..Default::default()
        };
        let app = Router::new()
            .route("/worker/exec", post(start_exec))
            .route("/worker/exec/{id}", get(read_exec).delete(delete_exec))
            .with_state(worker.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (worker, url)
    }

    pub(super) fn exec_count(&self) -> usize {
        self.execs.lock().unwrap().len()
    }
}

pub(super) fn pair(state: &crate::state::AppState, url: &str) {
    state.mcp.secrets().set("worker/mini", TOKEN).unwrap();
    let now = store::now_rfc3339();
    state
        .db
        .insert_worker_node(&WorkerNodeRecord {
            id: "mini".into(),
            name: "Mini".into(),
            tailscale_url: url.into(),
            token_secret_key: "worker/mini".into(),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: false,
            routing_priority: 100,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            capabilities: Default::default(),
            telemetry: Default::default(),
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: None,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        })
        .unwrap();
}

pub(super) fn run_no_project_work(state: &crate::state::AppState) {
    let mut settings = state.db.get_settings().unwrap();
    settings.local_no_project_work = true;
    state.db.save_settings(&settings).unwrap();
}

#[tokio::test]
async fn a_hub_with_no_project_work_tests_on_a_worker() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (worker, url) = FakeWorker::start(&f).await;
        pair(&f.state, &url);
        let (local, dir) = ready(&f, "tested here").await;
        commit(&dir, "other/src/lib.rs", PASSING);
        f.merge(&local.id, None).await;
        assert!(settled(&f, &local.id).await.merged_at.is_some());
        assert_eq!(worker.exec_count(), 0);

        run_no_project_work(&f.state);
        let (task, dir) = ready(&f, "changes the answer").await;
        write(&dir, "base/src/lib.rs", "pub fn answer() -> u32 {\n    41\n}\n");
        f.merge(&task.id, None).await;
        let held = settled(&f, &task.id).await;
        assert_eq!(code(&held), Some(MergeBlockerCode::ChecksFailed), "{held:?}");
        assert_eq!(held.merge_check.unwrap().failed_tests, ["user agrees"]);
        let reports = store::list_artifacts(&f.state.db, Some(&task.id)).unwrap();
        assert!(reports[0].content.as_deref().unwrap().contains("agrees"));

        commit(&dir, "base/src/lib.rs", "pub fn answer() -> u32 {\n    40 + 2\n}\n");
        worker.forget_next.store(true, Ordering::SeqCst);
        let before = worker.exec_count();
        f.merge(&task.id, None).await;
        let merged = settled(&f, &task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(state_of(&merged), Some(MergeCheckState::Passed));
        assert!(worker.exec_count() >= before + 3, "the lost run starts again");
    })
    .await;
}

#[tokio::test]
async fn a_merge_waits_for_a_worker_without_blocking_others() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (_worker, url) = FakeWorker::start(&f).await;
        run_no_project_work(&f.state);
        let (waits, dir) = ready(&f, "waits").await;
        commit(&dir, "user/src/lib.rs", PASSING);
        let (hurried, dir) = ready(&f, "overridden").await;
        commit(&dir, "other/src/lib.rs", PASSING);

        for id in [&waits.id, &hurried.id] {
            f.merge(id, None).await;
            tokio::time::timeout(Duration::from_secs(20), async {
                while f.get(id).current_activity.as_deref() != Some("Waiting for a worker to test") {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the merge should wait");
        }
        let waiting = f.get(&waits.id);
        assert_eq!(waiting.status, OrchTaskStatus::Shipping);
        assert_eq!(state_of(&waiting), Some(MergeCheckState::Running));

        let (status, body) = f
            .merge(&hurried.id, Some(json!({ "override_checks": true })))
            .await;
        assert_eq!(status, 202, "{body}");
        let merged = settled(&f, &hurried.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(state_of(&merged), Some(MergeCheckState::Overridden));
        assert!(f.get(&waits.id).merged_at.is_none());

        pair(&f.state, &url);
        let merged = settled(&f, &waits.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(state_of(&merged), Some(MergeCheckState::Passed));
    })
    .await;
}

#[tokio::test]
async fn task_with_no_repo_id_uses_main_repo_checkout_on_real_worker() {
    within_deadline(async {
        let f = gated(RULES).await;
        let worker_data = f.tmp.join("worker-data");
        let worker_repo = f.tmp.join("worker-repo");
        std::fs::create_dir_all(&worker_data).unwrap();
        git(
            &f.tmp,
            &[
                "clone",
                "-q",
                "--no-local",
                &f.repo.to_string_lossy(),
                &worker_repo.to_string_lossy(),
            ],
        );

        let (addr, handle) = crate::worker::server::spawn_worker_server_for_test(
            worker_data,
            TOKEN.to_string(),
            false,
        )
        .await
        .unwrap();
        let url = format!("http://{addr}");

        let main_repo_id = f
            .state
            .db
            .get_project(&f.project_id)
            .unwrap()
            .unwrap()
            .main_repo()
            .unwrap()
            .repo_id
            .clone();
        assert_ne!(main_repo_id, f.project_id);

        let linked = f
            .client
            .put(format!("{url}/worker/repos/{main_repo_id}/path"))
            .bearer_auth(TOKEN)
            .json(&json!({ "path": worker_repo.to_string_lossy() }))
            .send()
            .await
            .unwrap();
        assert_eq!(linked.status(), StatusCode::OK);

        let head_sha = git(&f.repo, &["rev-parse", "HEAD"]);
        let without_repo_id = WorkerExecReq {
            exec_id: "exec_no_repo_id".to_string(),
            project_id: f.project_id.clone(),
            repo_id: None,
            repo_slug: "lifecyclerepo".to_string(),
            head_sha,
            script: "true".to_string(),
            timeout_secs: 30,
            ..Default::default()
        };
        let missed = f
            .client
            .post(format!("{url}/worker/exec"))
            .bearer_auth(TOKEN)
            .json(&without_repo_id)
            .send()
            .await
            .unwrap();
        assert_eq!(missed.status(), StatusCode::CONFLICT);
        let missed_body: serde_json::Value = missed.json().await.unwrap();
        assert_eq!(
            missed_body["error"],
            "This worker has no checkout of the repository"
        );

        pair(&f.state, &url);
        run_no_project_work(&f.state);

        let (task, dir) = ready(&f, "null repo_id test run").await;
        assert!(task.repo_id.is_none());
        std::fs::write(dir.join("probe.txt"), "from-hub\n").unwrap();

        let runner = super::test_runner::TaskTestRunner::default();
        runner
            .start_run(
                &f.state,
                &task,
                super::types::StartTaskTestRunReq {
                    command: Some("grep -q from-hub probe.txt".to_string()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(30), async {
            while runner.get_run(&task.id).is_some_and(|r| r.status != "exited") {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("remote test run should finish");
        assert_eq!(runner.get_run(&task.id).unwrap().exit_code, Some(0));

        handle.abort();
        f.state.db.delete_worker_node("mini").unwrap();

        let (fake_worker, fake_url) = FakeWorker::start(&f).await;
        pair(&f.state, &fake_url);
        let (ship_task, ship_dir) = ready(&f, "null repo_id ships").await;
        assert!(ship_task.repo_id.is_none());
        commit(&ship_dir, "user/src/lib.rs", PASSING);

        let (status, body) = f.merge(&ship_task.id, None).await;
        assert_eq!(status, 202, "{body}");

        let merged = settled(&f, &ship_task.id).await;
        assert!(merged.merged_at.is_some(), "{merged:?}");
        assert_eq!(state_of(&merged), Some(MergeCheckState::Passed));
        let execs = fake_worker.execs.lock().unwrap();
        assert!(!execs.is_empty());
        assert!(
            execs.iter().all(|req| req.repo_id.as_deref() == Some(main_repo_id.as_str())),
            "expected all WorkerExecReq to resolve main repo_id {main_repo_id}: {execs:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn triage_separates_regressions_from_preexisting_and_holds_clean_branch_until_main_fix_merges() {
    within_deadline(async {
        let f = gated(RULES).await;
        let (clean1, dir1) = ready(&f, "clean branch one").await;
        commit(&dir1, "user/src/extra1.rs", "");
        let (clean2, dir2) = ready(&f, "clean branch two").await;
        commit(&dir2, "user/src/extra2.rs", "");
        let (regressed, dir3) = ready(&f, "branch with regression").await;
        commit(
            &dir3,
            "user/src/lib.rs",
            "#[test]\nfn agrees() {\n    assert_eq!(base::answer(), 42);\n}\n\n#[test]\nfn branch_only_regression() {\n    assert_eq!(1, 2);\n}\n",
        );

        commit(&f.repo, "base/src/lib.rs", "pub fn answer() -> u32 {\n    7\n}\n");
        let broken_main = git(&f.repo, &["rev-parse", "HEAD"]);

        f.merge(&clean1.id, None).await;
        let held1 = settled(&f, &clean1.id).await;
        assert_eq!(code(&held1), Some(MergeBlockerCode::BaseBranchBroken));
        let check1 = held1.merge_check.clone().unwrap();
        assert_eq!(check1.fix_attempts, 0);
        assert_eq!(check1.failed_tests, ["user agrees"]);
        let fix_id = check1
            .fix_task_id
            .clone()
            .expect("main-fix task should be spawned");

        let fix_task = f.get(&fix_id);
        assert_eq!(
            fix_task.merge_priority,
            roger_protocol::MERGE_PRIORITY_MAIN_FIX
        );
        assert!(fix_task
            .work_key
            .as_deref()
            .is_some_and(|k| k.starts_with(super::base_health::MAIN_FIX_WORK_KEY_PREFIX)));
        let waits1 = super::waits::waits_of(&f.state.db, &clean1.id, super::waits::WaitRule::BaseFixed).unwrap();
        assert_eq!(waits1.len(), 1);
        assert_eq!(waits1[0].waits_for_id, fix_id);

        f.merge(&clean2.id, None).await;
        let held2 = settled(&f, &clean2.id).await;
        assert_eq!(code(&held2), Some(MergeBlockerCode::BaseBranchBroken));
        assert_eq!(held2.merge_check.as_ref().unwrap().fix_task_id.as_deref(), Some(fix_id.as_str()));
        assert_eq!(held2.merge_check.as_ref().unwrap().fix_attempts, 0);

        f.merge(&regressed.id, None).await;
        let held3 = settled(&f, &regressed.id).await;
        assert_eq!(code(&held3), Some(MergeBlockerCode::ChecksFailed));
        assert_eq!(
            held3.merge_check.as_ref().unwrap().failed_tests,
            ["user branch_only_regression"]
        );

        let fix_waited = f
            .wait_for(&fix_id, "main-fix turn finishes", |t| {
                !matches!(t.status, OrchTaskStatus::Running | OrchTaskStatus::Queued)
            })
            .await;
        let fix_wt = PathBuf::from(fix_waited.worktree_path.as_deref().unwrap());
        commit(&fix_wt, "base/src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n");
        f.set_status(&fix_id, OrchTaskStatus::ReadyToShip);
        f.merge(&fix_id, None).await;
        let merged_fix = settled(&f, &fix_id).await;
        assert!(merged_fix.merged_at.is_some(), "{merged_fix:?}");
        assert_ne!(git(&f.repo, &["rev-parse", "HEAD"]), broken_main);

        let merged1 = f
            .wait_for(&clean1.id, "clean1 auto-merges after main-fix", |t| {
                t.merged_at.is_some()
            })
            .await;
        assert_eq!(state_of(&merged1), Some(MergeCheckState::Passed));
        let merged2 = f
            .wait_for(&clean2.id, "clean2 auto-merges after main-fix", |t| {
                t.merged_at.is_some()
            })
            .await;
        assert_eq!(state_of(&merged2), Some(MergeCheckState::Passed));
    })
    .await;
}

#[tokio::test]
async fn merge_queue_orders_main_fix_first_then_smallest_crates_with_fifo_aging() {
    let f = fixture().await;
    let now = chrono::Utc::now();
    let now_ts = now.timestamp();
    let make = |title: &str, priority: i32, crate_count: usize, age_mins: i64| -> OrchTask {
        let task = store::create_task(
            &f.state.db,
            store::CreateOrchTaskParams {
                title: title.into(),
                goal: title.into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let queued_at = (now - chrono::Duration::minutes(age_mins)).to_rfc3339();
        let crates: Vec<String> = (0..crate_count).map(|i| format!("c{i}")).collect();
        store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                merge_queued: Some(true),
                merge_priority: Some(priority),
                merge_queued_at: Some(Some(queued_at)),
                merge_check: Some(Some(super::types::MergeCheck {
                    crates,
                    ..Default::default()
                })),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap()
    };

    let mut tasks = vec![
        make("big_new", roger_protocol::MERGE_PRIORITY_NORMAL, 12, 0),
        make("small_new", roger_protocol::MERGE_PRIORITY_NORMAL, 1, 0),
        make("big_old", roger_protocol::MERGE_PRIORITY_NORMAL, 12, 15),
        make("med_aged", roger_protocol::MERGE_PRIORITY_NORMAL, 4, 3),
        make("main_fix", roger_protocol::MERGE_PRIORITY_MAIN_FIX, 20, 0),
    ];

    super::merge_queue::sort_queued_merges(&mut tasks, now_ts);
    let order: Vec<&str> = tasks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(
        order,
        vec!["main_fix", "med_aged", "small_new", "big_old", "big_new"]
    );
}
