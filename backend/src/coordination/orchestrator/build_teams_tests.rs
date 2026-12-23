use super::bus::resolve_orchestrator_build_agent_and_model;
use super::lifecycle_tests::{commit_file, fixture, git, within_deadline, Fixture};
use super::store::{self, CreateOrchDecisionParams, UpdateOrchTaskParams};
use super::subthreads;
use super::types::{OrchTask, OrchTaskStatus};
use crate::models::UpsertAgentReq;
use crate::runtime::agent_registry::resolve_mock_acp_binary;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MIXED: &str = "orchestrator:opus-high+gemini-helium-high";

async fn mock_engines() -> Fixture {
    let f = fixture().await;
    let command = resolve_mock_acp_binary()
        .expect("run `cargo build --bin clankers-mock-acp` first")
        .to_string_lossy()
        .to_string();
    for id in ["claude", "agy"] {
        f.state
            .agents
            .upsert(UpsertAgentReq {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                transport: "acp".into(),
                command: command.clone(),
                args: Vec::new(),
                env: Default::default(),
                default_model: "mock-default".into(),
                enabled: true,
            })
            .unwrap();
    }
    f
}

async fn lead(f: &Fixture, model: &str) -> (OrchTask, PathBuf) {
    let (task, dir) = f.thread("Checkout rework", None).await;
    f.patch(
        &task.id,
        UpdateOrchTaskParams {
            agent_id: Some("claude".into()),
            model: Some(model.into()),
            ..Default::default()
        },
    );
    (f.get(&task.id), dir)
}

fn holding(f: &Fixture, name: &str) -> Value {
    let release = f.tmp.join(format!("release-{name}"));
    json!({ "title": name, "prompt": format!("holdturn={}", release.display()) })
}

fn release(f: &Fixture, name: &str) {
    std::fs::write(f.tmp.join(format!("release-{name}")), "").unwrap();
}

async fn run_writers(f: &Fixture, id: &str, items: Vec<Value>) -> Result<Vec<OrchTask>, String> {
    let out = f
        .tool(
            "task-worker",
            "task_run_writers",
            json!({ "task_id": id, "items": items }),
        )
        .await?;
    Ok(out["writers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| f.get(t["id"].as_str().unwrap()))
        .collect())
}

fn worktree(f: &Fixture, id: &str) -> PathBuf {
    PathBuf::from(f.get(id).worktree_path.unwrap())
}

fn prompts(f: &Fixture, id: &str) -> Vec<String> {
    store::list_task_messages(&f.state.db, id)
        .unwrap()
        .into_iter()
        .filter(|m| m.role == "user")
        .map(|m| m.content)
        .collect()
}

async fn finished(f: &Fixture, id: &str) -> OrchTask {
    f.wait_for(id, "a finished writer", |t| subthreads::is_finished(t.status))
        .await
}

async fn carried_on(f: &Fixture, id: &str) -> String {
    f.wait_for(id, "the lead to carry on", |t| {
        !prompts(f, id).is_empty() && subthreads::is_finished(t.status)
    })
    .await;
    assert_eq!(prompts(f, id).len(), 1);
    assert!(store::list_decisions(&f.state.db, None).unwrap().is_empty());
    prompts(f, id).remove(0)
}

fn clean(dir: &Path) -> bool {
    git(dir, &["status", "--porcelain"]).is_empty()
}

#[tokio::test]
async fn writers_are_refused_when_they_cannot_run() {
    within_deadline(async {
        let f = mock_engines().await;
        let (same_engine, _) = lead(&f, "orchestrator:opus-high+sonnet-high").await;
        let err = run_writers(&f, &same_engine.id, vec![holding(&f, "A")])
            .await
            .unwrap_err();
        assert!(err.contains("different engines"), "{err}");

        let (parent, dir) = lead(&f, MIXED).await;
        std::fs::write(dir.join("half.txt"), "uncommitted\n").unwrap();
        let err = run_writers(&f, &parent.id, vec![holding(&f, "A")])
            .await
            .unwrap_err();
        assert!(err.contains("Commit your changes first"), "{err}");
        std::fs::remove_file(dir.join("half.txt")).unwrap();

        let err = run_writers(&f, &parent.id, Vec::new()).await.unwrap_err();
        assert!(err.contains("at least 1"), "{err}");

        let mut option = holding(&f, "option");
        option["agent_id"] = json!("mock");
        option["model"] = json!("mock-default");
        f.tool(
            "task-worker",
            "task_spawn_subthreads",
            json!({ "task_id": parent.id, "items": [option] }),
        )
        .await
        .unwrap();
        let err = run_writers(&f, &parent.id, vec![holding(&f, "A")])
            .await
            .unwrap_err();
        assert!(err.contains("open sub-threads"), "{err}");
        assert_eq!(store::list_subthreads(&f.state.db, &parent.id).unwrap().len(), 1);
        release(&f, "option");
    })
    .await;
}

#[tokio::test]
async fn a_mixed_round_merges_every_writer_and_resumes_the_lead() {
    within_deadline(async {
        let f = mock_engines().await;
        let (parent, dir) = lead(&f, MIXED).await;
        let writers = run_writers(&f, &parent.id, vec![holding(&f, "A"), holding(&f, "B")])
            .await
            .unwrap();
        for writer in &writers {
            assert_eq!(writer.agent_id, "agy");
            assert_eq!(writer.model, "gemini-helium-high");
            assert_eq!(writer.task_class.as_deref(), Some("writer"));
            assert_eq!(writer.work_stage, "building");
            assert_eq!(writer.base_branch, parent.branch);
            let told = subthreads::context_block(&f.state.db, writer).unwrap().unwrap();
            assert!(told.contains("You are a writer on a build led by “Checkout rework”"));
        }
        let resting = f.get(&parent.id);
        assert_eq!(resting.status, OrchTaskStatus::Paused);
        assert_eq!(resting.current_activity.as_deref(), Some("Waiting for 2 writers"));
        let told = subthreads::context_block(&f.state.db, &resting).unwrap().unwrap();
        assert!(told.starts_with("### Your Writers"), "{told}");
        assert!(!told.contains("card"), "{told}");

        let (status, body) = f
            .post(&format!("/api/orchestrator/tasks/{}/show-results", parent.id), None)
            .await;
        assert_eq!(status, 409);
        assert_eq!(body["error"], super::build_teams::WRITERS_WORKING);
        for (tool, args) in [
            ("task_request_decision", json!({ "task_id": parent.id, "kind": "results" })),
            (
                "task_spawn_subthreads",
                json!({ "task_id": parent.id, "items": [holding(&f, "C")] }),
            ),
            ("task_run_writers", json!({ "task_id": parent.id, "items": [holding(&f, "C")] })),
        ] {
            f.tool("task-worker", tool, args).await.unwrap_err();
        }
        assert_eq!(store::list_subthreads(&f.state.db, &parent.id).unwrap().len(), 2);

        commit_file(&worktree(&f, &writers[0].id), "a.txt", "a\n");
        std::fs::write(worktree(&f, &writers[1].id).join("b.txt"), "b\n").unwrap();
        release(&f, "A");
        finished(&f, &writers[0].id).await;
        assert!(prompts(&f, &parent.id).is_empty());
        release(&f, "B");

        let prompt = carried_on(&f, &parent.id).await;
        assert!(prompt.starts_with("Your writers have finished:"), "{prompt}");
        assert_eq!(prompt.matches("merged into this thread's branch").count(), 2, "{prompt}");
        assert!(dir.join("a.txt").exists() && dir.join("b.txt").exists());
        assert!(clean(&dir));
        assert_eq!(f.get(&parent.id).unfinished_subthreads, 0);
        for writer in &writers {
            let closed = f
                .wait_for(&writer.id, "a closed writer", |t| {
                    t.acknowledged_at.is_some() && t.worktree_path.is_none()
                })
                .await;
            assert_eq!(closed.status, OrchTaskStatus::Completed);
        }
    })
    .await;
}

#[tokio::test]
async fn a_mixed_round_can_run_more_than_four_writers_when_slices_justify_it() {
    within_deadline(async {
        let f = mock_engines().await;
        let (parent, dir) = lead(&f, MIXED).await;
        let names = ["A", "B", "C", "D", "E"];
        let items = names.iter().map(|name| holding(&f, name)).collect();
        let writers = run_writers(&f, &parent.id, items).await.unwrap();
        assert_eq!(writers.len(), 5);
        for (writer, name) in writers.iter().zip(names) {
            commit_file(&worktree(&f, &writer.id), &format!("{name}.txt"), &format!("{name}\n"));
            release(&f, name);
        }
        let prompt = carried_on(&f, &parent.id).await;
        assert_eq!(prompt.matches("merged into this thread's branch").count(), 5, "{prompt}");
        for name in names {
            assert!(dir.join(format!("{name}.txt")).exists());
        }
    })
    .await;
}

#[tokio::test]
async fn a_conflicting_writer_is_left_for_the_lead() {
    within_deadline(async {
        let f = mock_engines().await;
        let (parent, dir) = lead(&f, MIXED).await;
        let writers = run_writers(&f, &parent.id, vec![holding(&f, "A"), holding(&f, "B")])
            .await
            .unwrap();
        commit_file(&worktree(&f, &writers[0].id), "shared.txt", "from A\n");
        commit_file(&worktree(&f, &writers[1].id), "b.txt", "b\n");
        commit_file(&dir, "shared.txt", "from the lead\n");
        release(&f, "A");
        release(&f, "B");

        let prompt = carried_on(&f, &parent.id).await;
        assert!(prompt.contains("NOT merged from branch"), "{prompt}");
        assert_eq!(std::fs::read_to_string(dir.join("shared.txt")).unwrap(), "from the lead\n");
        assert!(dir.join("b.txt").exists());
        assert!(clean(&dir));
        assert!(f.get(&writers[0].id).worktree_path.is_some());
    })
    .await;
}

#[tokio::test]
async fn a_failed_writers_branch_is_not_merged() {
    within_deadline(async {
        let f = mock_engines().await;
        let (parent, dir) = lead(&f, MIXED).await;
        let broken = json!({ "title": "B", "prompt": "trigger_transient_error" });
        let writers = run_writers(&f, &parent.id, vec![holding(&f, "A"), broken])
            .await
            .unwrap();
        let failed = finished(&f, &writers[1].id).await;
        assert_eq!(failed.status, OrchTaskStatus::Failed);
        commit_file(&worktree(&f, &failed.id), "b.txt", "half done\n");
        commit_file(&worktree(&f, &writers[0].id), "a.txt", "a\n");
        release(&f, "A");

        let prompt = carried_on(&f, &parent.id).await;
        let branch = failed.branch.unwrap();
        assert!(prompt.contains("**B** (task_id:") && prompt.contains("): failed"), "{prompt}");
        assert!(
            prompt.contains(&format!("NOT merged. Its unfinished work is on branch `{branch}`")),
            "{prompt}"
        );
        assert!(dir.join("a.txt").exists());
        assert!(!dir.join("b.txt").exists());
        assert!(worktree(&f, &failed.id).join("b.txt").exists());
    })
    .await;
}

#[tokio::test]
async fn a_round_that_cannot_claim_the_worktree_is_collected_later() {
    within_deadline(async {
        let f = mock_engines().await;
        let (parent, dir) = lead(&f, MIXED).await;
        let writers = run_writers(&f, &parent.id, vec![holding(&f, "A")])
            .await
            .unwrap();
        assert!(f.state.orchestrator.try_claim_active_merge(&parent.id).await);
        commit_file(&worktree(&f, &writers[0].id), "a.txt", "a\n");
        release(&f, "A");
        finished(&f, &writers[0].id).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(prompts(&f, &parent.id).is_empty());
        assert!(subthreads::is_waiting(&f.state.db, &parent.id).unwrap());

        f.state.orchestrator.release_active_merge(&parent.id).await;
        subthreads::sweep(&f.state).await;
        carried_on(&f, &parent.id).await;
        assert!(dir.join("a.txt").exists());
    })
    .await;
}

#[tokio::test]
async fn approving_a_plan_with_a_team_runs_it_on_the_leads_engine() {
    within_deadline(async {
        let f = mock_engines().await;
        let (task, _) = f.thread("Planned", None).await;
        let decision = store::create_decision(
            &f.state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan".into(),
                question: "Build it?".into(),
                ..Default::default()
            },
        )
        .unwrap();
        f.tool(
            "orchestrator",
            "task_decide",
            json!({ "decision_id": decision.id, "action": "approve", "model": MIXED, "resume": false }),
        )
        .await
        .unwrap();
        let task = f.get(&task.id);
        assert_eq!((task.agent_id.as_str(), task.model.as_str()), ("claude", MIXED));
    })
    .await;
}

#[tokio::test]
async fn a_direct_build_under_a_team_setting_goes_to_its_writer() {
    within_deadline(async {
        let f = fixture().await;
        let mut settings = f.state.db.get_settings().unwrap();
        settings.orchestration_build_agent = "claude".into();
        settings.orchestration_build_model = MIXED.into();
        f.state.db.save_settings(&settings).unwrap();
        assert_eq!(
            resolve_orchestrator_build_agent_and_model(&f.state.db),
            ("agy".to_string(), "gemini-helium-high".to_string())
        );
    })
    .await;
}
