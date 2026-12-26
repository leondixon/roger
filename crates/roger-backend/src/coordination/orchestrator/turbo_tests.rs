//! why: threads spread over this machine and paired workers need real worker servers.

use super::lifecycle_tests::{fixture, git, within_deadline, Fixture};
use super::runner::ensure_task_worktree;
use super::store::{self, UpdateOrchTaskParams};
use super::ticket_manager::start_new_thread;
use super::types::OrchTaskStatus;
use crate::worker::protocol::{WorkerNodeStatus, WorkerPairReq};
use crate::worker::server::spawn_worker_server_for_test;

pub(super) async fn pair_worker(f: &Fixture, name: &str, slots: u32, url: Option<String>) -> String {
    let token = format!("rgw_{name}_test_token_0123456789");
    let url = match url {
        Some(url) => url,
        None => format!("http://{}", serve_worker_for(f, name).await),
    };
    let node = f
        .state
        .workers
        .pair_node(
            &f.state,
            WorkerPairReq {
                name: name.into(),
                tailscale_url: url,
                pairing_token: token,
                auto_sync_configs: false,
                routing_priority: None,
                max_slots_override: Some(slots),
            },
        )
        .await
        .unwrap();
    wait_until(&format!("{name} to be online"), || {
        f.state
            .db
            .get_worker_node(&node.id)
            .unwrap()
            .is_some_and(|n| n.status == WorkerNodeStatus::Online)
    })
    .await;
    node.id
}

pub(super) async fn serve_worker_for(f: &Fixture, name: &str) -> std::net::SocketAddr {
    let token = format!("rgw_{name}_test_token_0123456789");
    let dir = f.tmp.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::Database::open(&dir).unwrap();
    let mut settings = db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    // why: a busy test machine must not read as a worker too loaded to take work.
    settings.compute_caps_enabled = false;
    db.save_settings(&settings).unwrap();
    let (addr, _server) = spawn_worker_server_for_test(dir, token, true)
        .await
        .unwrap();
    addr
}

pub(super) async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while !done() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn a_workers_branch_comes_back_into_the_threads_folder_on_this_machine() {
    within_deadline(async {
        let f = fixture().await;
        let node = pair_worker(&f, "mini", 2, None).await;
        let task = store::create_task(
            &f.state.db,
            store::CreateOrchTaskParams {
                title: "Remote slice".into(),
                goal: "Write a file".into(),
                project_id: Some(f.project_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let task = ensure_task_worktree(&f.state, &task).await.unwrap().unwrap();
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                requested_node_id: Some(Some(node.clone())),
                ..Default::default()
            },
        );

        start_new_thread(&f.state, &task.id, "writefile: remote.txt".into(), Vec::new())
            .await
            .unwrap();
        let done = f
            .wait_for(&task.id, "the remote turn to end", |t| {
                !matches!(t.status, OrchTaskStatus::Running | OrchTaskStatus::Queued)
            })
            .await;

        assert_eq!(done.node_id.as_deref(), Some(node.as_str()), "{done:?}");
        assert_eq!(done.error, None);
        let branch = done.branch.unwrap();
        assert_eq!(
            git(&f.repo, &["show", &format!("{branch}:remote.txt")]),
            "written by the mock agent"
        );
        let folder = std::path::PathBuf::from(done.worktree_path.unwrap());
        assert!(folder.join("remote.txt").is_file());
        assert!(done.changed_code);
    })
    .await;
}
