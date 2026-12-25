use super::*;
use crate::coordination::orchestrator::types::{OrchTask, OrchTaskStatus};
use crate::coordination::orchestrator::{reconcile_stale_runtime_tasks, store};
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use crate::workspace::git_diff;
use std::path::PathBuf;
use std::time::Duration;

struct Sandbox {
    root: PathBuf,
    state: AppState,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn seeded() -> Sandbox {
    let root = std::env::temp_dir().join(format!("sandbox-seed-{}", uuid::Uuid::new_v4()));
    let data = root.join("data");
    let db = Database::open(&data).unwrap();
    let agents = AgentRegistry::open(&data).unwrap();
    let state = AppState::new_with_data_dir(db, agents, data, 0);
    seed(&state).await.unwrap();
    Sandbox { root, state }
}

fn tasks(state: &AppState) -> Vec<OrchTask> {
    store::list_tasks(&state.db, None, None, None).unwrap()
}

fn named<'a>(tasks: &'a [OrchTask], title: &str) -> &'a OrchTask {
    tasks.iter().find(|t| t.title.contains(title)).unwrap()
}

async fn git_output(dir: &Path, args: &[&str]) -> String {
    let output = tokio::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[tokio::test]
async fn seeds_every_state_with_real_work_that_diffs_and_merges() {
    let sandbox = seeded().await;
    let state = &sandbox.state;
    let repo = sandbox.root.join("repos/pixel-fruit-shop");
    let all = tasks(state);
    assert_eq!(all.len(), 12);
    for status in [
        OrchTaskStatus::Queued,
        OrchTaskStatus::Running,
        OrchTaskStatus::NeedsDecision,
        OrchTaskStatus::NeedsApproval,
        OrchTaskStatus::ReadyToShip,
        OrchTaskStatus::Completed,
        OrchTaskStatus::Failed,
        OrchTaskStatus::Cancelled,
    ] {
        assert!(all.iter().any(|t| t.status == status), "{status:?}");
    }
    assert!(all.iter().any(|t| t.merged_at.is_some()));
    assert!(named(&all, "gift box").is_blocked());
    assert!(!git_output(&repo, &["ls-files"]).await.contains("changes/"));
    assert_eq!(git_output(&repo, &["status", "--porcelain"]).await, "");

    let codes = named(&all, "discount codes");
    let worktree = PathBuf::from(codes.worktree_path.as_deref().unwrap());
    let branch = codes.branch.as_deref().unwrap();
    let diff = crate::coordination::orchestrator::routes::capture_task_git_diff(state, codes).await;
    assert!(
        diff.available && diff.raw_diff.contains("DISCOUNT_CODES"),
        "{diff:?}"
    );

    git_diff::merge_worktree_to_base(
        &repo,
        &state.db.worktrees_dir,
        &worktree,
        branch,
        Some("main"),
        &codes.title,
    )
    .await
    .unwrap();
    let merged = std::fs::read_to_string(repo.join("src/cart.js")).unwrap();
    assert!(merged.contains("DISCOUNT_CODES"));
}

#[tokio::test]
async fn seeded_threads_stay_put_until_the_user_acts() {
    let sandbox = seeded().await;
    let state = &sandbox.state;
    let before = tasks(state);

    assert_eq!(
        reconcile_stale_runtime_tasks(state, Duration::ZERO).await,
        0
    );
    seed(state).await.unwrap();
    let after = tasks(state);
    assert_eq!(after.len(), before.len());
    assert!(state.db.list_projects().unwrap().len() == 1);

    let permission = state.acp_manager.list_pending_permissions().await;
    assert_eq!(permission.len(), 1);
    state
        .acp_manager
        .resolve_permission(
            &permission[0].id,
            crate::models::PermissionDecisionReq {
                outcome: "selected".into(),
                option_id: Some("allow_once".into()),
            },
        )
        .await
        .unwrap();
    let waiting = named(&after, "basket tests").id.clone();
    for _ in 0..100 {
        if !state.orchestrator.is_task_active(&waiting).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let answered = store::get_task(&state.db, &waiting).unwrap().unwrap();
    assert_eq!(answered.status, OrchTaskStatus::Paused);

    let running = named(&after, "watermelon").id.clone();
    let (stopped, was_running) =
        crate::coordination::orchestrator::routes::stop_task_impl(state, &running)
            .await
            .unwrap()
            .unwrap();
    assert!(was_running);
    assert_eq!(stopped.status, OrchTaskStatus::Paused);
}

#[tokio::test]
async fn reseed_restores_mutated_tasks_and_worktrees() {
    let sandbox = seeded().await;
    let state = &sandbox.state;

    let codes = named(&tasks(state), "discount codes").clone();
    store::update_task(
        &state.db,
        &codes.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Cancelled),
            ..Default::default()
        },
    )
    .unwrap();
    let repo = sandbox.root.join("repos/pixel-fruit-shop");
    std::fs::write(repo.join("dirty.txt"), "temp").unwrap();

    reseed(state).await.unwrap();

    let after = tasks(state);
    assert_eq!(after.len(), 12);
    let restored = named(&after, "discount codes");
    assert_eq!(restored.status, OrchTaskStatus::ReadyToShip);
    assert!(!repo.join("dirty.txt").exists());
    assert_eq!(state.acp_manager.list_pending_permissions().await.len(), 1);
}
