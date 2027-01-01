use super::lifecycle_fixture::{commit_file, fixture, git, within_deadline, Fixture};
use super::media_snapshot;
use super::reconcile_interrupted_tasks;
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

#[tokio::test]
async fn requesting_plan_or_decision_supersedes_pending_results_card_and_rest_parent_keeps_it() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, _subs) = f.round(&["A", "B"]).await;
        f.release("A");
        f.release("B");
        let results_card = f.card_shown(&parent.id).await;

        let mut events = f.state.orchestrator.subscribe();
        let out = f
            .tool(
                "task-worker",
                "task_request_decision",
                json!({
                    "task_id": parent.id,
                    "kind": "plan",
                    "title": "Build Plan",
                    "summary": "Implement based on B",
                    "artifacts": [{ "kind": "spec", "title": "Plan", "content": "# Plan\nShip B." }],
                }),
            )
            .await
            .unwrap();
        let plan_id = out["decision"]["id"].as_str().unwrap().to_string();

        let old_results = store::get_decision(&f.state.db, &results_card.id)
            .unwrap()
            .unwrap();
        assert_eq!(old_results.status, "resolved");
        assert_eq!(old_results.outcome.as_deref(), Some("revise"));
        assert_eq!(old_results.answer.as_deref(), Some("Superseded by plan card"));

        let mut order: Vec<&str> = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                OrchEvent::DecisionResolved { decision, .. } if decision.id == results_card.id => {
                    order.push("resolved_results");
                }
                OrchEvent::DecisionRequested { decision, .. } if decision.id == plan_id => {
                    order.push("requested_plan");
                }
                _ => {}
            }
        }
        assert_eq!(order, vec!["resolved_results", "requested_plan"]);

        let pending: Vec<_> = store::list_decisions(&f.state.db, Some(&parent.id))
            .unwrap()
            .into_iter()
            .filter(|d| d.status == "pending")
            .collect();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, plan_id);
        assert_eq!(pending[0].kind, "plan");
        assert!(f.card(&parent.id).is_none());

        let rested = super::subthreads::rest_parent(&f.state, &parent.id, None)
            .await
            .unwrap();
        assert!(rested.is_none());
        assert!(f.card(&parent.id).is_none());
        assert_eq!(
            store::get_decision(&f.state.db, &plan_id).unwrap().unwrap().status,
            "pending"
        );

        let (parent2, _subs2) = f.round(&["X", "Y"]).await;
        f.release("X");
        f.release("Y");
        let results2 = f.card_shown(&parent2.id).await;

        let mut events2 = f.state.orchestrator.subscribe();
        let out2 = f
            .tool(
                "task-worker",
                "task_request_decision",
                json!({
                    "task_id": parent2.id,
                    "kind": "decision",
                    "question": "Which API style?",
                    "options": [{ "id": "rest", "label": "REST" }],
                }),
            )
            .await
            .unwrap();
        let dec_id = out2["decision"]["id"].as_str().unwrap().to_string();

        let old_results2 = store::get_decision(&f.state.db, &results2.id)
            .unwrap()
            .unwrap();
        assert_eq!(old_results2.status, "resolved");
        assert_eq!(old_results2.outcome.as_deref(), Some("revise"));
        assert_eq!(
            old_results2.answer.as_deref(),
            Some("Superseded by decision card")
        );

        let mut order2: Vec<&str> = Vec::new();
        while let Ok(event) = events2.try_recv() {
            match event {
                OrchEvent::DecisionResolved { decision, .. } if decision.id == results2.id => {
                    order2.push("resolved_results");
                }
                OrchEvent::DecisionRequested { decision, .. } if decision.id == dec_id => {
                    order2.push("requested_decision");
                }
                _ => {}
            }
        }
        assert_eq!(order2, vec!["resolved_results", "requested_decision"]);

        let rested2 = super::subthreads::rest_parent(&f.state, &parent2.id, None)
            .await
            .unwrap();
        assert!(rested2.is_none());
        assert!(f.card(&parent2.id).is_none());
        assert_eq!(
            store::get_decision(&f.state.db, &dec_id).unwrap().unwrap().status,
            "pending"
        );
    })
    .await;
}

#[tokio::test]
async fn approving_plan_after_results_closes_subthreads_and_settles_on_task_complete() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        f.release("A");
        f.release("B");
        f.card_shown(&parent.id).await;

        let out = f
            .tool(
                "task-worker",
                "task_request_decision",
                json!({
                    "task_id": parent.id,
                    "kind": "plan",
                    "title": "Build Plan",
                    "summary": "Implement the chosen direction",
                    "artifacts": [{ "kind": "spec", "title": "Plan", "content": "# Plan\nImplement." }],
                }),
            )
            .await
            .unwrap();
        let plan_id = out["decision"]["id"].as_str().unwrap().to_string();

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/decisions/{plan_id}/resolve"),
                Some(json!({
                    "action": "approve",
                    "answer": format!("holdturn={}\nApproved", f.release_path("plan-build").display()),
                })),
            )
            .await;
        assert_eq!(status, 200, "{body}");

        assert!(super::subthreads::open_subthreads(&f.state.db, &parent.id)
            .unwrap()
            .is_empty());
        for sub in &subs {
            let closed = f.get(&sub.id);
            assert_eq!(closed.status, OrchTaskStatus::Completed);
            assert!(closed.acknowledged_at.is_some());
        }

        commit_file(&f.worktree(&parent.id), "impl.txt", "done\n");
        let done = f
            .tool(
                "task-worker",
                "task_complete",
                json!({ "task_id": parent.id, "summary": "Built from approved plan" }),
            )
            .await;
        assert!(done.is_ok(), "{done:?}");
        f.release("plan-build");

        let settled = f
            .wait_for(&parent.id, "parent to reach ReadyToShip", |t| {
                t.status == OrchTaskStatus::ReadyToShip
            })
            .await;
        assert_eq!(settled.unfinished_subthreads, 0);
        assert!(f.card(&parent.id).is_none());
    })
    .await;
}

#[tokio::test]
async fn task_complete_is_allowed_after_results_feedback_but_refused_before_any_transition() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A"]).await;
        f.release("A");
        f.card_shown(&parent.id).await;

        let premature = f
            .tool(
                "task-worker",
                "task_complete",
                json!({ "task_id": parent.id, "summary": "Early finish" }),
            )
            .await
            .unwrap_err();
        assert!(premature.contains("has not picked"), "{premature}");

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", parent.id),
                Some(json!({
                    "content": format!(
                        "holdturn={}\nJust wrap up with a summary",
                        f.release_path("feedback-complete").display()
                    )
                })),
            )
            .await;
        assert_eq!(status, 200, "{body}");

        let ctx = super::subthreads::context_block(&f.state.db, &f.get(&parent.id))
            .unwrap()
            .unwrap();
        assert!(ctx.contains("task_complete"), "{ctx}");
        assert!(ctx.contains("kind: \"plan\""), "{ctx}");

        let completed = f
            .tool(
                "task-worker",
                "task_complete",
                json!({ "task_id": parent.id, "summary": "Wrapped up after results feedback" }),
            )
            .await;
        assert!(completed.is_ok(), "{completed:?}");
        assert!(super::subthreads::open_subthreads(&f.state.db, &parent.id)
            .unwrap()
            .is_empty());
        assert!(f.get(&subs[0].id).acknowledged_at.is_some());

        f.release("feedback-complete");
        let settled = f
            .wait_for(&parent.id, "parent to complete", |t| {
                t.status == OrchTaskStatus::Completed
            })
            .await;
        assert_eq!(settled.unfinished_subthreads, 0);
        assert!(f.card(&parent.id).is_none());
    })
    .await;
}

#[tokio::test]
async fn continue_results_with_plan_mode_supports_picked_and_empty_picks_and_rejects_invalid_mode() {
    within_deadline(async {
        let f = fixture().await;
        let (parent, subs) = f.round(&["A", "B"]).await;
        commit_file(&f.worktree(&subs[1].id), "b.txt", "from B\n");
        f.release("A");
        f.release("B");
        let card = f.card_shown(&parent.id).await;

        let continue_url = format!("/api/orchestrator/decisions/{}/continue", card.id);
        let (bad_status, bad_body) = f
            .post(
                &continue_url,
                Some(json!({ "picked_ids": [subs[1].id], "mode": "bogus" })),
            )
            .await;
        assert_eq!(bad_status, 400, "{bad_body}");
        assert!(
            bad_body["error"]
                .as_str()
                .unwrap_or_default()
                .contains("Invalid continue mode"),
            "{bad_body}"
        );

        let (status, body) = f
            .post(
                &continue_url,
                Some(json!({
                    "picked_ids": [subs[1].id],
                    "mode": "plan",
                    "note": format!(
                        "holdturn={}\nPlan the rollout",
                        f.release_path("plan-with-pick").display()
                    ),
                })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(
            body["answer"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Plan with B:"),
            "{body}"
        );
        assert!(f.worktree(&parent.id).join("b.txt").exists());
        assert!(super::subthreads::open_subthreads(&f.state.db, &parent.id)
            .unwrap()
            .is_empty());

        let plan_prompt = store::list_task_messages(&f.state.db, &parent.id)
            .unwrap()
            .into_iter()
            .rev()
            .find(|m| m.role == "user")
            .unwrap()
            .content;
        assert!(plan_prompt.contains("Stay read-only"), "{plan_prompt}");
        assert!(plan_prompt.contains("task_get_subthread"), "{plan_prompt}");
        assert!(plan_prompt.contains("kind: \"plan\""), "{plan_prompt}");

        let plan_out = f
            .tool(
                "task-worker",
                "task_request_decision",
                json!({
                    "task_id": parent.id,
                    "kind": "plan",
                    "title": "Rollout Plan",
                    "summary": "Roll out B",
                    "artifacts": [{ "kind": "spec", "title": "Rollout", "content": "# Plan\nShip B." }],
                }),
            )
            .await
            .unwrap();
        let plan_id = plan_out["decision"]["id"].as_str().unwrap().to_string();
        f.release("plan-with-pick");
        f.wait_for(&parent.id, "parent waiting on plan card", |t| {
            t.status == OrchTaskStatus::NeedsDecision
        })
        .await;

        let (approve_status, approve_body) = f
            .post(
                &format!("/api/orchestrator/decisions/{plan_id}/resolve"),
                Some(json!({
                    "action": "approve",
                    "answer": format!("holdturn={}\nGo", f.release_path("build-after-plan").display()),
                })),
            )
            .await;
        assert_eq!(approve_status, 200, "{approve_body}");
        f.tool(
            "task-worker",
            "task_complete",
            json!({ "task_id": parent.id, "summary": "Completed from plan" }),
        )
        .await
        .unwrap();
        f.release("build-after-plan");
        f.wait_for(&parent.id, "parent to reach ReadyToShip", |t| {
            t.status == OrchTaskStatus::ReadyToShip
        })
        .await;

        let (parent2, _subs2) = f.round(&["P", "Q"]).await;
        f.release("P");
        f.release("Q");
        let card2 = f.card_shown(&parent2.id).await;

        let (status2, body2) = f
            .post(
                &format!("/api/orchestrator/decisions/{}/continue", card2.id),
                Some(json!({
                    "picked_ids": [],
                    "mode": "plan",
                    "note": format!(
                        "holdturn={}\nSynthesize both",
                        f.release_path("plan-empty-picks").display()
                    ),
                })),
            )
            .await;
        assert_eq!(status2, 200, "{body2}");
        assert!(
            body2["answer"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Plan from results:"),
            "{body2}"
        );
        assert!(super::subthreads::open_subthreads(&f.state.db, &parent2.id)
            .unwrap()
            .is_empty());

        let plan_prompt2 = store::list_task_messages(&f.state.db, &parent2.id)
            .unwrap()
            .into_iter()
            .rev()
            .find(|m| m.role == "user")
            .unwrap()
            .content;
        assert!(plan_prompt2.contains("Stay read-only"), "{plan_prompt2}");
        assert!(plan_prompt2.contains("kind: \"plan\""), "{plan_prompt2}");

        let plan_out2 = f
            .tool(
                "task-worker",
                "task_request_decision",
                json!({
                    "task_id": parent2.id,
                    "kind": "plan",
                    "title": "Synthesized Plan",
                    "summary": "Combine P and Q",
                    "artifacts": [{ "kind": "spec", "title": "Spec", "content": "# Plan\nCombine." }],
                }),
            )
            .await
            .unwrap();
        let plan_id2 = plan_out2["decision"]["id"].as_str().unwrap().to_string();
        f.release("plan-empty-picks");
        f.wait_for(&parent2.id, "parent2 waiting on plan card", |t| {
            t.status == OrchTaskStatus::NeedsDecision
        })
        .await;

        let (approve_status2, approve_body2) = f
            .post(
                &format!("/api/orchestrator/decisions/{plan_id2}/resolve"),
                Some(json!({
                    "action": "approve",
                    "answer": format!("holdturn={}\nGo", f.release_path("build-after-plan2").display()),
                })),
            )
            .await;
        assert_eq!(approve_status2, 200, "{approve_body2}");
        f.tool(
            "task-worker",
            "task_complete",
            json!({ "task_id": parent2.id, "summary": "Completed synthesized plan" }),
        )
        .await
        .unwrap();
        f.release("build-after-plan2");
        f.wait_for(&parent2.id, "parent2 to complete", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;
    })
    .await;
}

mod excluded_machine {
    use super::*;
    use crate::models::excluded_node_refusal;
    use crate::worker::protocol::{
        WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerTelemetry,
    };

    const WORKER_ID: &str = "node_studio";
    const WORKER_NAME: &str = "Studio";

    fn add_worker(f: &Fixture) {
        f.state
            .db
            .insert_worker_node(&WorkerNodeRecord {
                id: WORKER_ID.into(),
                worker_id: None,
                moved_to_hub: None,
                name: WORKER_NAME.into(),
                tailscale_url: "http://100.64.0.10:47822".into(),
                token_secret_key: format!("worker_token_{WORKER_ID}"),
                enabled: true,
                auto_sync_configs: false,
                no_project_work: false,
                routing_priority: 100,
                max_slots_override: None,
                status: WorkerNodeStatus::Online,
                capabilities: WorkerCapabilities::default(),
                telemetry: WorkerTelemetry::default(),
                synced_config_hash: None,
                synced_config_at: None,
                last_seen_at: None,
                last_error: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                updated_at: "2026-01-01T00:00:00Z".into(),
            })
            .unwrap();
    }

    async fn post(f: &Fixture, path: &str, body: Value) -> (u16, String) {
        let resp = f
            .client
            .post(format!("{}{path}", f.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        (resp.status().as_u16(), resp.text().await.unwrap())
    }

    fn exclude(f: &Fixture, nodes: &[&str]) {
        let mut settings = f.state.db.get_settings().unwrap();
        settings.node_routing_excluded_nodes = nodes.iter().map(|n| n.to_string()).collect();
        f.state.db.save_settings(&settings).unwrap();
    }

    #[tokio::test]
    async fn explicit_picks_of_an_excluded_machine_are_refused_and_auto_stays_allowed() {
        within_deadline(async {
            let f = fixture().await;
            f.enable_hub().await;
            add_worker(&f);
            exclude(&f, &[WORKER_ID, "local"]);
            let (task, _) = f.thread("Pick a machine", None).await;

            let (status, body) = post(&f, &format!("/api/orchestrator/tasks/{}/node", task.id), json!({ "requested_node_id": WORKER_ID })).await;
            assert_eq!(status, 409, "{body}");
            assert!(body.contains(&excluded_node_refusal(WORKER_NAME)), "{body}");

            let (status, body) = post(&f, &format!("/api/orchestrator/tasks/{}/node", task.id), json!({ "requested_node_id": "local" })).await;
            assert_eq!(status, 409, "{body}");
            assert!(body.contains(&excluded_node_refusal("This Mac")), "{body}");
            assert_eq!(f.get(&task.id).requested_node_id, None);

            let (status, _) = post(&f, &format!("/api/orchestrator/tasks/{}/node", task.id), json!({ "requested_node_id": "auto" })).await;
            assert_eq!(status, 200);

            let (status, _) = post(&f, &format!("/api/orchestrator/tasks/{}/send", task.id), json!({ "content": "hello", "requested_node_id": WORKER_ID })).await;
            assert_eq!(status, 409);
            assert_eq!(f.get(&task.id).requested_node_id, None);

            let err = f
                .tool(
                    "orchestrator",
                    "task_spawn",
                    json!({
                        "title": "Run on the excluded machine",
                        "prompt": "hi",
                        "requested_node_id": WORKER_ID,
                    }),
                )
                .await
                .unwrap_err();
            assert!(err.contains(&excluded_node_refusal(WORKER_NAME)), "{err}");
        })
        .await;
    }

    #[tokio::test]
    async fn follow_up_on_a_thread_saved_to_an_excluded_machine_is_refused_until_it_moves() {
        within_deadline(async {
            let f = fixture().await;
            f.enable_hub().await;
            add_worker(&f);
            let (task, _) = f.thread("Saved to Studio", None).await;
            f.patch(
                &task.id,
                UpdateOrchTaskParams {
                    node_id: Some(Some(WORKER_ID.into())),
                    requested_node_id: Some(Some(WORKER_ID.into())),
                    ..Default::default()
                },
            );
            exclude(&f, &[WORKER_ID]);

            let (status, body) = post(&f, &format!("/api/orchestrator/tasks/{}/send", task.id), json!({ "content": "keep going" })).await;
            assert_eq!(status, 409, "{body}");
            assert!(body.contains(&excluded_node_refusal(WORKER_NAME)), "{body}");
            assert!(f.get(&task.id).queued_messages.is_empty());

            let (status, body) = post(&f, &format!("/api/orchestrator/tasks/{}/node", task.id), json!({ "requested_node_id": "auto" })).await;
            assert_eq!(status, 200, "{body}");
            let (status, body) = post(&f, &format!("/api/orchestrator/tasks/{}/send", task.id), json!({ "content": "keep going" })).await;
            assert_eq!(status, 200, "{body}");
        })
        .await;
    }

    #[tokio::test]
    async fn sub_threads_fall_back_to_auto_when_the_parent_machine_is_excluded() {
        within_deadline(async {
            let f = fixture().await;
            f.enable_hub().await;
            add_worker(&f);
            let (parent, _) = f.thread("Lead on Studio", None).await;
            f.patch(
                &parent.id,
                UpdateOrchTaskParams {
                    node_id: Some(Some(WORKER_ID.into())),
                    requested_node_id: Some(Some(WORKER_ID.into())),
                    ..Default::default()
                },
            );
            exclude(&f, &[WORKER_ID]);
            f.release("inherit");

            let out = f
                .tool(
                    "orchestrator",
                    "task_spawn_subthreads",
                    json!({ "parent_task_id": parent.id, "items": f.items(&["inherit"]) }),
                )
                .await
                .unwrap();
            let child = f.get(out["subthreads"][0]["id"].as_str().unwrap());
            assert_eq!(child.requested_node_id, None);
        })
        .await;
    }
}
