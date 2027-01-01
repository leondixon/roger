//! why: threads spread over this machine and paired workers need real worker servers.

use super::lifecycle_fixture::{fixture, git, within_deadline, Fixture};
use super::runner::ensure_task_worktree;
use super::spawn::{spawn_orchestrator_task, SpawnTaskRequest};
use super::store::{self, UpdateOrchTaskParams};
use super::ticket_manager::{release_next_cap_queued, release_next_compute_queued, start_new_thread};
use super::types::{AutonomyMode, OrchTask, OrchTaskStatus};
use crate::app::{AuthContext, ServerState};
use crate::runtime::acp_manager::SessionTokenInfo;
use crate::integrations::approval_gate::ApprovalOutcome;
use crate::worker::protocol::{WorkerNodeStatus, WorkerPairReq};
use crate::worker::server::spawn_worker_server_for_test;
use serde_json::json;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::task::AbortHandle;

#[derive(Default)]
struct Carried {
    down: bool,
    requests_down: bool,
    open: Vec<(bool, AbortHandle)>,
}

/// why: stands in for the network to one worker, so a test can take that machine away.
struct Link {
    url: String,
    carried: Arc<Mutex<Carried>>,
}

impl Link {
    async fn to(worker: SocketAddr) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let carried = Arc::new(Mutex::new(Carried::default()));
        let link = carried.clone();
        tokio::spawn(async move {
            while let Ok((mut from, _)) = listener.accept().await {
                let mut head = [0; 2048];
                let read = from.peek(&mut head).await.unwrap_or(0);
                let session = String::from_utf8_lossy(&head[..read])
                    .to_ascii_lowercase()
                    .contains("upgrade: websocket");
                let mut link = link.lock().unwrap();
                if link.down || (link.requests_down && !session) {
                    continue;
                }
                let carry = tokio::spawn(async move {
                    if let Ok(mut to) = tokio::net::TcpStream::connect(worker).await {
                        let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
                    }
                });
                link.open.push((session, carry.abort_handle()));
            }
        });
        Self { url, carried }
    }

    fn cut(&self) {
        let mut link = self.carried.lock().unwrap();
        link.down = true;
        for (_, carried) in link.open.drain(..) {
            carried.abort();
        }
    }

    /// why: code can fail to arrive while the worker still reports in.
    fn cut_requests(&self) {
        let mut link = self.carried.lock().unwrap();
        link.requests_down = true;
        link.open.retain(|(session, carried)| {
            if !session {
                carried.abort();
            }
            *session
        });
    }

    fn restore(&self) {
        let mut link = self.carried.lock().unwrap();
        link.down = false;
        link.requests_down = false;
    }
}

/// why: the app releases queued threads from a loop that tests do not start.
pub(super) fn keep_releasing(f: &Fixture) -> tokio::task::JoinHandle<()> {
    let state = f.state.clone();
    tokio::spawn(async move {
        loop {
            release_next_cap_queued(&state).await;
            release_next_compute_queued(&state).await;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
}

async fn turbo_lead(f: &Fixture, local_slots: u32) -> OrchTask {
    let mut settings = f.state.db.get_settings().unwrap();
    settings.compute_max_concurrent_tasks = local_slots;
    // why: a busy test machine must not hold back the thread that was waiting for its worker.
    settings.compute_max_cpu_pct = u8::MAX;
    settings.compute_max_gpu_pct = u8::MAX;
    settings.compute_max_ram_pct = u8::MAX;
    f.state.db.save_settings(&settings).unwrap();
    let (lead, _) = f.thread("Finish the app", None).await;
    f.patch(
        &lead.id,
        UpdateOrchTaskParams {
            autonomy_mode: Some(AutonomyMode::Turbo),
            ..Default::default()
        },
    );
    let _ = store::add_task_message(&f.state.db, &lead.id, "assistant", "Ready", Vec::new(), Vec::new());
    f.get(&lead.id)
}

pub(super) async fn start_slices(f: &Fixture, lead: &str, names: &[&str]) -> Vec<OrchTask> {
    let items: Vec<_> = names
        .iter()
        .map(|name| {
            json!({
                "title": name,
                "prompt": format!(
                    "writefile: {name}.txt\nholdturn={}",
                    f.tmp.join(format!("release-{name}")).display()
                ),
            })
        })
        .collect();
    let out = f
        .tool(
            "task-worker",
            "task_run_writers",
            json!({ "task_id": lead, "items": items }),
        )
        .await
        .unwrap();
    out["writers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| f.get(t["id"].as_str().unwrap()))
        .collect()
}

pub(super) fn release(f: &Fixture, name: &str) {
    std::fs::write(f.tmp.join(format!("release-{name}")), "").unwrap();
}

pub(super) fn in_lead_branch(f: &Fixture, lead: &OrchTask, file: &str) -> bool {
    let branch = lead.branch.as_deref().unwrap();
    git(&f.repo, &["ls-tree", "--name-only", branch])
        .lines()
        .any(|line| line == file)
}

pub(super) async fn pair_worker(f: &Fixture, name: &str, slots: u32, url: Option<String>) -> String {
    let origin = f.tmp.join("origin.git");
    if !origin.exists() {
        let out = std::process::Command::new("git")
            .args(["init", "--bare", &origin.to_string_lossy()])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        git(&f.repo, &["remote", "add", "origin", &origin.to_string_lossy()]);
        git(&f.repo, &["push", "-u", "origin", "main"]);
    }
    let token = format!("rgw_{name}_test_token_0123456789");
    let url = match url {
        Some(url) => url,
        None => format!("http://{}", serve_worker_for(f, name).await),
    };
    f.enable_hub().await;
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
                no_project_work: None,
                routing_priority: None,
                max_slots_override: Some(slots),
                projects_root: None,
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
                requested_node_id: Some("local".into()),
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

#[tokio::test]
async fn slices_spread_over_every_machine_and_survive_one_dropping_out() {
    within_deadline(async {
        let f = fixture().await;
        let lead = turbo_lead(&f, 1).await;
        let steady = pair_worker(&f, "mini", 2, None).await;
        let link = Link::to(serve_worker_for(&f, "pi").await).await;
        let flaky = pair_worker(&f, "pi", 2, Some(link.url.clone())).await;
        let releasing = keep_releasing(&f);

        let slices = start_slices(&f, &lead.id, &["a", "b", "c", "d"]).await;
        let placed: HashSet<Option<String>> =
            slices.iter().map(|s| f.get(&s.id).node_id).collect();
        assert_eq!(
            placed,
            HashSet::from([Some(steady.clone()), Some(flaky.clone())]),
            "{slices:#?}"
        );
        for slice in &slices {
            assert_eq!(slice.autonomy_mode, AutonomyMode::Full);
        }
        let on_flaky: Vec<OrchTask> = slices
            .iter()
            .filter(|s| f.get(&s.id).node_id.as_ref() == Some(&flaky))
            .cloned()
            .collect();
        let elsewhere: Vec<&OrchTask> = slices
            .iter()
            .filter(|s| on_flaky.iter().all(|lost| lost.id != s.id))
            .collect();

        for slice in &on_flaky {
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                while !f
                    .state
                    .orchestrator
                    .get_live_transcript(&slice.id)
                    .await
                    .is_some_and(|live| format!("{live:?}").contains("Partial output"))
                {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the flaky worker's turn must be running");
        }
        link.cut();
        for slice in &on_flaky {
            f.wait_for(&slice.id, "the cut off slice to wait", |t| {
                t.status == OrchTaskStatus::Queued
            })
            .await;
        }

        for slice in &elsewhere {
            release(&f, &slice.title);
        }
        wait_until("the finished slices to be merged", || {
            elsewhere
                .iter()
                .all(|s| f.get(&s.id).acknowledged_at.is_some())
        })
        .await;
        for slice in &elsewhere {
            assert!(
                in_lead_branch(&f, &lead, &format!("{}.txt", slice.title)),
                "{:#?}",
                f.get(&slice.id)
            );
        }
        for slice in &on_flaky {
            let waiting = f.get(&slice.id);
            assert_eq!(waiting.status, OrchTaskStatus::Queued);
            assert_eq!(waiting.node_id.as_ref(), Some(&flaky));
        }
        let waiting = match on_flaky.len() {
            1 => "Waiting for 1 slice".to_string(),
            n => format!("Waiting for {n} slices"),
        };
        f.wait_for(&lead.id, "the lead to rest", |t| {
            t.status == OrchTaskStatus::Paused && t.current_activity.as_ref() == Some(&waiting)
        })
        .await;
        let refused = f
            .tool("task-worker", "task_complete", json!({ "task_id": lead.id, "summary": "Done" }))
            .await
            .unwrap_err();
        assert!(refused.contains("still open"), "{refused}");

        for slice in &on_flaky {
            release(&f, &slice.title);
        }
        link.restore();
        wait_until("the cut off slice to be merged", || {
            on_flaky
                .iter()
                .all(|s| f.get(&s.id).acknowledged_at.is_some())
        })
        .await;
        for slice in &slices {
            assert!(in_lead_branch(&f, &lead, &format!("{}.txt", slice.title)));
            assert_eq!(f.get(&slice.id).error, None);
        }
        f.wait_for(&lead.id, "the lead to rest", |_| true).await;
        f.tool("task-worker", "task_complete", json!({ "task_id": lead.id, "summary": "Done" }))
            .await
            .unwrap();
        assert_eq!(f.get(&lead.id).latest_summary, "Done");
        releasing.abort();
    })
    .await;
}

#[tokio::test]
async fn a_worker_lost_while_being_sent_work_keeps_the_thread_waiting() {
    within_deadline(async {
        let f = fixture().await;
        let link = Link::to(serve_worker_for(&f, "pi").await).await;
        let node = pair_worker(&f, "pi", 2, Some(link.url.clone())).await;
        let lead = turbo_lead(&f, 1).await;
        f.patch(
            &lead.id,
            UpdateOrchTaskParams {
                requested_node_id: Some(Some(node.clone())),
                ..Default::default()
            },
        );
        link.cut_requests();
        let releasing = keep_releasing(&f);

        let slices = start_slices(&f, &lead.id, &["a"]).await;
        release(&f, "a");
        f.wait_for(&slices[0].id, "the slice to wait", |t| {
            t.status == OrchTaskStatus::Queued
        })
        .await;
        link.restore();

        f.wait_for(&slices[0].id, "the slice to be merged", |t| {
            t.acknowledged_at.is_some()
        })
        .await;
        assert_eq!(f.get(&slices[0].id).error, None);
        assert!(in_lead_branch(&f, &lead, "a.txt"));
        releasing.abort();
    })
    .await;
}

#[tokio::test]
async fn turbo_threads_and_their_slices_never_wait_for_permission() {
    within_deadline(async {
        let f = fixture().await;
        let mut settings = f.state.db.get_settings().unwrap();
        settings.execution_mode = "Ask every time".into();
        settings.acp_permission_mode = "default".into();
        f.state.db.save_settings(&settings).unwrap();
        let lead = turbo_lead(&f, 1).await;
        let node = pair_worker(&f, "mini", 2, None).await;
        let worker_db = crate::db::Database::open(&f.tmp.join("mini")).unwrap();
        let mut worker = worker_db.get_settings().unwrap();
        worker.execution_mode = "Ask every time".into();
        worker_db.save_settings(&worker).unwrap();

        let slice = |parent: Option<String>, node: Option<String>| {
            let task = store::create_task(
                &f.state.db,
                store::CreateOrchTaskParams {
                    title: "Slice".into(),
                    goal: "Needs permission".into(),
                    project_id: Some(f.project_id.clone()),
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    parent_task_id: parent,
                    ..Default::default()
                },
            )
            .unwrap();
            f.patch(
                &task.id,
                UpdateOrchTaskParams {
                    requested_node_id: Some(node),
                    ..Default::default()
                },
            );
            task.id
        };
        let here = slice(Some(lead.id.clone()), None);
        let there = slice(Some(lead.id.clone()), Some(node));
        for id in [&here, &there] {
            ensure_task_worktree(&f.state, &f.get(id)).await.unwrap();
            start_new_thread(&f.state, id, "permission check".into(), Vec::new())
                .await
                .unwrap();
            let done = f
                .wait_for(id, "the slice to finish without asking", |t| {
                    !matches!(t.status, OrchTaskStatus::Running | OrchTaskStatus::Queued)
                })
                .await;
            assert_eq!(done.error, None);
            let said = format!("{:?}", store::list_task_messages(&f.state.db, id).unwrap());
            assert!(said.contains("selected:allow_once"), "{said}");
        }

        let ordinary = slice(None, None);
        ensure_task_worktree(&f.state, &f.get(&ordinary)).await.unwrap();
        start_new_thread(&f.state, &ordinary, "permission check".into(), Vec::new())
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while !f
                .state
                .acp_manager
                .list_pending_permissions()
                .await
                .iter()
                .any(|asked| asked.chat_id == ordinary)
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("an ordinary thread still asks");
    })
    .await;
}

#[tokio::test]
async fn turbo_threads_are_refused_slack_and_linear_actions_without_asking() {
    within_deadline(async {
        let f = fixture().await;
        let lead = turbo_lead(&f, 1).await;
        let slice = store::create_task(
            &f.state.db,
            store::CreateOrchTaskParams {
                title: "Slice".into(),
                goal: "Work".into(),
                project_id: Some(f.project_id.clone()),
                parent_task_id: Some(lead.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let (ordinary, _) = f.thread("Ordinary", None).await;
        let ask = |chat_id: String, action: &'static str| {
            let state = f.state.clone();
            async move {
                state
                    .approval_gate
                    .request_approval(
                        &state.db,
                        &state.events,
                        Some(chat_id),
                        "slack",
                        action,
                        "Say something".into(),
                        json!({}),
                    )
                    .await
                    .unwrap()
            }
        };
        for id in [&lead.id, &slice.id] {
            for action in ["slack.post", "linear.comment", "linear.update"] {
                let outcome = ask(id.clone(), action).await;
                assert!(
                    matches!(&outcome, ApprovalOutcome::Rejected { reason: Some(why) } if why.contains("Turbo")),
                    "{outcome:?}"
                );
            }
        }
        assert!(f.state.approval_gate.list_pending().await.is_empty());

        let waiting = tokio::spawn(ask(ordinary.id.clone(), "slack.post"));
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while f.state.approval_gate.list_pending().await.is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("an ordinary thread still asks");
        waiting.abort();
    })
    .await;
}

#[tokio::test]
async fn remote_parent_writers_get_isolated_branches_and_bring_back_cleanly() {
    within_deadline(async {
        let f = fixture().await;
        let node = pair_worker(&f, "mini", 4, None).await;
        let parent = store::create_task(
            &f.state.db,
            store::CreateOrchTaskParams {
                title: "Plan: Multi-difficulty work types".into(),
                goal: "Split work across remote writers".into(),
                project_id: Some(f.project_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                work_type: Some("feature_spec".into()),
                routing_slot: Some(roger_protocol::RoutingSlot::Hardest),
                base_routing_slot: Some(roger_protocol::RoutingSlot::Hardest),
                requested_node_id: Some(node.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        start_new_thread(
            &f.state,
            &parent.id,
            "writefile: round1.txt".into(),
            Vec::new(),
        )
        .await
        .unwrap();
        let parent = f
            .wait_for(&parent.id, "the remote parent round 1 to end", |t| {
                !matches!(t.status, OrchTaskStatus::Running | OrchTaskStatus::Queued)
            })
            .await;
        assert_eq!(parent.error, None);
        assert_eq!(parent.node_id.as_deref(), Some(node.as_str()));
        let parent_branch = parent.branch.clone().unwrap();
        assert_eq!(
            git(&f.repo, &["show", &format!("{parent_branch}:round1.txt")]),
            "written by the mock agent"
        );

        let slices = start_slices(&f, &parent.id, &["slice-a", "slice-b"]).await;
        assert_eq!(slices.len(), 2);
        release(&f, "slice-a");
        release(&f, "slice-b");

        wait_until("both remote writers to finish", || {
            slices.iter().all(|s| {
                let current = f.get(&s.id);
                !matches!(
                    current.status,
                    OrchTaskStatus::Running | OrchTaskStatus::Queued
                )
            })
        })
        .await;

        let mut writer_branches = HashSet::new();
        for slice in &slices {
            let done = f.get(&slice.id);
            assert_eq!(done.error, None, "{done:#?}");
            assert_eq!(done.node_id.as_deref(), Some(node.as_str()), "{done:#?}");
            assert_eq!(
                done.base_branch.as_deref(),
                Some(parent_branch.as_str()),
                "{done:#?}"
            );
            let branch = done.branch.clone().unwrap();
            assert_ne!(branch, parent_branch, "writer reused parent branch");
            assert!(
                writer_branches.insert(branch.clone()),
                "writers collided on branch {branch}"
            );
            assert_eq!(
                git(&f.repo, &["show", &format!("{branch}:round1.txt")]),
                "written by the mock agent"
            );
            assert_eq!(
                git(
                    &f.repo,
                    &["show", &format!("{branch}:{}.txt", slice.title)]
                ),
                "written by the mock agent"
            );
        }

        wait_until("parent to be resumed after writers finish", || {
            slices
                .iter()
                .all(|s| f.get(&s.id).acknowledged_at.is_some())
        })
        .await;
        let resumed_parent = f
            .wait_for(&parent.id, "parent round 3 to finish", |t| {
                !matches!(t.status, OrchTaskStatus::Running | OrchTaskStatus::Queued)
            })
            .await;
        assert_eq!(resumed_parent.error, None, "{resumed_parent:#?}");
        let msgs = store::list_task_messages(&f.state.db, &parent.id).unwrap();
        for branch in &writer_branches {
            assert!(
                msgs.iter().any(|m| m.content.contains(branch)),
                "expected resumed parent prompt to reference writer branch {branch}, msgs: {msgs:#?}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn agents_nobody_watches_or_on_a_worker_get_no_pairing_code() {
    within_deadline(async {
        let f = fixture().await;
        let lead = turbo_lead(&f, 1).await;
        let (remote, _) = f.thread("Remote", None).await;
        store::update_task(
            &f.state.db,
            &remote.id,
            UpdateOrchTaskParams {
                node_id: Some(Some("node_box".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let (ordinary, _) = f.thread("Ordinary", None).await;
        let server = ServerState::from(f.state.clone());

        for (task, expected) in [
            (&lead, "Turbo"),
            (&remote, "on a worker"),
            (&ordinary, "needs a hub"),
        ] {
            let auth = AuthContext::AgentSession(SessionTokenInfo {
                token: "clks_test".into(),
                chat_id: task.id.clone(),
                provider_id: "claude".into(),
                workspace_dir: "/tmp".into(),
            });
            let said = server.phone_app.open_tool(&server, &auth).await;
            assert!(format!("{said:?}").contains(expected), "{said:?}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_machine_without_project_work_refuses_to_lead_turbo() {
    within_deadline(async {
        let f = fixture().await;
        let (task, _) = f.thread("Finish the app", None).await;
        let mut settings = f.state.db.get_settings().unwrap();
        settings.local_no_project_work = true;
        f.state.db.save_settings(&settings).unwrap();
        let before = store::list_tasks(&f.state.db, None, None, None).unwrap().len();

        let ask = |autonomy_mode| SpawnTaskRequest {
            title: "Lead it".into(),
            project_id: Some(f.project_id.clone()),
            agent_id: Some("mock".into()),
            model: Some("mock-default".into()),
            autonomy_mode,
            start: true,
            ..Default::default()
        };
        let refused = spawn_orchestrator_task(&f.state, ask(AutonomyMode::Turbo))
            .await
            .unwrap_err();
        assert_eq!(refused.status_code().as_u16(), 409);
        assert!(refused.into_message().contains("without Turbo"));
        let after = store::list_tasks(&f.state.db, None, None, None).unwrap().len();
        assert_eq!(after, before);

        let (status, _) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/autonomy", task.id),
                Some(json!({ "autonomy_mode": "turbo" })),
            )
            .await;
        assert_eq!(status, 409);
        assert_eq!(f.get(&task.id).autonomy_mode, AutonomyMode::Off);

        let queued = spawn_orchestrator_task(&f.state, ask(AutonomyMode::Full))
            .await
            .unwrap()
            .task;
        assert!(!f.state.orchestrator.is_task_active(&queued.id).await);
        assert!(f.get(&queued.id).node_id.is_none());
    })
    .await;
}
