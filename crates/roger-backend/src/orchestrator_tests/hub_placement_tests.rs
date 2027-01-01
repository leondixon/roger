use super::lifecycle_fixture::{fixture, git, within_deadline, Fixture};
use super::node_routing::WAIT_FOR_NODE_OPTION_ID;
use super::spawn::{spawn_orchestrator_task, SpawnTaskRequest};
use super::store::{self, UpdateOrchTaskParams};
use super::ticket_manager::{
    force_start_queued_task, start_new_thread, start_retargeted_queued_task,
};
use super::turbo::switch_refusal;
use super::turbo_tests::{
    in_lead_branch, keep_releasing, pair_worker, release, start_slices, wait_until,
};
use super::types::{AfterResolve, AutonomyMode, OrchDecision, OrchTask, OrchTaskStatus};
use crate::app::ServerState;
use roger_protocol::NodeRoutingMode;
use serde_json::json;
use std::path::{Path, PathBuf};

const WAITS: &str = "Waiting for a worker. Pick the hub to run it there.";
const NO_PROJECT_WORK: &str = "This hub is set to no project work. Pick a worker or Auto.";

async fn hub() -> Fixture {
    let f = fixture().await;
    let mut server = ServerState::from(f.state.clone());
    server.hub_identity.hub = true;
    server.hub_identity.name = "pi".into();
    server.bind_ports();
    unlimited(&f);
    f
}

fn unlimited(f: &Fixture) {
    let mut settings = f.state.db.get_settings().unwrap();
    settings.compute_max_cpu_pct = u8::MAX;
    settings.compute_max_gpu_pct = u8::MAX;
    settings.compute_max_ram_pct = u8::MAX;
    f.state.db.save_settings(&settings).unwrap();
}

fn no_project_work(f: &Fixture) {
    let mut settings = f.state.db.get_settings().unwrap();
    settings.local_no_project_work = true;
    f.state.db.save_settings(&settings).unwrap();
}

fn ask(f: &Fixture, node: Option<&str>) -> SpawnTaskRequest {
    SpawnTaskRequest {
        title: "Tidy the notes".into(),
        prompt: Some("writefile: done.txt".into()),
        project_id: Some(f.project_id.clone()),
        agent_id: Some("mock".into()),
        model: Some("mock-default".into()),
        requested_node_id: node.map(str::to_string),
        start: true,
        ..Default::default()
    }
}

fn threads(f: &Fixture) -> usize {
    store::list_tasks(&f.state.db, None, None, None).unwrap().len()
}

fn at_rest(task: &OrchTask) -> bool {
    !matches!(task.status, OrchTaskStatus::Running | OrchTaskStatus::Queued)
}

fn worker_folder(f: &Fixture, worker: &str, branch: &str) -> Option<PathBuf> {
    fn folders(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.join(".git").is_file() {
                found.push(path);
            } else if path.is_dir() {
                folders(&path, found);
            }
        }
    }
    let mut found = Vec::new();
    folders(&f.tmp.join(worker).join("worktrees"), &mut found);
    found
        .into_iter()
        .find(|dir| git(dir, &["branch", "--show-current"]) == branch)
}

#[tokio::test]
async fn auto_on_the_hub_waits_for_a_worker_in_every_mode() {
    within_deadline(async {
        let f = hub().await;
        let mut waiting = Vec::new();
        for mode in [
            NodeRoutingMode::Balanced,
            NodeRoutingMode::LocalFirst,
            NodeRoutingMode::PreferWorkers,
        ] {
            let mut settings = f.state.db.get_settings().unwrap();
            settings.node_routing_mode = mode;
            f.state.db.save_settings(&settings).unwrap();
            for autonomy_mode in [AutonomyMode::Off, AutonomyMode::Turbo] {
                let request = SpawnTaskRequest {
                    autonomy_mode,
                    ..ask(&f, None)
                };
                let task = spawn_orchestrator_task(&f.state, request).await.unwrap().task;
                let _ = force_start_queued_task(&f.state, &task.id).await.unwrap();
                let task = f.get(&task.id);
                assert_eq!(task.status, OrchTaskStatus::Queued, "{mode:?} {task:?}");
                assert_eq!(task.queue_reason.as_deref(), Some(WAITS), "{mode:?}");
                assert_eq!((&task.node_id, &task.worktree_path), (&None, &None));
                assert!(!f.state.orchestrator.is_task_active(&task.id).await);
                waiting.push(task.id);
            }
        }

        let node = pair_worker(&f, "mini", 8, None).await;
        let releasing = keep_releasing(&f);
        for id in &waiting {
            let done = f.wait_for(id, "the waiting thread to run", at_rest).await;
            assert_eq!(done.node_id.as_deref(), Some(node.as_str()));
            assert_eq!(done.error, None);
        }
        releasing.abort();
    })
    .await;
}

#[tokio::test]
async fn a_message_to_a_waiting_thread_does_not_start_it_on_the_hub() {
    within_deadline(async {
        let f = hub().await;
        let task = spawn_orchestrator_task(&f.state, ask(&f, None)).await.unwrap().task;
        let (status, _) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "And the readme" })),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::Queued);
        assert!(!f.state.orchestrator.is_task_active(&task.id).await);
        let held = store::held_prompt(&f.state.db, &task.id).unwrap().unwrap();
        assert!(held.contains("done.txt") && held.contains("And the readme"), "{held}");
    })
    .await;
}

#[tokio::test]
async fn a_thread_that_names_the_hub_runs_there_even_with_a_free_worker() {
    within_deadline(async {
        let f = hub().await;
        pair_worker(&f, "mini", 4, None).await;
        for node in ["hub", "local"] {
            let task = spawn_orchestrator_task(&f.state, ask(&f, Some(node))).await.unwrap().task;
            assert_eq!(task.requested_node_id.as_deref(), Some("local"));
            let done = f.wait_for(&task.id, "the hub's own turn", at_rest).await;
            assert_eq!((done.node_id, done.error), (None, None));
            assert!(Path::new(&done.worktree_path.unwrap()).join("done.txt").is_file());
        }
    })
    .await;
}

#[tokio::test]
async fn a_hub_without_project_work_refuses_to_be_picked() {
    within_deadline(async {
        let f = hub().await;
        no_project_work(&f);
        let before = threads(&f);
        for project_id in [Some(f.project_id.clone()), None] {
            let request = SpawnTaskRequest {
                project_id,
                ..ask(&f, Some("hub"))
            };
            let refused = spawn_orchestrator_task(&f.state, request).await.unwrap_err();
            assert_eq!(refused.status_code().as_u16(), 409);
            assert_eq!(refused.into_message(), NO_PROJECT_WORK);
        }
        assert_eq!(threads(&f), before);

        let waiting = spawn_orchestrator_task(&f.state, ask(&f, None)).await.unwrap().task;
        let (status, _) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", waiting.id),
                Some(json!({ "content": "Go", "requested_node_id": "hub" })),
            )
            .await;
        assert_eq!(status, 409);
        assert_eq!(f.get(&waiting.id).requested_node_id, None);

        let pinned = f.bare_thread("Picked before the setting changed", None);
        f.patch(
            &pinned.id,
            UpdateOrchTaskParams {
                requested_node_id: Some(Some("local".into())),
                ..Default::default()
            },
        );
        let held = start_new_thread(&f.state, &pinned.id, "Go".into(), Vec::new())
            .await
            .unwrap();
        assert_eq!(held.status, OrchTaskStatus::Queued);
        assert_eq!(f.get(&pinned.id).queue_reason.as_deref(), Some(NO_PROJECT_WORK));
    })
    .await;
}

async fn waits_for_a_lost_worker(f: &Fixture, project: bool) -> OrchTask {
    let task = store::create_task(
        &f.state.db,
        store::CreateOrchTaskParams {
            title: "Wait for the box".into(),
            goal: "Wait for the box".into(),
            project_id: project.then(|| f.project_id.clone()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            requested_node_id: Some("node_gone".into()),
            ..Default::default()
        },
    )
    .unwrap();
    start_new_thread(&f.state, &task.id, "writefile: done.txt".into(), Vec::new())
        .await
        .unwrap()
}

async fn offline_card(f: &Fixture, task: &OrchTask) -> OrchDecision {
    let pending = || {
        store::list_decisions(&f.state.db, Some(&task.id))
            .unwrap()
            .into_iter()
            .find(|d| d.status == "pending")
    };
    wait_until("the offline card", || pending().is_some()).await;
    pending().unwrap()
}

async fn answer(f: &Fixture, card: &OrchDecision, body: serde_json::Value) {
    let (status, body) = f
        .post(&format!("/api/orchestrator/decisions/{}/resolve", card.id), Some(body))
        .await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn the_offline_card_lists_the_hub_last_and_only_a_choice_runs_it_there() {
    within_deadline(async {
        let f = hub().await;
        let task = waits_for_a_lost_worker(&f, true).await;
        let card = offline_card(&f, &task).await;
        let options: Vec<_> = card
            .options
            .iter()
            .map(|o| (o.id.as_str(), o.label.as_str(), o.recommended))
            .collect();
        assert_eq!(options[0], ("fallback_node:local", "Run on pi", false));
        assert_eq!((options[1].0, options[1].2), (WAIT_FOR_NODE_OPTION_ID, true));

        answer(&f, &card, json!({ "answer": "whatever is quickest" })).await;
        let kept = f.get(&task.id);
        assert_eq!(kept.status, OrchTaskStatus::Queued);
        assert_eq!(kept.requested_node_id.as_deref(), Some("node_gone"));

        let other = waits_for_a_lost_worker(&f, true).await;
        let card = offline_card(&f, &other).await;
        answer(&f, &card, json!({ "answer": "", "option_id": "fallback_node:local" })).await;
        let releasing = keep_releasing(&f);
        let done = f.wait_for(&other.id, "the chosen hub to run it", at_rest).await;
        releasing.abort();
        assert_eq!(done.requested_node_id.as_deref(), Some("local"));
        assert_eq!((done.node_id, done.error), (None, None));
    })
    .await;
}

#[tokio::test]
async fn the_offline_card_leaves_out_a_hub_that_is_not_enabled() {
    within_deadline(async {
        for (excluded, blocked) in [(true, false), (false, true)] {
            let f = hub().await;
            let mut settings = f.state.db.get_settings().unwrap();
            settings.local_no_project_work = blocked;
            if excluded {
                settings.node_routing_excluded_nodes = vec!["local".into()];
            }
            f.state.db.save_settings(&settings).unwrap();
            let with_project = waits_for_a_lost_worker(&f, true).await;
            let without = waits_for_a_lost_worker(&f, false).await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            for task in [&with_project, &without] {
                assert_eq!(
                    store::count_pending_decisions_for_task(&f.state.db, &task.id).unwrap(),
                    0
                );
                assert_eq!(f.get(&task.id).status, OrchTaskStatus::Queued);
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_turbo_thread_on_the_hub_leads_on_a_worker_and_sees_what_the_hub_merged() {
    within_deadline(async {
        let f = hub().await;
        let node = pair_worker(&f, "mini", 4, None).await;
        let releasing = keep_releasing(&f);
        let hold = f.tmp.join("release-lead");
        let request = SpawnTaskRequest {
            autonomy_mode: AutonomyMode::Turbo,
            prompt: Some(format!("writefile: lead.txt\nholdturn={}", hold.display())),
            ..ask(&f, None)
        };
        let lead = spawn_orchestrator_task(&f.state, request).await.unwrap().task;
        wait_until("the lead to be writing on the worker", || {
            f.get(&lead.id)
                .branch
                .and_then(|branch| worker_folder(&f, "mini", &branch))
                .is_some_and(|dir| dir.join("lead.txt").is_file())
        })
        .await;

        let slices = start_slices(&f, &lead.id, &["a", "b"]).await;
        for slice in &slices {
            let branch = slice.branch.as_deref().unwrap();
            assert_eq!(slice.base_branch, f.get(&lead.id).branch);
            assert_eq!(
                git(&f.repo, &["show", &format!("{branch}:lead.txt")]),
                "written by the mock agent"
            );
        }
        std::fs::write(&hold, "").unwrap();
        release(&f, "a");
        release(&f, "b");
        wait_until("both slices to be taken in", || {
            slices.iter().all(|s| f.get(&s.id).acknowledged_at.is_some())
        })
        .await;
        let lead = f.wait_for(&lead.id, "the lead's next turn", at_rest).await;
        releasing.abort();

        assert_eq!(lead.node_id.as_deref(), Some(node.as_str()));
        assert_eq!(lead.error, None);
        for slice in &slices {
            let slice = f.get(&slice.id);
            assert_eq!(slice.node_id.as_deref(), Some(node.as_str()));
            assert_eq!(slice.error, None);
        }
        let there = worker_folder(&f, "mini", lead.branch.as_deref().unwrap()).unwrap();
        for file in ["lead.txt", "a.txt", "b.txt"] {
            assert!(in_lead_branch(&f, &lead, file), "{file} on the hub");
            assert!(there.join(file).is_file(), "{file} on the worker");
        }
        assert_eq!(git(&there, &["status", "--porcelain"]), "");
    })
    .await;
}

async fn on_a_worker(f: &Fixture, node: &str) -> OrchTask {
    let task = spawn_orchestrator_task(&f.state, ask(f, Some(node))).await.unwrap().task;
    f.wait_for(&task.id, "the first turn on the worker", at_rest).await
}

async fn set_mode(f: &Fixture, id: &str, mode: &str) -> (u16, serde_json::Value) {
    f.post(
        &format!("/api/orchestrator/tasks/{id}/autonomy"),
        Some(json!({ "autonomy_mode": mode })),
    )
    .await
}

#[tokio::test]
async fn a_thread_on_a_worker_switches_to_turbo_and_back_without_losing_slices() {
    within_deadline(async {
        for turned_off in [false, true] {
            let f = fixture().await;
            unlimited(&f);
            let node = pair_worker(&f, "mini", 4, None).await;
            let releasing = keep_releasing(&f);
            let lead = on_a_worker(&f, &node).await;
            assert_eq!(set_mode(&f, &lead.id, "turbo").await.0, 200);

            let slices = start_slices(&f, &lead.id, &["a", "b"]).await;
            if turned_off {
                assert_eq!(set_mode(&f, &lead.id, "off").await.0, 200);
            }
            release(&f, "a");
            release(&f, "b");
            wait_until("both slices to be taken in", || {
                slices.iter().all(|s| f.get(&s.id).acknowledged_at.is_some())
            })
            .await;
            let lead = f.wait_for(&lead.id, "the lead's next turn", at_rest).await;
            releasing.abort();

            assert_eq!(lead.node_id.as_deref(), Some(node.as_str()));
            assert_eq!(lead.error, None);
            let there = worker_folder(&f, "mini", lead.branch.as_deref().unwrap()).unwrap();
            for file in ["done.txt", "a.txt", "b.txt"] {
                assert!(in_lead_branch(&f, &lead, file), "{file} here");
                assert!(there.join(file).is_file(), "{file} on the worker");
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_worker_that_cannot_take_merged_slices_is_not_asked_to_lead() {
    within_deadline(async {
        let f = fixture().await;
        unlimited(&f);
        let node = pair_worker(&f, "mini", 4, None).await;
        let thread = on_a_worker(&f, &node).await;
        let mut record = f.state.db.get_worker_node(&node).unwrap().unwrap();
        record.capabilities.supports_turbo_leads = false;
        f.state
            .db
            .update_worker_node_runtime(
                &node,
                record.status,
                Some(&record.capabilities),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let (status, _) = set_mode(&f, &thread.id, "turbo").await;

        assert_eq!(status, 409);
        let why = switch_refusal(&f.state, &f.get(&thread.id)).unwrap();
        assert!(why.contains("mini needs to be updated"), "{why}");
        assert_eq!(f.get(&thread.id).autonomy_mode, AutonomyMode::Off);
    })
    .await;
}

#[tokio::test]
async fn an_action_on_every_machine_runs_on_a_hub_without_project_work() {
    within_deadline(async {
        let f = hub().await;
        no_project_work(&f);
        let request = SpawnTaskRequest {
            project_id: None,
            prompt: Some("Clear the unused threads".into()),
            ..ask(&f, Some("every"))
        };
        let run = spawn_orchestrator_task(&f.state, request).await.unwrap().task;
        assert_eq!(run.status, OrchTaskStatus::NeedsDecision);
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/machine-run/start", run.id),
                Some(json!({ "node_ids": ["local"] })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        f.wait_for(&run.id, "the hub to finish its part", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await;
        let subs = store::list_subthreads(&f.state.db, &run.id).unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].node_id, None);
        assert!(store::has_run_here(&f.state.db, &subs[0].id).unwrap());
    })
    .await;
}

#[tokio::test]
async fn a_turn_held_for_an_update_waits_for_a_worker_once_the_hub_is_unpicked() {
    within_deadline(async {
        let f = hub().await;
        let task = f.bare_thread("Picked the hub, then changed to Auto", None);
        store::hold_prompt(&f.state.db, &task.id, "writefile: done.txt").unwrap();
        store::set_queued_start(
            &f.state.db,
            &task.id,
            &store::QueuedStart {
                attachments: Vec::new(),
                restart_resume: false,
                held: Some(store::HeldTurn::default()),
            },
        )
        .unwrap();

        assert_eq!(start_retargeted_queued_task(&f.state, &task.id).await, Ok(false));
        let waiting = f.get(&task.id);
        assert_eq!(waiting.status, OrchTaskStatus::Queued);
        assert_eq!(waiting.queue_reason.as_deref(), Some(WAITS));

        let node = pair_worker(&f, "mini", 4, None).await;
        let releasing = keep_releasing(&f);
        let done = f.wait_for(&task.id, "the held turn to run", at_rest).await;
        releasing.abort();
        assert_eq!((done.node_id, done.error), (Some(node), None));
    })
    .await;
}

#[tokio::test]
async fn hub_without_project_work_blocks_followup_and_held_local_turn() {
    within_deadline(async {
        let f = hub().await;
        no_project_work(&f);

        let source = f.bare_thread("Source thread", Some(&f.project_id));
        let before = threads(&f);
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/spawn-followup", source.id),
                Some(json!({
                    "prompt": "Continue on hub",
                    "requested_node_id": "hub"
                })),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(threads(&f), before);

        let pinned = f.bare_thread("Held before hub disabled project work", Some(&f.project_id));
        f.patch(
            &pinned.id,
            UpdateOrchTaskParams {
                requested_node_id: Some(Some("local".into())),
                ..Default::default()
            },
        );
        store::hold_prompt(&f.state.db, &pinned.id, "writefile: done.txt").unwrap();
        store::set_queued_start(
            &f.state.db,
            &pinned.id,
            &store::QueuedStart {
                attachments: Vec::new(),
                restart_resume: false,
                held: Some(store::HeldTurn::default()),
            },
        )
        .unwrap();

        assert_eq!(start_retargeted_queued_task(&f.state, &pinned.id).await, Ok(false));
        let waiting = f.get(&pinned.id);
        assert_eq!(waiting.status, OrchTaskStatus::Queued);
        assert_eq!(waiting.queue_reason.as_deref(), Some(NO_PROJECT_WORK));
        assert!(!f.state.orchestrator.is_task_active(&pinned.id).await);
    })
    .await;
}

#[tokio::test]
async fn resuming_a_hub_pinned_thread_without_project_work_returns_409_until_retargeted() {
    within_deadline(async {
        let f = hub().await;
        let task = spawn_orchestrator_task(&f.state, ask(&f, Some("hub")))
            .await
            .unwrap()
            .task;
        let first = f.wait_for(&task.id, "initial hub turn", at_rest).await;
        assert_eq!((first.node_id, first.error), (None, None));
        assert!(store::has_run_here(&f.state.db, &task.id).unwrap());

        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Failed),
                error: Some(Some("Claude Code needs Node.js to run.".into())),
                ..Default::default()
            },
        );
        no_project_work(&f);

        let (status, body) = f
            .post(&format!("/api/orchestrator/tasks/{}/resume", task.id), None)
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"].as_str(), Some(NO_PROJECT_WORK));

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "Try again" })),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"].as_str(), Some(NO_PROJECT_WORK));

        let node = pair_worker(&f, "mini", 4, None).await;
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/node", task.id),
                Some(json!({ "requested_node_id": node })),
            )
            .await;
        assert_eq!(status, 200, "{body}");

        let (status, body) = f
            .post(&format!("/api/orchestrator/tasks/{}/resume", task.id), None)
            .await;
        assert_eq!(status, 200, "{body}");
        let done = f.wait_for(&task.id, "resumed turn on worker", at_rest).await;
        assert_eq!(done.node_id.as_deref(), Some(node.as_str()));
        assert_eq!(done.error, None);
    })
    .await;
}

#[tokio::test]
async fn resuming_a_failed_hub_thread_on_auto_moves_to_a_worker_when_project_work_is_off() {
    within_deadline(async {
        let f = hub().await;
        let queued_task = spawn_orchestrator_task(&f.state, ask(&f, Some("hub")))
            .await
            .unwrap()
            .task;
        let _ = f.wait_for(&queued_task.id, "first hub turn", at_rest).await;
        f.patch(
            &queued_task.id,
            UpdateOrchTaskParams {
                requested_node_id: Some(None),
                status: Some(OrchTaskStatus::Failed),
                error: Some(Some("Claude Code needs Node.js to run.".into())),
                ..Default::default()
            },
        );

        let immediate_task = spawn_orchestrator_task(&f.state, ask(&f, Some("hub")))
            .await
            .unwrap()
            .task;
        let _ = f
            .wait_for(&immediate_task.id, "second hub turn", at_rest)
            .await;
        f.patch(
            &immediate_task.id,
            UpdateOrchTaskParams {
                requested_node_id: Some(None),
                status: Some(OrchTaskStatus::Failed),
                error: Some(Some("Claude Code needs Node.js to run.".into())),
                ..Default::default()
            },
        );

        no_project_work(&f);

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/resume", queued_task.id),
                None,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let waiting = f.get(&queued_task.id);
        assert_eq!(waiting.status, OrchTaskStatus::Queued);
        assert_eq!(waiting.error, None);
        assert_eq!(waiting.queue_reason.as_deref(), Some(WAITS));

        let node = pair_worker(&f, "mini", 4, None).await;
        let releasing = keep_releasing(&f);
        let done_queued = f
            .wait_for(&queued_task.id, "queued auto thread on worker", at_rest)
            .await;
        releasing.abort();
        assert_eq!(done_queued.node_id.as_deref(), Some(node.as_str()));
        assert_eq!(done_queued.error, None);

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/resume", immediate_task.id),
                None,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let done_immediate = f
            .wait_for(
                &immediate_task.id,
                "immediate auto thread on worker",
                at_rest,
            )
            .await;
        assert_eq!(done_immediate.node_id.as_deref(), Some(node.as_str()));
        assert_eq!(done_immediate.error, None);
        let user_messages: Vec<String> = store::list_task_messages(&f.state.db, &immediate_task.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content)
            .collect();
        let last_user_message = user_messages.last().map(String::as_str).unwrap_or("");
        assert!(
            last_user_message.contains("previous turn was paused or interrupted"),
            "{last_user_message}"
        );
    })
    .await;
}

#[tokio::test]
async fn rebase_in_thread_on_unplaced_hub_thread_routes_to_worker_and_returns_409_when_hub_refuses() {
    within_deadline(async {
        let f = hub().await;

        let resolved_task = spawn_orchestrator_task(&f.state, ask(&f, Some("hub")))
            .await
            .unwrap()
            .task;
        let resolved_done = f
            .wait_for(&resolved_task.id, "first hub turn for resolution", at_rest)
            .await;
        let resolved_wt = PathBuf::from(resolved_done.worktree_path.as_deref().unwrap());
        git(&resolved_wt, &["add", "done.txt"]);
        git(&resolved_wt, &["commit", "-m", "branch done"]);

        let plain_rebase_task = spawn_orchestrator_task(&f.state, ask(&f, Some("hub")))
            .await
            .unwrap()
            .task;
        let plain_done = f
            .wait_for(&plain_rebase_task.id, "second hub turn for plain rebase", at_rest)
            .await;
        let plain_wt = PathBuf::from(plain_done.worktree_path.as_deref().unwrap());
        git(&plain_wt, &["add", "done.txt"]);
        git(&plain_wt, &["commit", "-m", "branch done 2"]);

        let pinned_task = spawn_orchestrator_task(&f.state, ask(&f, Some("hub")))
            .await
            .unwrap()
            .task;
        let pinned_done = f
            .wait_for(&pinned_task.id, "third hub turn for pinned refusal", at_rest)
            .await;
        let pinned_wt = PathBuf::from(pinned_done.worktree_path.as_deref().unwrap());
        git(&pinned_wt, &["add", "done.txt"]);
        git(&pinned_wt, &["commit", "-m", "branch done 3"]);

        std::fs::write(f.repo.join("done.txt"), "from main\n").unwrap();
        git(&f.repo, &["add", "done.txt"]);
        git(&f.repo, &["commit", "-m", "main conflict"]);

        for id in [&resolved_task.id, &plain_rebase_task.id] {
            f.patch(
                id,
                UpdateOrchTaskParams {
                    requested_node_id: Some(None),
                    ..Default::default()
                },
            );
        }
        no_project_work(&f);

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/merge", resolved_task.id),
                Some(json!({
                    "strategy": "rebase_in_thread",
                    "after_resolve": "review",
                    "conflict_files": ["done.txt"]
                })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["rebased_in_thread"], json!(true));
        let waiting = f.get(&resolved_task.id);
        assert_eq!(waiting.status, OrchTaskStatus::Queued);
        assert_eq!(waiting.queue_reason.as_deref(), Some(WAITS));
        assert_eq!(
            waiting.conflict_resolution.as_ref().map(|r| r.mode),
            Some(AfterResolve::Review)
        );

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/merge", pinned_task.id),
                Some(json!({
                    "strategy": "rebase_in_thread",
                    "after_resolve": "merge",
                    "conflict_files": ["done.txt"]
                })),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"].as_str(), Some(NO_PROJECT_WORK));

        let node = pair_worker(&f, "mini", 4, None).await;
        let releasing = keep_releasing(&f);
        let done_resolved = f
            .wait_for(&resolved_task.id, "queued resolution turn on worker", at_rest)
            .await;
        releasing.abort();
        assert_eq!(done_resolved.node_id.as_deref(), Some(node.as_str()));
        assert_eq!(done_resolved.error, None);
        let resolved_msgs: Vec<String> =
            store::list_task_messages(&f.state.db, &resolved_task.id)
                .unwrap()
                .into_iter()
                .filter(|m| m.role == "user")
                .map(|m| m.content)
                .collect();
        let last_resolved_prompt = resolved_msgs.last().map(String::as_str).unwrap_or("");
        assert!(
            last_resolved_prompt.contains("Resolve the conflicts so it can merge"),
            "{last_resolved_prompt}"
        );

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/merge", plain_rebase_task.id),
                Some(json!({
                    "strategy": "rebase_in_thread",
                    "conflict_files": ["done.txt"]
                })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["rebased_in_thread"], json!(true));
        let done_plain = f
            .wait_for(
                &plain_rebase_task.id,
                "immediate plain rebase turn on worker",
                at_rest,
            )
            .await;
        assert_eq!(done_plain.node_id.as_deref(), Some(node.as_str()));
        assert_eq!(done_plain.error, None);
        let plain_msgs: Vec<String> =
            store::list_task_messages(&f.state.db, &plain_rebase_task.id)
                .unwrap()
                .into_iter()
                .filter(|m| m.role == "user")
                .map(|m| m.content)
                .collect();
        let last_plain_prompt = plain_msgs.last().map(String::as_str).unwrap_or("");
        assert!(
            last_plain_prompt.contains("resolve the conflicts cleanly"),
            "{last_plain_prompt}"
        );
    })
    .await;
}
