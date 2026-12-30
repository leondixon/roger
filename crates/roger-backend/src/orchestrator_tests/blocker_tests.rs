//! Threads on hold for other threads: what holds them, what lets them go, and what they do next.

use super::blockers;
use super::lifecycle_fixture::{commit_file, fixture, git, within_deadline, Fixture};
use super::restart_resume::claim_interrupted_threads;
use super::reconcile_interrupted_tasks;
use super::store::{self, CreateOrchDecisionParams, UpdateOrchTaskParams};
use super::thread_proposals::{parse_thread_proposal_block, persist_parsed_proposals, ParsedProposal};
use super::types::{OrchTask, OrchTaskStatus};
use crate::db::Database;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

impl Fixture {
    pub(super) async fn block(&self, id: &str, blockers: &[&str], note: Option<&str>) -> (u16, Value) {
        self.post(
            &format!("/api/orchestrator/tasks/{id}/blockers"),
            Some(json!({ "blocker_task_ids": blockers, "note": note })),
        )
        .await
    }

    pub(super) async fn blocked(&self, id: &str, blockers: &[&str]) {
        let (status, body) = self.block(id, blockers, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(self.get(id).is_blocked());
    }

    pub(super) async fn unblock(&self, id: &str, blockers: Option<&[&str]>) -> (u16, Value) {
        self.post(
            &format!("/api/orchestrator/tasks/{id}/unblock"),
            Some(json!({ "blocker_task_ids": blockers })),
        )
        .await
    }

    fn waiting_for(&self, id: &str) -> Vec<String> {
        self.get(id).waiting_for().map(|b| b.task_id.clone()).collect()
    }

    fn outcome(&self, id: &str, blocker_id: &str) -> Option<String> {
        self.get(id)
            .blocked_by
            .into_iter()
            .find(|b| b.task_id == blocker_id)
            .and_then(|b| b.outcome)
    }

    pub(super) fn prompts(&self, id: &str) -> Vec<String> {
        store::list_task_messages(&self.state.db, id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content)
            .collect()
    }

    fn plan_card(&self, id: &str) -> String {
        let decision = store::create_decision(
            &self.state.db,
            CreateOrchDecisionParams {
                task_id: id.into(),
                kind: Some("plan".into()),
                title: "README and demo video".into(),
                question: "Approve?".into(),
                ..Default::default()
            },
        )
        .unwrap();
        self.set_status(id, OrchTaskStatus::NeedsDecision);
        decision.id
    }

    pub(super) async fn tool(&self, role: &str, name: &str, args: Value) -> Result<Value, String> {
        let resp: Value = self
            .client
            .post(format!("{}/mcp/orchestrator?role={role}", self.base))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap().to_string();
        if resp["result"]["isError"] == true {
            return Err(text);
        }
        Ok(serde_json::from_str(&text).unwrap())
    }

    pub(super) async fn first_prompt(&self, id: &str) -> String {
        self.wait_for(id, "its first prompt", |_| !self.prompts(id).is_empty())
            .await;
        self.prompts(id).remove(0)
    }

    /// Long enough for a wrongly started turn to store its prompt.
    pub(super) async fn stays_quiet(&self, id: &str) {
        let before = self.prompts(id).len();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(self.prompts(id).len(), before, "{id} must not start");
        assert!(!self.state.orchestrator.is_task_active(id).await);
    }
}

#[tokio::test]
async fn a_card_returns_once_every_blocker_is_merged_closed_cancelled_or_discarded() {
    within_deadline(async {
        let f = fixture().await;
        let card = f.bare_thread("README and demo video", Some("plan"));
        let decision = f.plan_card(&card.id);
        let (merged, wt) = f.thread("mock one", None).await;
        commit_file(&wt, "mock.txt", "mock\n");
        f.set_status(&merged.id, OrchTaskStatus::ReadyToShip);
        let closed = f.bare_thread("mock two", None);
        f.set_status(&closed.id, OrchTaskStatus::Completed);
        let cancelled = f.bare_thread("mock three", None);
        let discarded = f.bare_thread("mock four", None);
        let failing = f.bare_thread("mock five", None);
        f.blocked(
            &card.id,
            &[&merged.id, &closed.id, &cancelled.id, &discarded.id, &failing.id],
        )
        .await;

        let (status, body) = f.merge(&merged.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(f.accept(&closed.id, None).await.0, 200);
        let path = format!("/api/orchestrator/tasks/{}/cancel", cancelled.id);
        assert_eq!(f.post(&path, None).await.0, 200);
        let deleted = f
            .client
            .delete(format!("{}/api/orchestrator/tasks/{}", f.base, discarded.id))
            .send()
            .await
            .unwrap();
        assert!(deleted.status().is_success());

        for (id, outcome) in [
            (&merged.id, "merged"),
            (&closed.id, "closed"),
            (&cancelled.id, "cancelled"),
            (&discarded.id, "discarded"),
        ] {
            assert_eq!(f.outcome(&card.id, id).as_deref(), Some(outcome));
        }
        let kept = f.get(&card.id);
        assert!(kept.blocked_by.iter().any(|b| b.title == "mock four"));

        for open in [
            OrchTaskStatus::Failed,
            OrchTaskStatus::Testing,
            OrchTaskStatus::ReadyToShip,
            OrchTaskStatus::Completed,
        ] {
            f.set_status(&failing.id, open);
            blockers::sweep(&f.state, false).await;
            assert_eq!(f.waiting_for(&card.id), std::slice::from_ref(&failing.id), "{open:?}");
        }

        assert_eq!(f.accept(&failing.id, None).await.0, 200);
        let back = f.get(&card.id);
        assert!(!back.is_blocked());
        assert_eq!(back.status, OrchTaskStatus::NeedsDecision);
        assert_eq!(back.blocked_by.len(), 5);
        f.stays_quiet(&card.id).await;
        let decision = store::get_decision(&f.state.db, &decision).unwrap().unwrap();
        assert_eq!(decision.status, "pending");
    })
    .await;
}

#[tokio::test]
async fn loops_and_ended_threads_are_refused_and_add_nothing() {
    within_deadline(async {
        let f = fixture().await;
        let [a, b, c, free, done] =
            ["alpha", "beta", "gamma", "free", "done"].map(|t| f.bare_thread(t, None));
        f.set_status(&done.id, OrchTaskStatus::Cancelled);
        f.blocked(&a.id, &[&b.id]).await;
        f.blocked(&b.id, &[&c.id]).await;

        for (id, blocker, says) in [
            (&c, &c, "itself"),
            (&b, &a, "alpha"),
            (&c, &a, "alpha"),
            (&c, &done, "already cancelled"),
        ] {
            let before = f.waiting_for(&id.id);
            let (status, body) = f.block(&id.id, &[&free.id, &blocker.id], None).await;
            assert_eq!(status, 409, "{body}");
            assert!(body["error"].as_str().unwrap().contains(says), "{body}");
            assert_eq!(f.waiting_for(&id.id), before);
        }
        assert_eq!(f.block(&c.id, &["otask_missing"], None).await.0, 404);
        assert_eq!(f.block(&c.id, &[" "], None).await.0, 400);
        assert_eq!(f.block(&done.id, &[&free.id], None).await.0, 409);
        assert!(f.get(&c.id).blocked_by.is_empty());
    })
    .await;
}

#[tokio::test]
async fn nothing_starts_answers_or_merges_a_blocked_thread() {
    within_deadline(async {
        let f = fixture().await;
        let blocker = f.bare_thread("mock", None);
        let (task, wt) = f.thread("held", None).await;
        commit_file(&wt, "held.txt", "held\n");
        let decision = f.plan_card(&task.id);
        f.blocked(&task.id, &[&blocker.id]).await;

        let base = format!("/api/orchestrator/tasks/{}", task.id);
        for (path, body) in [
            (format!("{base}/send"), Some(json!({ "content": "go" }))),
            (format!("{base}/resume"), None),
            (format!("{base}/merge"), None),
            (
                format!("/api/orchestrator/decisions/{decision}/resolve"),
                Some(json!({ "action": "approve" })),
            ),
        ] {
            let (status, reply) = f.post(&path, body).await;
            assert_eq!(status, 409, "{path}: {reply}");
            assert!(reply["error"].as_str().unwrap().contains("“mock”"), "{reply}");
        }
        let started =
            super::runner::spawn_task_turn(f.state.clone(), task.id.clone(), "go".into()).await;
        assert!(started.unwrap_err().contains("blocked"));
        assert!(!f.on_main("held.txt"));
        assert!(f.prompts(&task.id).is_empty());
        let decision = store::get_decision(&f.state.db, &decision).unwrap().unwrap();
        assert_eq!(decision.status, "pending");
    })
    .await;
}

#[tokio::test]
async fn a_paused_thread_starts_with_the_results_and_the_note() {
    within_deadline(async {
        let f = fixture().await;
        let blocker = f.bare_thread("mock", None);
        f.patch(
            &blocker.id,
            UpdateOrchTaskParams {
                latest_summary: Some("Chose the ring layout".into()),
                ..Default::default()
            },
        );
        let other = f.bare_thread("second mock", None);
        let task = f.bare_thread("readme", None);
        f.set_status(&task.id, OrchTaskStatus::Paused);
        f.blocked(&task.id, &[&blocker.id]).await;
        let (status, _) = f
            .block(&task.id, &[&other.id], Some("Use the new screenshots"))
            .await;
        assert_eq!(status, 200);

        assert_eq!(f.unblock(&task.id, Some(&[&other.id])).await.0, 200);
        f.stays_quiet(&task.id).await;
        assert_eq!(f.waiting_for(&task.id), std::slice::from_ref(&blocker.id));

        f.set_status(&blocker.id, OrchTaskStatus::Completed);
        assert_eq!(f.accept(&blocker.id, None).await.0, 200);
        let prompt = f.first_prompt(&task.id).await;
        for part in [
            "“mock”",
            "closed by the user without a merge",
            "Result: Chose the ring layout",
            "“second mock”",
            "possibly still open",
            "Use the new screenshots",
        ] {
            assert!(prompt.contains(part), "missing {part:?} in {prompt}");
        }
        let task = f.get(&task.id);
        assert!(task.blocked_by.is_empty());
        assert_eq!(task.block_note, None);
        assert_eq!(f.prompts(&task.id).len(), 1);
    })
    .await;
}

#[tokio::test]
async fn a_thread_spawned_on_hold_starts_from_the_merged_work() {
    within_deadline(async {
        let f = fixture().await;
        let (blocker, wt) = f.thread("mock", None).await;
        commit_file(&wt, "mock.txt", "mock\n");
        f.set_status(&blocker.id, OrchTaskStatus::ReadyToShip);

        let spawn = |ids: Value| {
            json!({
                "title": "Write the README",
                "prompt": "Document the mock",
                "project_id": f.project_id,
                "agent_id": "mock",
                "model": "mock-default",
                "blocked_by": ids,
                "block_note": "After the mock"
            })
        };
        let threads = store::list_tasks(&f.state.db, None, None, None).unwrap().len();
        let refused = f.tool("orchestrator", "task_spawn", spawn(json!(["otask_missing"]))).await;
        assert!(refused.unwrap_err().contains("not found"));
        assert_eq!(
            store::list_tasks(&f.state.db, None, None, None).unwrap().len(),
            threads
        );

        let reply = f
            .tool("orchestrator", "task_spawn", spawn(json!([blocker.id])))
            .await
            .unwrap();
        assert_eq!((&reply["blocked"], &reply["started"]), (&json!(true), &json!(false)));
        let id = reply["task"]["id"].as_str().unwrap().to_string();
        assert!(f.get(&id).worktree_path.is_none());

        reconcile_interrupted_tasks(&f.state, &HashSet::new()).await;
        assert_eq!(f.get(&id).status, OrchTaskStatus::Queued);
        assert!(f.get(&id).is_blocked());

        let (status, body) = f.merge(&blocker.id, None).await;
        assert_eq!(status, 200, "{body}");
        let prompt = f.first_prompt(&id).await;
        assert!(prompt.starts_with("Document the mock"), "{prompt}");
        assert!(prompt.contains("After the mock") && prompt.contains("): merged"));
        assert!(!prompt.contains("git rebase"), "{prompt}");
        let worktree = f.get(&id).worktree_path.unwrap();
        assert!(Path::new(&worktree).join("mock.txt").exists());
    })
    .await;
}

#[tokio::test]
async fn only_an_unchanged_worktree_moves_to_the_new_base() {
    within_deadline(async {
        let f = fixture().await;
        f.state
            .db
            .patch_settings(crate::models::PatchSettingsReq {
                compute_caps_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();
        let (blocker, wt) = f.thread("mock", None).await;
        commit_file(&wt, "mock.txt", "mock\n");
        f.set_status(&blocker.id, OrchTaskStatus::ReadyToShip);
        let (clean, clean_wt) = f.thread("clean", None).await;
        let (committed, committed_wt) = f.thread("committed", None).await;
        commit_file(&committed_wt, "own.txt", "own\n");
        let (dirty, dirty_wt) = f.thread("dirty", None).await;
        std::fs::write(dirty_wt.join("draft.txt"), "draft\n").unwrap();
        let heads = [&committed_wt, &dirty_wt].map(|wt| git(wt, &["rev-parse", "HEAD"]));
        for task in [&clean, &committed, &dirty] {
            f.set_status(&task.id, OrchTaskStatus::Paused);
            f.blocked(&task.id, &[&blocker.id]).await;
        }

        assert_eq!(f.merge(&blocker.id, None).await.0, 200);

        assert!(!f.first_prompt(&clean.id).await.contains("git rebase"));
        assert!(clean_wt.join("mock.txt").exists());
        for task in [&committed, &dirty] {
            assert!(f.first_prompt(&task.id).await.contains("git rebase main"));
        }
        let after = [&committed_wt, &dirty_wt].map(|wt| git(wt, &["rev-parse", "HEAD"]));
        assert_eq!(after, heads);
        assert!(dirty_wt.join("draft.txt").exists());
    })
    .await;
}

#[tokio::test]
async fn a_running_turn_finishes_and_its_queued_merge_is_dropped() {
    within_deadline(async {
        let f = fixture().await;
        let blocker = f.bare_thread("mock", None);
        let (task, wt) = f.thread("busy", None).await;
        commit_file(&wt, "busy.txt", "busy\n");
        let release = f.tmp.join("release-busy");
        f.open_turn(&task.id, &format!("holdturn={}", release.display())).await;
        assert_eq!(f.merge(&task.id, None).await.0, 202);
        assert!(f.get(&task.id).merge_queued);

        f.blocked(&task.id, &[&blocker.id]).await;
        assert!(!f.get(&task.id).merge_queued);
        assert!(f.state.orchestrator.is_task_active(&task.id).await);

        std::fs::write(&release, "").unwrap();
        let ended = f
            .wait_for(&task.id, "the turn to end", |t| t.status != OrchTaskStatus::Running)
            .await;
        assert!(ended.is_blocked());
        assert!(!f.on_main("busy.txt"));

        assert_eq!(f.unblock(&task.id, None).await.0, 200);
        f.stays_quiet(&task.id).await;
        assert_eq!(f.get(&task.id).status, ended.status);
    })
    .await;
}

#[tokio::test]
async fn a_worker_can_only_hold_its_own_thread_and_stops_there() {
    within_deadline(async {
        let f = fixture().await;
        let blocker = f.bare_thread("mock", None);
        let task = f.bare_thread("readme", None);
        let release = f.tmp.join("release-worker");
        f.open_turn(&task.id, &format!("holdturn={}", release.display())).await;
        let reply = f
            .tool(
                "task-worker",
                "task_block",
                json!({ "task_id": task.id, "blocked_by": [blocker.id], "note": "Then finish" }),
            )
            .await
            .unwrap();
        assert_eq!(reply["blocked"], true);
        std::fs::write(&release, "").unwrap();
        let held = f.wait_for(&task.id, "the turn to end", |t| t.is_blocked()).await;
        assert_eq!(held.status, OrchTaskStatus::Paused);

        f.set_status(&blocker.id, OrchTaskStatus::Completed);
        assert_eq!(f.accept(&blocker.id, None).await.0, 200);
        f.wait_for(&task.id, "the next turn", |_| f.prompts(&task.id).len() == 2)
            .await;
        assert!(f.prompts(&task.id)[1].contains("Then finish"));

        let other = f.bare_thread("someone else's", None);
        let token = f.state.session_tokens.mint(&task.id, "mock", "/tmp").token;
        let resp: Value = f
            .client
            .post(format!("{}/mcp/orchestrator?role=task-worker", f.base))
            .bearer_auth(token)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "task_block",
                    "arguments": { "task_id": other.id, "blocked_by": [task.id] }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["result"]["isError"], true, "{resp}");
        assert!(f.get(&other.id).blocked_by.is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_restart_keeps_holds_and_catches_up_on_missed_endings() {
    within_deadline(async {
        let f = fixture().await;
        let [open, ended] = ["open", "ended"].map(|t| f.bare_thread(t, None));
        let [held, cut_off, free] = ["held", "cut off", "free"].map(|t| f.bare_thread(t, None));
        f.set_status(&held.id, OrchTaskStatus::Paused);
        f.blocked(&held.id, &[&open.id, &ended.id]).await;
        f.blocked(&cut_off.id, &[&open.id]).await;
        f.set_status(&cut_off.id, OrchTaskStatus::Running);
        f.set_status(&free.id, OrchTaskStatus::Paused);
        f.blocked(&free.id, &[&ended.id]).await;
        f.set_status(&ended.id, OrchTaskStatus::Cancelled);

        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
        assert!(claimed.ids.is_empty(), "{:?}", claimed.ids);
        reconcile_interrupted_tasks(&f.state, &HashSet::new()).await;
        assert_eq!(f.get(&cut_off.id).status, OrchTaskStatus::Paused);

        blockers::sweep(&f.state, true).await;
        assert!(f.first_prompt(&free.id).await.contains("): cancelled"));
        assert_eq!(f.waiting_for(&held.id), std::slice::from_ref(&open.id));
        f.stays_quiet(&held.id).await;
        f.stays_quiet(&cut_off.id).await;
    })
    .await;
}

#[tokio::test]
async fn a_released_thread_that_never_started_starts_after_a_restart() {
    within_deadline(async {
        let f = fixture().await;
        let blocker = f.bare_thread("mock", None);
        let task = f.bare_thread("readme", None);
        store::hold_prompt(&f.state.db, &task.id, "Write it").unwrap();
        f.blocked(&task.id, &[&blocker.id]).await;
        // The app stopped between the release and the start.
        super::waits::remove_waits(&f.state.db, &task.id, None, super::waits::WaitRule::Settled)
            .unwrap();
        blockers::sweep(&f.state, false).await;
        f.stays_quiet(&task.id).await;

        blockers::sweep(&f.state, true).await;
        assert!(f.first_prompt(&task.id).await.starts_with("Write it"));
    })
    .await;
}

#[tokio::test]
async fn ending_a_blocked_thread_ends_its_hold_and_frees_what_waits_for_it() {
    within_deadline(async {
        let f = fixture().await;
        let [first, middle, last] = ["first", "middle", "last"].map(|t| f.bare_thread(t, None));
        f.plan_card(&last.id);
        f.blocked(&middle.id, &[&first.id]).await;
        f.blocked(&last.id, &[&middle.id]).await;
        let path = format!("/api/orchestrator/tasks/{}/cancel", middle.id);
        assert_eq!(f.post(&path, None).await.0, 200);
        assert!(f.get(&middle.id).blocked_by.is_empty());
        let last: OrchTask = f.get(&last.id);
        assert!(!last.is_blocked());
        assert_eq!(last.status, OrchTaskStatus::NeedsDecision);
        f.stays_quiet(&middle.id).await;
    })
    .await;
}

#[tokio::test]
async fn existing_databases_pick_up_the_hold_columns() {
    let f = fixture().await;
    let id = f.bare_thread("old", None).id;
    f.state
        .db
        .with_conn(|conn| {
            conn.execute_batch(
                "ALTER TABLE orch_tasks DROP COLUMN block_note;
                 ALTER TABLE orch_tasks DROP COLUMN held_prompt;
                 DROP TABLE orch_task_waits;",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    let reopened = Database::open(&f.tmp.join("data")).unwrap();
    let task = store::get_task(&reopened, &id).unwrap().unwrap();
    assert!(task.blocked_by.is_empty() && task.block_note.is_none());
    assert_eq!(store::held_prompt(&reopened, &id).unwrap(), None);
}

#[tokio::test]
async fn linear_and_thread_blockers_must_both_clear_and_set_kind() {
    within_deadline(async {
        let f = fixture().await;
        let thread_blocker = f.bare_thread("first", None);
        let task = f.bare_thread("second", None);
        f.set_status(&task.id, OrchTaskStatus::Paused);
        f.blocked(&task.id, &[&thread_blocker.id]).await;

        blockers::block_linear(
            &f.state,
            &task.id,
            &[("eng-42".to_string(), "ENG-42: Auth API".to_string())],
            Some("Linear dependency: waits for ENG-42"),
        )
        .await
        .unwrap();

        let loaded = f.get(&task.id);
        let thread_entry = loaded
            .blocked_by
            .iter()
            .find(|b| b.task_id == thread_blocker.id)
            .unwrap();
        let linear_entry = loaded
            .blocked_by
            .iter()
            .find(|b| b.task_id == "ENG-42")
            .unwrap();
        assert_eq!(thread_entry.kind, "thread");
        assert!(!thread_entry.is_linear());
        assert_eq!(linear_entry.kind, "linear");
        assert!(linear_entry.is_linear());
        assert_eq!(linear_entry.title, "ENG-42: Auth API");

        let refusal = blockers::refusal(&loaded).unwrap();
        assert!(refusal.contains("Start anyway"), "{refusal}");

        assert_eq!(
            f.post(
                &format!("/api/orchestrator/tasks/{}/cancel", thread_blocker.id),
                None,
            )
            .await
            .0,
            200
        );
        let after_thread = f.get(&task.id);
        assert!(after_thread.is_blocked());
        assert_eq!(f.waiting_for(&task.id), ["ENG-42"]);
        let linear_only_refusal = blockers::refusal(&after_thread).unwrap();
        assert!(linear_only_refusal.contains("Linear"), "{linear_only_refusal}");
        f.stays_quiet(&task.id).await;

        let freed = super::waits::release_linear_wait(
            &f.state.db,
            &task.id,
            "eng-42",
            "completed",
        )
        .unwrap();
        assert!(freed);
        let section = blockers::prompt_section(&f.state, &f.get(&task.id))
            .await
            .unwrap()
            .unwrap();
        assert!(section.contains("completed in Linear"), "{section}");
        blockers::release(&f.state, &task.id);
        let prompt = f.first_prompt(&task.id).await;
        assert!(prompt.contains("completed in Linear"), "{prompt}");
        assert!(f.get(&task.id).blocked_by.is_empty());
    })
    .await;
}

#[tokio::test]
async fn start_anyway_unblock_clears_linear_waits_and_merge_releases_linear_key() {
    within_deadline(async {
        let f = fixture().await;
        let (merged, wt) = f.thread("ENG-100: Core", None).await;
        commit_file(&wt, "core.txt", "core\n");
        f.state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE orch_tasks SET work_key = 'ENG-100' WHERE id = ?1",
                    rusqlite::params![merged.id],
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            })
            .unwrap();
        f.set_status(&merged.id, OrchTaskStatus::ReadyToShip);

        let waiter_a = f.bare_thread("ENG-101: Waiter A", None);
        f.set_status(&waiter_a.id, OrchTaskStatus::Paused);
        blockers::block_linear(
            &f.state,
            &waiter_a.id,
            &[("ENG-100".to_string(), "ENG-100: Core".to_string())],
            None,
        )
        .await
        .unwrap();

        let waiter_b = f.bare_thread("ENG-102: Waiter B", None);
        f.set_status(&waiter_b.id, OrchTaskStatus::Paused);
        blockers::block_linear(
            &f.state,
            &waiter_b.id,
            &[("ENG-999".to_string(), "ENG-999: External".to_string())],
            None,
        )
        .await
        .unwrap();

        let (status, body) = f.merge(&merged.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(!f.get(&waiter_a.id).is_blocked());
        let prompt_a = f.first_prompt(&waiter_a.id).await;
        assert!(prompt_a.contains("merged in Roger"), "{prompt_a}");

        assert!(f.get(&waiter_b.id).is_blocked());
        assert_eq!(f.unblock(&waiter_b.id, None).await.0, 200);
        assert!(!f.get(&waiter_b.id).is_blocked());
        let prompt_b = f.first_prompt(&waiter_b.id).await;
        assert!(prompt_b.contains("ENG-999"), "{prompt_b}");
        assert!(f.get(&waiter_b.id).blocked_by.is_empty());
    })
    .await;
}

#[tokio::test]
async fn sweep_linear_waits_is_noop_when_empty() {
    let f = fixture().await;
    super::linear_blockers::sweep_linear_waits(&f.state).await;
}

impl Fixture {
    fn proposal(&self, blocked_by: Value) -> String {
        let block = json!({ "title": "Shut down", "prompt": "Shut it down", "blocked_by": blocked_by });
        let parsed = parse_thread_proposal_block(&block.to_string()).unwrap();
        persist_parsed_proposals(
            &self.state,
            "standalone",
            "chat",
            "message",
            None,
            vec![ParsedProposal::NewThread(parsed)],
        )
        .remove(0)
        .id
    }

    async fn start(&self, proposal: &str) -> (u16, Value) {
        self.post(&format!("/api/orchestrator/thread-proposals/{proposal}/start"), None)
            .await
    }

    async fn start_held(&self, proposal: &str) -> String {
        let (status, body) = self.start(proposal).await;
        assert_eq!(status, 200, "{body}");
        body["task"]["id"].as_str().unwrap().to_string()
    }

    fn ended(&self, id: &str) -> Vec<Option<String>> {
        self.get(id).waiting_for().map(|b| b.ended.clone()).collect()
    }
}

#[tokio::test]
async fn a_proposed_thread_starts_only_once_every_blocker_is_merged() {
    within_deadline(async {
        let f = fixture().await;
        let (first, wt) = f.thread("seed to map", None).await;
        commit_file(&wt, "map.txt", "map\n");
        f.set_status(&first.id, OrchTaskStatus::ReadyToShip);
        let (second, wt) = f.thread("renderer", None).await;
        commit_file(&wt, "render.txt", "render\n");
        f.set_status(&second.id, OrchTaskStatus::ReadyToShip);

        let held = f.start_held(&f.proposal(json!([first.id, second.id]))).await;
        assert!(f.get(&held).blocked_by.iter().all(|b| b.require_merge));
        assert_eq!(f.ended(&held), [None, None]);
        f.stays_quiet(&held).await;

        let (status, body) = f.merge(&first.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.get(&held).is_blocked());
        f.stays_quiet(&held).await;

        let (status, body) = f.merge(&second.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.first_prompt(&held).await.starts_with("Shut it down"));

        let late = f.start_held(&f.proposal(json!(first.id))).await;
        assert!(f.get(&late).blocked_by.is_empty());
        assert!(f.first_prompt(&late).await.contains("Shut it down"));
    })
    .await;
}

#[tokio::test]
async fn a_proposed_thread_stays_on_hold_when_its_blocker_ends_without_a_merge() {
    within_deadline(async {
        let f = fixture().await;
        let [closed, cancelled, discarded] =
            ["closed", "cancelled", "discarded"].map(|t| f.bare_thread(t, None));
        f.set_status(&closed.id, OrchTaskStatus::Completed);
        let cards = [&closed, &cancelled, &discarded].map(|b| f.proposal(json!([b.id])));
        let mut held = Vec::new();
        for card in &cards[..2] {
            held.push(f.start_held(card).await);
        }

        assert_eq!(f.accept(&closed.id, None).await.0, 200);
        let path = format!("/api/orchestrator/tasks/{}/cancel", cancelled.id);
        assert_eq!(f.post(&path, None).await.0, 200);
        let deleted = f
            .client
            .delete(format!("{}/api/orchestrator/tasks/{}", f.base, discarded.id))
            .send()
            .await
            .unwrap();
        assert!(deleted.status().is_success());
        held.push(f.start_held(&cards[2]).await);

        blockers::sweep(&f.state, true).await;
        for (id, ended) in held.iter().zip(["closed", "cancelled", "discarded"]) {
            assert_eq!(f.ended(id), [Some(ended.to_string())]);
            assert!(f.get(id).is_blocked());
            f.stays_quiet(id).await;
        }

        let (status, body) = f.unblock(&held[0], None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.first_prompt(&held[0]).await.starts_with("Shut it down"));
    })
    .await;
}

#[tokio::test]
async fn a_proposal_naming_no_thread_cannot_start_until_the_blocker_is_removed() {
    within_deadline(async {
        let f = fixture().await;
        let card = f.proposal(json!(["AOES-999"]));
        let (status, body) = f.start(&card).await;
        assert_eq!(status, 400, "{body}");
        assert!(body.to_string().contains("AOES-999"), "{body}");

        let patched = f
            .client
            .patch(format!("{}/api/orchestrator/thread-proposals/{card}", f.base))
            .json(&json!({ "blocked_by": [] }))
            .send()
            .await
            .unwrap();
        assert!(patched.status().is_success());
        let started = f.start_held(&card).await;
        assert!(f.get(&started).blocked_by.is_empty());
    })
    .await;
}
