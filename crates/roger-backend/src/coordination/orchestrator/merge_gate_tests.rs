use super::lifecycle_tests::{commit_file, fixture, git, Fixture};
use super::store::{self, UpdateOrchTaskParams};
use super::types::{MergeCheckState, OrchEvent, OrchTask, OrchTaskStatus};
use crate::workspace::affected_tests::MERGE_GATE_PATH;
use crate::workspace::git_diff::MergeBlockerCode;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

const RULES: &str = "selector = \"cargo\"\n\n[[paths]]\nmatch = [\"docs/**\", \"*.md\"]\ncrates = []\n";

const FAILING: &str = "#[test]\nfn stays_right() {\n    assert_eq!(1, 2);\n}\n";
const PASSING: &str = "#[test]\nfn stays_right() {}\n";

async fn within_deadline(test: impl std::future::Future<Output = ()>) {
    tokio::time::timeout(Duration::from_secs(150), Box::pin(test))
        .await
        .expect("merge gate test hung");
}

fn write(dir: &Path, name: &str, content: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn commit(dir: &Path, name: &str, content: &str) {
    write(dir, name, content);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", name]);
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}\n")
}

async fn gated(rules: &str) -> Fixture {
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

async fn ready(f: &Fixture, title: &str) -> (OrchTask, PathBuf) {
    let (task, dir) = f.thread(title, None).await;
    f.set_status(&task.id, OrchTaskStatus::ReadyToShip);
    (task, dir)
}

fn is_settled(task: &OrchTask) -> bool {
    task.merged_at.is_some() || task.merge_blocker.is_some()
}

async fn settled(f: &Fixture, id: &str) -> OrchTask {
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
        assert_eq!(code(&held), Some(MergeBlockerCode::ChecksFailed));
        assert_eq!(held.merge_check.unwrap().base_sha, main);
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
