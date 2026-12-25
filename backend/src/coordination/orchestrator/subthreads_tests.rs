use super::lifecycle_tests::{commit_file, fixture, git, within_deadline, Fixture};
use super::media_snapshot;
use super::routes::reconcile_interrupted_tasks;
use super::store::{self, UpdateOrchTaskParams};
use super::types::{OrchDecision, OrchEvent, OrchTask, OrchTaskStatus};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

impl Fixture {
    fn release_path(&self, name: &str) -> PathBuf {
        self.tmp.join(format!("release-{name}"))
    }

    fn release(&self, name: &str) {
        std::fs::write(self.release_path(name), "").unwrap();
    }

    fn items(&self, names: &[&str]) -> Value {
        names
            .iter()
            .map(|name| {
                json!({
                    "title": name,
                    "prompt": format!("holdturn={}", self.release_path(name).display()),
                    "goal": format!("Make {name}"),
                    "agent_id": "mock",
                    "model": "mock-default",
                })
            })
            .collect()
    }

    async fn round(&self, names: &[&str]) -> (OrchTask, Vec<OrchTask>) {
        let (parent, _) = self.thread("Pick a card design", None).await;
        let out = self
            .tool(
                "orchestrator",
                "task_spawn_subthreads",
                json!({ "parent_task_id": parent.id, "items": self.items(names) }),
            )
            .await
            .unwrap();
        let subs = out["subthreads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| self.get(t["id"].as_str().unwrap()))
            .collect();
        (self.get(&parent.id), subs)
    }

    fn card(&self, parent_id: &str) -> Option<OrchDecision> {
        store::pending_results(&self.state.db, parent_id).unwrap()
    }

    async fn card_shown(&self, parent_id: &str) -> OrchDecision {
        self.wait_for(parent_id, "the results card", |t| {
            t.status == OrchTaskStatus::NeedsDecision
        })
        .await;
        self.card(parent_id).unwrap()
    }

    fn worktree(&self, id: &str) -> PathBuf {
        PathBuf::from(self.get(id).worktree_path.unwrap())
    }
}

fn turns(f: &Fixture, id: &str) -> usize {
    store::list_task_messages(&f.state.db, id)
        .unwrap()
        .iter()
        .filter(|m| m.role == "user")
        .count()
}

#[tokio::test]
async fn one_card_appears_when_all_have_finished_and_the_parent_carries_on_from_the_pick() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B", "C"]).await;
        assert_eq!(parent.status, OrchTaskStatus::Paused);
        assert_eq!(parent.unfinished_subthreads, 3);
        assert_eq!(parent.current_activity.as_deref(), Some("Waiting for 3 sub-threads"));
        for sub in &subs {
            assert_eq!(sub.base_branch, parent.branch);
            assert_ne!(sub.worktree_path, parent.worktree_path);
        }

        commit_file(&f.worktree(&subs[0].id), "a.txt", "a\n");
        commit_file(&f.worktree(&subs[1].id), "b.txt", "b\n");
        std::fs::write(f.worktree(&subs[1].id).join("uncommitted.txt"), "b\n").unwrap();
        let mock = f.worktree(&subs[1].id).join("mock.html");
        std::fs::write(&mock, "draft").unwrap();
        let mockup = store::create_artifact(
            &f.state.db,
            store::CreateOrchArtifactParams {
                task_id: subs[1].id.clone(),
                decision_id: None,
                kind: "mockup".into(),
                title: "B".into(),
                path: Some("mock.html".into()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();
        std::fs::write(&mock, "final").unwrap();
        f.release("A");
        f.release("B");
        for sub in &subs[..2] {
            f.wait_for(&sub.id, "a finished sub-thread", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        }
        assert_eq!(f.get(&parent.id).unfinished_subthreads, 1);
        assert_eq!(turns(&f, &parent.id), 0);
        assert!(f.card(&parent.id).is_none());

        f.release("C");
        let card = f.card_shown(&parent.id).await;
        let shown: Vec<_> = card.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(shown, ["A", "B", "C"]);
        assert_eq!(turns(&f, &parent.id), 1);
        assert_eq!(store::list_decisions(&f.state.db, None).unwrap().len(), 1);
        assert!(
            f.state.orchestrator.wakeup_queue.lock().await.events.is_empty(),
            "Roger is not woken while the parent handles its sub-threads"
        );

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/decisions/{}/continue", card.id),
                Some(json!({ "picked_ids": [subs[1].id], "note": "Make it blue" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["answer"], "Continue with B: Make it blue");
        let parent_dir = f.worktree(&parent.id);
        assert!(parent_dir.join("b.txt").exists());
        assert!(parent_dir.join("uncommitted.txt").exists());
        assert!(!parent_dir.join("a.txt").exists());
        let carried_on = f
            .wait_for(&parent.id, "the parent to carry on", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        assert_eq!(carried_on.unfinished_subthreads, 0);
        for sub in &subs {
            let closed = f.get(&sub.id);
            assert_eq!(closed.status, OrchTaskStatus::Completed);
            assert!(closed.acknowledged_at.is_some());
            assert_eq!(closed.base_branch.as_deref(), Some("main"));
        }
        assert!(f.worktree(&subs[0].id).join("a.txt").exists());
        assert!(f.get(&subs[1].id).worktree_path.is_none());
        let kept = media_snapshot::existing(&f.state.db, &mockup).unwrap();
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "final");
        assert!(f.card(&parent.id).is_none());

        let (status, _) = f.merge(&parent.id, None).await;
        assert_eq!(status, 200);
        assert!(f.repo.join("b.txt").exists());
    })
    .await;
}

#[tokio::test]
async fn show_now_presents_what_is_ready_and_the_rest_keeps_working() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["fast", "slow"]).await;
        let show = format!("/api/orchestrator/tasks/{}/show-results", parent.id);
        assert_eq!(f.post(&show, None).await.0, 409);

        f.release("fast");
        f.wait_for(&subs[0].id, "the fast one", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;
        assert_eq!(f.post(&show, None).await.0, 200);
        let card = f.card_shown(&parent.id).await;
        assert_eq!(card.options.len(), 2);
        assert!(f.state.orchestrator.is_task_active(&subs[1].id).await);

        let pick = |id: &str| json!({ "picked_ids": [id] });
        let path = format!("/api/orchestrator/decisions/{}/continue", card.id);
        assert_eq!(f.post(&path, Some(pick(&subs[1].id))).await.0, 409);
        assert_eq!(f.post(&path, Some(pick("otask_other"))).await.0, 400);
        assert_eq!(f.post(&path, Some(json!({ "picked_ids": [] }))).await.0, 400);

        f.release("slow");
        f.wait_for(&subs[1].id, "the slow one", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;
        assert_eq!(turns(&f, &parent.id), 1, "a late one joins the card quietly");
        assert_eq!(f.card(&parent.id).unwrap().id, card.id);
    })
    .await;
}

#[tokio::test]
async fn stopping_the_parent_stops_everything_until_it_is_resumed() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        let url = |action: &str| format!("/api/orchestrator/tasks/{}/{action}", parent.id);
        let (_, stopped) = f.post(&url("stop"), None).await;
        assert_eq!(stopped["waits_held"], true);
        for sub in &subs {
            assert_eq!(f.get(&sub.id).status, OrchTaskStatus::Paused);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        super::subthreads::sweep(&f.state).await;
        assert_eq!(f.get(&parent.id).status, OrchTaskStatus::Paused);
        assert_eq!(turns(&f, &parent.id), 0);

        f.release("A");
        f.release("B");
        let (status, resumed) = f.post(&url("resume"), None).await;
        assert_eq!(status, 200, "{resumed}");
        assert_eq!(resumed["waits_held"], false);
        f.card_shown(&parent.id).await;
        for sub in &subs {
            assert_eq!(turns(&f, &sub.id), 2);
        }
    })
    .await;
}

#[tokio::test]
async fn a_restart_does_not_start_the_parent_on_half_done_work() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        f.state.orchestrator.stop_active_task(&subs[0].id).await;
        f.set_status(&subs[0].id, OrchTaskStatus::Running);
        reconcile_interrupted_tasks(&f.state, &HashSet::new()).await;
        super::subthreads::sweep(&f.state).await;
        assert_eq!(f.get(&subs[0].id).status, OrchTaskStatus::Paused);
        let parent = f.get(&parent.id);
        assert!(parent.waits_held);
        assert_eq!(turns(&f, &parent.id), 0);
    })
    .await;
}

#[tokio::test]
async fn closing_the_card_keeps_the_work_and_deleting_the_parent_removes_everything() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        commit_file(&f.worktree(&subs[0].id), "a.txt", "a\n");
        f.release("A");
        f.release("B");
        let card = f.card_shown(&parent.id).await;
        let (status, _) = f
            .post(&format!("/api/orchestrator/decisions/{}/dismiss", card.id), None)
            .await;
        assert_eq!(status, 200);
        for id in [&parent.id, &subs[0].id, &subs[1].id] {
            let closed = f.get(id);
            assert_eq!(closed.status, OrchTaskStatus::Completed);
            assert!(closed.acknowledged_at.is_some());
        }
        assert!(f.worktree(&subs[0].id).join("a.txt").exists());

        let kept = f.worktree(&subs[0].id);
        let mut events = f.state.orchestrator.subscribe();
        let resp: Value = f
            .client
            .delete(format!("{}/api/orchestrator/tasks/{}", f.base, parent.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let deleted: HashSet<&str> = resp["deleted_ids"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            deleted,
            HashSet::from([parent.id.as_str(), &subs[0].id, &subs[1].id])
        );
        let mut announced = HashSet::new();
        while let Ok(event) = events.try_recv() {
            if let OrchEvent::TaskDeleted { task_id, .. } = event {
                announced.insert(task_id);
            }
        }
        assert_eq!(announced, deleted.iter().map(|id| id.to_string()).collect());
        assert!(!kept.exists());
        assert!(store::list_tasks(&f.state.db, None, None, None).unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn discarding_every_sub_thread_ends_the_wait() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        let resp = f
            .client
            .delete(format!("{}/api/orchestrator/tasks/{}", f.base, subs[0].id))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let parent = f.get(&parent.id);
        assert_eq!(parent.status, OrchTaskStatus::Paused);
        assert_eq!(
            parent.current_activity.as_deref(),
            Some("All its sub-threads were deleted")
        );
        assert!(f.card(&parent.id).is_none());
    })
    .await;
}

#[tokio::test]
async fn cancelling_the_parent_cancels_its_sub_threads() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        let (status, _) = f
            .post(&format!("/api/orchestrator/tasks/{}/cancel", parent.id), None)
            .await;
        assert_eq!(status, 200);
        for id in [&parent.id, &subs[0].id, &subs[1].id] {
            assert_eq!(f.get(id).status, OrchTaskStatus::Cancelled);
            assert!(!f.state.orchestrator.is_task_active(id).await);
        }
        assert_eq!(turns(&f, &parent.id), 0);
    })
    .await;
}

#[tokio::test]
async fn sub_threads_stay_inside_their_parent() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        let sub = subs[0].id.as_str();
        let (status, body) = f.merge(sub, None).await;
        assert_eq!(status, 409);
        assert_eq!(body["error"], super::subthreads::MERGE_REFUSAL);
        assert_eq!(f.merge(&parent.id, None).await.0, 409);

        let plan = json!({ "task_id": sub, "kind": "plan" });
        let nested = json!({ "task_id": sub, "items": f.items(&["nested"]) });
        let early = json!({ "task_id": parent.id, "summary": "Done" });
        for (tool, args, why) in [
            ("task_request_decision", plan, "its parent thread presents"),
            ("task_spawn_subthreads", nested, "can't start sub-threads"),
            ("task_complete", early, "still working"),
        ] {
            let err = f.tool("task-worker", tool, args).await.unwrap_err();
            assert!(err.contains(why), "{err}");
        }
        let too_many = f.items(&["1", "2", "3", "4", "5", "6", "7", "8"]);
        let err = f
            .tool(
                "task-worker",
                "task_spawn_subthreads",
                json!({ "task_id": parent.id, "items": too_many }),
            )
            .await
            .unwrap_err();
        assert!(err.contains("at most 8"), "{err}");
        assert_eq!(store::list_subthreads(&f.state.db, &parent.id).unwrap().len(), 1);
    })
    .await;
}

#[tokio::test]
async fn a_question_does_not_count_as_finished() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["asks", "done"]).await;
        f.tool(
            "task-worker",
            "task_request_decision",
            json!({ "task_id": subs[0].id, "question": "Which font?" }),
        )
        .await
        .unwrap();
        f.release("asks");
        f.release("done");
        f.wait_for(&subs[1].id, "the other one", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;
        f.wait_for(&subs[0].id, "the question", |t| {
            t.status == OrchTaskStatus::NeedsDecision
        })
        .await;
        super::subthreads::sweep(&f.state).await;
        assert_eq!(f.get(&parent.id).unfinished_subthreads, 1);
        assert!(f.card(&parent.id).is_none());
    })
    .await;
}

#[tokio::test]
async fn the_parent_presents_its_verdicts_and_can_ask_for_changes() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        f.release("A");
        f.release("B");
        let first = f.card_shown(&parent.id).await;
        let present = |id: &str| {
            json!({
                "task_id": parent.id, "kind": "results", "summary": "A is calmer.",
                "options": [{ "id": id, "description": "Calmer than [B](status:otask_gone)", "recommended": true }],
            })
        };
        let err = f
            .tool("task-worker", "task_request_decision", present("nope"))
            .await
            .unwrap_err();
        assert!(err.contains("not an open sub-thread"), "{err}");
        let shown = f
            .tool("task-worker", "task_request_decision", present(&subs[0].id))
            .await
            .unwrap();
        assert!(shown["status_warnings"][0].as_str().unwrap().contains("otask_gone"), "{shown}");
        let card = f.card(&parent.id).unwrap();
        assert_eq!(card.id, first.id, "the card is updated in place");
        assert_eq!(card.summary, "A is calmer.");
        assert_eq!(card.options.len(), 2);
        assert!(card.options[0].recommended && !card.options[1].recommended);

        let asked = f
            .tool(
                "task-worker",
                "task_send_subthread",
                json!({ "task_id": parent.id, "subthread_id": subs[1].id, "content": "Bigger" }),
            )
            .await;
        assert!(asked.is_ok(), "{asked:?}");
        f.wait_for(&parent.id, "the updated card", |t| {
            t.unfinished_subthreads == 0
                && t.status == OrchTaskStatus::NeedsDecision
                && turns(&f, &parent.id) == 2
        })
        .await;
        assert_eq!(f.card(&parent.id).unwrap().id, first.id);
    })
    .await;
}

#[tokio::test]
async fn existing_threads_can_be_grouped() {
    within_deadline(async {
        let f = fixture().await;
        let (a, a_dir) = f.thread("Mock A", None).await;
        commit_file(&a_dir, "a.txt", "a\n");
        f.set_status(&a.id, OrchTaskStatus::ReadyToShip);
        let (b, _) = f.thread("Mock B", None).await;
        f.set_status(&b.id, OrchTaskStatus::Completed);
        let (closed, _) = f.thread("Closed", None).await;
        f.patch(
            &closed.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                acknowledged_at: Some(Some(store::now_rfc3339())),
                ..Default::default()
            },
        );
        let group = |ids: Vec<&str>| {
            json!({ "title": "Mocks", "task_ids": ids })
        };
        let before = store::list_tasks(&f.state.db, None, None, None).unwrap().len();
        let err = f
            .tool("orchestrator", "task_group", group(vec![&a.id, &closed.id]))
            .await
            .unwrap_err();
        assert!(err.contains("already closed"), "{err}");
        assert_eq!(store::list_tasks(&f.state.db, None, None, None).unwrap().len(), before);

        let (parent, _) = f.thread("Mocks", None).await;
        f.tool(
            "orchestrator",
            "task_group",
            json!({ "parent_task_id": parent.id, "task_ids": [a.id, b.id] }),
        )
        .await
        .unwrap();
        let card = f.card_shown(&parent.id).await;
        assert_eq!(card.options.len(), 2);
        assert_eq!(f.get(&a.id).parent_task_id.as_deref(), Some(parent.id.as_str()));
    })
    .await;
}

#[tokio::test]
async fn a_missing_project_folder_is_refused_before_anything_is_created() {
    within_deadline(async {
        let f = fixture().await;
        std::fs::rename(&f.repo, f.tmp.join("moved")).unwrap();
        let err = f
            .tool(
                "orchestrator",
                "task_spawn_subthreads",
                json!({ "title": "Mocks", "project_id": f.project_id, "items": f.items(&["A"]) }),
            )
            .await
            .unwrap_err();
        assert!(err.contains("Project folder not found"), "{err}");
        assert!(store::list_tasks(&f.state.db, None, None, None).unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn carrying_on_with_a_closed_result_makes_it_its_own_thread() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        commit_file(&f.worktree(&subs[0].id), "a.txt", "a\n");
        f.release("A");
        let card = f.card_shown(&parent.id).await;
        f.post(&format!("/api/orchestrator/decisions/{}/dismiss", card.id), None)
            .await;
        let (status, _) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", subs[0].id),
                Some(json!({ "content": "Use this one after all" })),
            )
            .await;
        assert_eq!(status, 200);
        let own = f
            .wait_for(&subs[0].id, "its own review", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        assert_eq!(own.parent_task_id, None);
        assert_eq!(own.base_branch.as_deref(), Some("main"));
        assert_eq!(f.merge(&own.id, None).await.0, 200);
    })
    .await;
}

#[tokio::test]
async fn a_conflicting_pick_is_left_for_the_parents_agent() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        commit_file(&f.worktree(&subs[0].id), "shared.txt", "from A\n");
        let parent_dir = f.worktree(&parent.id);
        commit_file(&parent_dir, "shared.txt", "from the parent\n");
        f.release("A");
        let card = f.card_shown(&parent.id).await;
        let (status, _) = f
            .post(
                &format!("/api/orchestrator/decisions/{}/continue", card.id),
                Some(json!({ "picked_ids": [subs[0].id] })),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(read(&parent_dir.join("shared.txt")), "from the parent\n");
        assert!(git(&parent_dir, &["status", "--porcelain"]).is_empty());
        let told = store::list_task_messages(&f.state.db, &parent.id)
            .unwrap()
            .into_iter()
            .any(|m| m.content.contains("NOT merged from branch"));
        assert!(told);
        assert!(f.get(&subs[0].id).worktree_path.is_some());
    })
    .await;
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[tokio::test]
async fn a_parent_on_hold_presents_once_it_is_unblocked() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        let (blocker, _) = f.thread("Theme rework", None).await;
        f.blocked(&parent.id, &[&blocker.id]).await;
        let before = turns(&f, &parent.id);

        f.release("A");
        f.release("B");
        for sub in &subs {
            f.wait_for(&sub.id, "its result", |t| t.status == OrchTaskStatus::Completed)
                .await;
        }
        super::subthreads::sweep(&f.state).await;
        f.stays_quiet(&parent.id).await;
        assert!(f.card(&parent.id).is_none());
        let (status, _) = f
            .post(&format!("/api/orchestrator/tasks/{}/show-results", parent.id), None)
            .await;
        assert_eq!(status, 409);

        assert_eq!(f.unblock(&parent.id, None).await.0, 200);
        assert_eq!(f.card_shown(&parent.id).await.options.len(), 2);
        assert_eq!(turns(&f, &parent.id), before + 1);
    })
    .await;
}

#[tokio::test]
async fn an_unblocked_parent_still_waits_for_its_working_subthreads() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, _) = f.round(&["A"]).await;
        let (blocker, _) = f.thread("Theme rework", None).await;
        f.blocked(&parent.id, &[&blocker.id]).await;

        assert_eq!(f.unblock(&parent.id, None).await.0, 200);
        f.stays_quiet(&parent.id).await;
        assert_eq!(f.get(&parent.id).unfinished_subthreads, 1);

        f.release("A");
        assert_eq!(f.card_shown(&parent.id).await.options.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn holds_stay_outside_the_group() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        let (other, _) = f.thread("Theme rework", None).await;

        assert_eq!(f.block(&subs[0].id, &[&other.id], None).await.0, 409);
        assert_eq!(f.block(&parent.id, &[&subs[0].id], None).await.0, 409);
        assert_eq!(f.get(&parent.id).unfinished_subthreads, 1);

        let (held, _) = f.thread("Held thread", None).await;
        f.blocked(&held.id, &[&other.id]).await;
        let grouped = f
            .tool(
                "orchestrator",
                "task_group",
                json!({ "parent_task_id": parent.id, "task_ids": [held.id] }),
            )
            .await;
        assert!(grouped.unwrap_err().contains("is on hold"));
        f.release("A");
    })
    .await;
}

#[tokio::test]
async fn closing_a_round_releases_what_waited_for_its_subthreads() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        let (waiting, _) = f.thread("Uses the picked design", None).await;
        f.blocked(&waiting.id, &[&subs[0].id]).await;
        f.release("A");
        let card = f.card_shown(&parent.id).await;
        assert!(f.get(&waiting.id).is_blocked());

        let (status, body) = f
            .post(&format!("/api/orchestrator/decisions/{}/dismiss", card.id), None)
            .await;
        assert_eq!(status, 200, "{body}");
        let prompt = f.first_prompt(&waiting.id).await;
        assert!(prompt.contains("closed by the user"), "{prompt}");
        assert!(!f.get(&waiting.id).is_blocked());
    })
    .await;
}

fn cap(f: &Fixture, threads: u32) {
    f.state
        .db
        .patch_settings(crate::models::PatchSettingsReq {
            compute_max_concurrent_tasks: Some(threads),
            ..Default::default()
        })
        .unwrap();
}

#[tokio::test]
async fn a_queued_sub_thread_keeps_its_parent_waiting() {
    within_deadline(async {
        let f = fixture().await;
        cap(&f, 1);
        let (parent, subs) = f.round(&["A", "B"]).await;
        assert_eq!(subs[1].status, OrchTaskStatus::Queued);
        assert_eq!(parent.current_activity.as_deref(), Some("Waiting for 2 sub-threads"));

        f.release("A");
        f.wait_for(&subs[0].id, "the first one", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;
        super::subthreads::sweep(&f.state).await;
        assert_eq!(f.get(&parent.id).unfinished_subthreads, 1);
        assert!(f.card(&parent.id).is_none());

        assert!(super::ticket_manager::release_next_cap_queued(&f.state).await);
        f.release("B");
        assert_eq!(f.card_shown(&parent.id).await.options.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn sub_threads_start_once_their_parent_ends_its_turn() {
    within_deadline(async {
        let f = fixture().await;
        cap(&f, 1);
        let (parent, _) = f.thread("Pick a card design", None).await;
        f.open_turn(&parent.id, &format!("holdturn={}", f.release_path("parent").display()))
            .await;
        f.tool(
            "task-worker",
            "task_spawn_subthreads",
            json!({ "task_id": parent.id, "items": f.items(&["A"]) }),
        )
        .await
        .unwrap();
        let sub = store::list_subthreads(&f.state.db, &parent.id).unwrap().remove(0);
        assert_eq!(sub.status, OrchTaskStatus::Queued);
        assert!(!super::ticket_manager::release_next_cap_queued(&f.state).await);

        f.release("parent");
        f.wait_for(&parent.id, "the parent to rest", |t| {
            t.status == OrchTaskStatus::Paused
        })
        .await;
        assert!(super::ticket_manager::release_next_cap_queued(&f.state).await);
        f.release("A");
        assert_eq!(f.card_shown(&parent.id).await.options.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn feedback_on_a_results_card_clears_it_and_moves_the_parent_back_to_working() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        f.release("A");
        f.release("B");
        let first = f.card_shown(&parent.id).await;
        assert_eq!(f.get(&parent.id).status, OrchTaskStatus::NeedsDecision);

        let mut events = f.state.orchestrator.subscribe();
        let feedback = format!(
            "holdturn={}\nThese designs aren't the style I expected",
            f.release_path("rework-parent").display()
        );
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", parent.id),
                Some(json!({ "content": feedback })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "running");
        assert!(f.card(&parent.id).is_none());

        let old_card = store::get_decision(&f.state.db, &first.id).unwrap().unwrap();
        assert_eq!(old_card.status, "resolved");
        assert_eq!(old_card.outcome.as_deref(), Some("revise"));
        assert!(old_card
            .answer
            .as_deref()
            .unwrap_or_default()
            .contains("These designs aren't the style I expected"));

        let mut saw_resolved = false;
        let mut saw_running = false;
        while let Ok(event) = events.try_recv() {
            match event {
                OrchEvent::DecisionResolved { decision, .. } if decision.id == first.id => {
                    saw_resolved = true;
                }
                OrchEvent::TaskUpdated { task }
                    if task.id == parent.id && task.status == OrchTaskStatus::Running =>
                {
                    saw_running = true;
                }
                _ => {}
            }
        }
        assert!(saw_resolved, "expected DecisionResolved for stale results card");
        assert!(saw_running, "expected TaskUpdated(Running) for parent");

        f.tool(
            "task-worker",
            "task_send_subthread",
            json!({
                "task_id": parent.id,
                "subthread_id": subs[1].id,
                "content": format!("holdturn={}", f.release_path("rework-b").display()),
            }),
        )
        .await
        .unwrap();
        f.release("rework-parent");

        let waiting = f
            .wait_for(&parent.id, "parent waiting on reworked sub-thread", |t| {
                t.status == OrchTaskStatus::Paused && t.unfinished_subthreads == 1
            })
            .await;
        assert!(waiting.is_waiting_on_subthreads());
        assert!(f.card(&parent.id).is_none());

        f.release("rework-b");
        let second = f.card_shown(&parent.id).await;
        assert_ne!(second.id, first.id);
        assert_eq!(second.status, "pending");

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", parent.id),
                Some(json!({ "content": "Tighten the comparison summary" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "running");

        let third = f.card_shown(&parent.id).await;
        assert_ne!(third.id, second.id);
        let second_after = store::get_decision(&f.state.db, &second.id).unwrap().unwrap();
        assert_eq!(second_after.status, "resolved");
        assert_eq!(second_after.outcome.as_deref(), Some("revise"));
    })
    .await;
}
