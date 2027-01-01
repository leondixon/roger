use super::base_sync;
use super::lifecycle_fixture::{commit_file, fixture, git, within_deadline};
use super::runner::spawn_task_turn;
use super::store::{self, UpdateOrchTaskParams};
use super::types::{BaseSyncStatus, OrchEvent, OrchTaskStatus};
use crate::models::UpdateProjectReq;
use crate::workspace::git_diff;
use std::time::Duration;

#[tokio::test]
async fn background_clean_merge_when_sibling_lands_on_main() {
    within_deadline(async {
        let f = fixture().await;
        let (a, a_wt) = f.thread("thread a", None).await;
        let (b, b_wt) = f.thread("thread b", None).await;
        commit_file(&a_wt, "a.txt", "from a\n");
        commit_file(&b_wt, "b.txt", "from b\n");

        store::update_task(
            &f.state.db,
            &b.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                ..Default::default()
            },
        )
        .unwrap();

        let mut events = f.state.orchestrator.subscribe();
        let (status, body) = f.merge(&a.id, None).await;
        assert_eq!(status, 200, "{body}");
        assert!(f.on_main("a.txt"));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut synced = false;
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
                Ok(Ok(OrchEvent::TaskBaseSynced {
                    task_id,
                    status: BaseSyncStatus::Merged | BaseSyncStatus::FastForwarded,
                    ..
                })) if task_id == b.id => {
                    synced = true;
                    break;
                }
                _ => {
                    if b_wt.join("a.txt").exists() {
                        synced = true;
                        break;
                    }
                }
            }
        }

        assert!(synced, "expected sibling worktree B to auto-merge main");
        assert!(b_wt.join("a.txt").exists());
        assert!(b_wt.join("b.txt").exists());
        assert_eq!(f.get(&b.id).status, OrchTaskStatus::Paused);
        let msgs = store::list_task_messages(&f.state.db, &b.id).unwrap();
        assert!(msgs.is_empty(), "clean auto-merge must not spend an LLM turn");
    })
    .await;
}

#[tokio::test]
async fn conflicting_paused_thread_defers_until_next_turn_and_injects_prompt() {
    within_deadline(async {
        let f = fixture().await;
        commit_file(&f.repo, "shared.txt", "base\n");

        let (a, a_wt) = f.thread("conflict a", None).await;
        let (b, b_wt) = f.thread("conflict b", None).await;
        commit_file(&a_wt, "shared.txt", "from a\n");
        commit_file(&b_wt, "shared.txt", "from b\n");

        store::update_task(
            &f.state.db,
            &b.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::NeedsDecision),
                ..Default::default()
            },
        )
        .unwrap();

        let (status, body) = f.merge(&a.id, None).await;
        assert_eq!(status, 200, "{body}");

        base_sync::on_base_advanced(
            f.state.clone(),
            f.repo.clone(),
            "main".to_string(),
            Some(a.id.clone()),
        )
        .await;

        assert_eq!(f.get(&b.id).status, OrchTaskStatus::NeedsDecision);
        assert!(
            git_diff::unfinished_work(&b_wt).await.unwrap().is_none(),
            "conflict must never leave MERGE_HEAD behind"
        );
        assert_eq!(
            std::fs::read_to_string(b_wt.join("shared.txt")).unwrap(),
            "from b\n"
        );

        spawn_task_turn(f.state.clone(), b.id.clone(), "continue work".to_string())
            .await
            .unwrap();
        f.wait_for(&b.id, "turn finishes after pre-turn conflict prompt", |t| {
            t.status == OrchTaskStatus::ReadyToShip
        })
        .await;

        let msgs = store::list_task_messages(&f.state.db, &b.id).unwrap();
        let user_prompts: Vec<&str> = msgs
            .iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(user_prompts.len(), 1);
        assert!(user_prompts[0].contains("## Updated `main` needs merging"));
        assert!(user_prompts[0].contains("shared.txt"));

        let _ = f.state.acp_manager.evict_chat_sessions(&b.id).await;
    })
    .await;
}

#[tokio::test]
async fn active_turn_untouched_mid_turn_then_auto_resolves_once_without_loop() {
    within_deadline(async {
        let f = fixture().await;
        commit_file(&f.repo, "shared.txt", "base\n");

        let (a, a_wt) = f.thread("active a", None).await;
        let (b, b_wt) = f.thread("active b", None).await;
        commit_file(&a_wt, "shared.txt", "from a\n");
        commit_file(&b_wt, "shared.txt", "from b\n");

        let release = f.tmp.join("release-active-b");
        f.open_turn(&b.id, &format!("holdturn={}", release.display()))
            .await;

        std::fs::write(b_wt.join("wip.txt"), "uncommitted draft\n").unwrap();

        let (status, body) = f.merge(&a.id, None).await;
        assert_eq!(status, 200, "{body}");

        base_sync::on_base_advanced(
            f.state.clone(),
            f.repo.clone(),
            "main".to_string(),
            Some(a.id.clone()),
        )
        .await;

        assert!(f.state.orchestrator.is_task_active(&b.id).await);
        assert_eq!(
            std::fs::read_to_string(b_wt.join("wip.txt")).unwrap(),
            "uncommitted draft\n"
        );
        assert_eq!(
            std::fs::read_to_string(b_wt.join("shared.txt")).unwrap(),
            "from b\n"
        );

        std::fs::remove_file(b_wt.join("wip.txt")).unwrap();
        std::fs::write(&release, "").unwrap();

        f.wait_for(&b.id, "auto-sync follow-up settles", |t| {
            t.status == OrchTaskStatus::ReadyToShip
        })
        .await;

        let msgs = store::list_task_messages(&f.state.db, &b.id).unwrap();
        let user_prompts: Vec<&str> = msgs
            .iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(
            user_prompts.len(),
            2,
            "expected initial turn + exactly one auto conflict-resolution turn (loop guard must stop repeats)"
        );
        assert!(user_prompts[1].contains("## Updated `main` needs merging"));
        assert!(user_prompts[1].contains("shared.txt"));

        let _ = f.state.acp_manager.evict_chat_sessions(&b.id).await;
    })
    .await;
}

#[tokio::test]
async fn ready_to_ship_and_opted_out_projects_are_not_auto_merged() {
    within_deadline(async {
        let f = fixture().await;
        let (a, a_wt) = f.thread("ship a", None).await;
        let (ready, ready_wt) = f.thread("ready b", None).await;
        commit_file(&a_wt, "a.txt", "from a\n");
        commit_file(&ready_wt, "ready.txt", "ready\n");

        store::update_task(
            &f.state.db,
            &ready.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::ReadyToShip),
                ..Default::default()
            },
        )
        .unwrap();

        let (status, body) = f.merge(&a.id, None).await;
        assert_eq!(status, 200, "{body}");

        base_sync::on_base_advanced(
            f.state.clone(),
            f.repo.clone(),
            "main".to_string(),
            Some(a.id.clone()),
        )
        .await;

        assert!(
            !ready_wt.join("a.txt").exists(),
            "ReadyToShip worktree must remain untouched on background main advance"
        );

        f.state
            .db
            .update_project(
                &f.project_id,
                UpdateProjectReq {
                    auto_merge_base: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();

        let (c, c_wt) = f.thread("ship c", None).await;
        let (paused, paused_wt) = f.thread("paused opted out", None).await;
        commit_file(&c_wt, "c.txt", "from c\n");
        commit_file(&paused_wt, "p.txt", "from p\n");
        store::update_task(
            &f.state.db,
            &paused.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                ..Default::default()
            },
        )
        .unwrap();

        let head_before = git(&paused_wt, &["rev-parse", "HEAD"]);
        let (status, body) = f.merge(&c.id, None).await;
        assert_eq!(status, 200, "{body}");

        base_sync::on_base_advanced(
            f.state.clone(),
            f.repo.clone(),
            "main".to_string(),
            Some(c.id.clone()),
        )
        .await;

        assert_eq!(git(&paused_wt, &["rev-parse", "HEAD"]), head_before);
        assert!(!paused_wt.join("c.txt").exists());
    })
    .await;
}
