use super::lifecycle_fixture::{fixture, within_deadline, Fixture};
use super::nodes::worker_token_secret_key;
use super::spawn::{spawn_orchestrator_task, SpawnTaskRequest};
use super::store::{self, UpdateOrchTaskParams};
use super::types::{AutonomyMode, LoopMode, OrchLoopConfig, OrchTask, OrchTaskStatus};
use super::{machine_runs, reconcile_interrupted_tasks};
use crate::worker::protocol::{
    FinishedTurn, HubToWorkerFrame, RemoteTurnDispatch, ReturnReport, WorkerCapabilities,
    WorkerHeartbeat, WorkerNodeRecord, WorkerNodeStatus, WorkerTelemetry, WorkerToHubFrame,
    WORKER_PROTOCOL_VERSION,
};
use futures_util::{SinkExt, StreamExt};
use roger_protocol::{MachineRun, MachineRunPhase, MachineRunTarget};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

enum Step {
    Send(Box<WorkerToHubFrame>),
    DropOut,
    Return,
}

struct Worker {
    turns: Arc<Mutex<Vec<RemoteTurnDispatch>>>,
    away: Arc<Mutex<ReturnReport>>,
    steps: mpsc::UnboundedSender<Step>,
}

impl Worker {
    fn turns(&self) -> Vec<RemoteTurnDispatch> {
        self.turns.lock().unwrap().clone()
    }

    async fn turn(&self, at: usize) -> RemoteTurnDispatch {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(turn) = self.turns().get(at) {
                    return turn.clone();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the worker never got its turn")
    }

    fn step(&self, step: Step) {
        assert!(self.steps.send(step).is_ok(), "the worker is gone");
    }

    async fn end(&self, at: usize, error: Option<&str>) {
        let turn = self.turn(at).await;
        self.step(Step::Send(Box::new(WorkerToHubFrame::TaskProgress {
            task_id: turn.task_id.clone(),
            run_id: turn.run_id.clone(),
            delta: Some("Cleared 3 threads".into()),
            thought: None,
            tool_call: None,
            files_changed: false,
        })));
        self.step(Step::Send(Box::new(WorkerToHubFrame::TaskTurnFinished {
            task_id: turn.task_id,
            run_id: turn.run_id,
            outcome: if error.is_some() { "failed" } else { "completed" }.into(),
            acp_session_id: None,
            head_sha: None,
            dirty: false,
            error: error.map(str::to_string),
        })));
    }
}

fn capabilities() -> WorkerCapabilities {
    WorkerCapabilities {
        protocol_version: Some(WORKER_PROTOCOL_VERSION),
        max_concurrent_tasks: 2,
        supports_projectless_tasks: true,
        ..Default::default()
    }
}

fn telemetry() -> WorkerTelemetry {
    WorkerTelemetry {
        max_slots: 2,
        ..Default::default()
    }
}

fn record(name: &str, url: String) -> WorkerNodeRecord {
    let now = chrono::Utc::now().to_rfc3339();
    WorkerNodeRecord {
        id: format!("node_{name}"),
        worker_id: None,
        moved_to_hub: None,
        name: name.into(),
        tailscale_url: url,
        token_secret_key: worker_token_secret_key(&format!("node_{name}")),
        enabled: true,
        no_project_work: false,
        auto_sync_configs: false,
        routing_priority: 100,
        max_slots_override: None,
        status: WorkerNodeStatus::Online,
        capabilities: capabilities(),
        telemetry: telemetry(),
        synced_config_hash: None,
        synced_config_at: None,
        last_seen_at: Some(now.clone()),
        last_error: None,
        created_at: now.clone(),
        updated_at: now,
    }
}

fn heartbeat(node_id: &str) -> WorkerToHubFrame {
    WorkerToHubFrame::WorkerHeartbeat(Box::new(WorkerHeartbeat {
        node_id: node_id.into(),
        worker_version: "0.0.1".into(),
        protocol_version: WORKER_PROTOCOL_VERSION,
        hostname: node_id.into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        target: None,
        build_id: None,
        commit: None,
        can_self_update: Some(false),
        can_git_update: None,
        status: WorkerNodeStatus::Online,
        capabilities: capabilities(),
        telemetry: telemetry(),
        synced_config_hash: None,
        synced_config_at: None,
        timestamp: chrono::Utc::now().to_rfc3339(),
    }))
}

impl Fixture {
    fn unreachable(&self, name: &str, change: impl FnOnce(&mut WorkerNodeRecord)) {
        let mut node = record(name, format!("http://{name}.invalid:1"));
        change(&mut node);
        self.state.db.insert_worker_node(&node).unwrap();
    }

    async fn worker(&self, name: &str) -> Worker {
        self.enable_hub().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let node_id = format!("node_{name}");
        self.state
            .mcp
            .secrets()
            .set(&worker_token_secret_key(&node_id), "tok")
            .unwrap();
        self.state
            .db
            .insert_worker_node(&record(
                name,
                format!("http://{}", listener.local_addr().unwrap()),
            ))
            .unwrap();
        let (steps, mut inbox) = mpsc::unbounded_channel();
        let worker = Worker {
            turns: Arc::default(),
            away: Arc::default(),
            steps,
        };
        let (turns, away, id) = (worker.turns.clone(), worker.away.clone(), node_id.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    continue;
                };
                let report = std::mem::take(&mut *away.lock().unwrap());
                for frame in [WorkerToHubFrame::ReturnReport(Box::new(report)), heartbeat(&id)] {
                    let text = serde_json::to_string(&frame).unwrap();
                    let _ = socket.send(Message::Text(text.into())).await;
                }
                loop {
                    tokio::select! {
                        got = socket.next() => match got {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(HubToWorkerFrame::TaskStartTurn { dispatch, .. }) =
                                    serde_json::from_str(&text)
                                {
                                    turns.lock().unwrap().push(dispatch);
                                }
                            }
                            Some(Ok(_)) => {}
                            _ => break,
                        },
                        step = inbox.recv() => match step {
                            Some(Step::Send(frame)) => {
                                let text = serde_json::to_string(&*frame).unwrap();
                                let _ = socket.send(Message::Text(text.into())).await;
                            }
                            Some(Step::DropOut) => {
                                drop(socket);
                                while !matches!(inbox.recv().await, Some(Step::Return) | None) {}
                                break;
                            }
                            Some(Step::Return) => {}
                            None => return,
                        },
                    }
                }
            }
        });
        self.state
            .workers
            .ensure_connection(self.state.clone(), node_id.clone())
            .await;
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let node = self.state.db.get_worker_node(&node_id).unwrap().unwrap();
                if node.capabilities.hostname.as_deref() == Some(node_id.as_str())
                    && node.status == WorkerNodeStatus::Online
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the worker never came online");
        worker
    }

    fn ask(&self, prompt: &str) -> SpawnTaskRequest {
        SpawnTaskRequest {
            title: "Clear unused threads".into(),
            goal: Some("Clear unused threads".into()),
            prompt: Some(prompt.into()),
            agent_id: Some("mock".into()),
            model: Some("mock-default".into()),
            requested_node_id: Some("every".into()),
            ..Default::default()
        }
    }

    async fn confirming(&self, prompt: &str) -> OrchTask {
        let outcome = spawn_orchestrator_task(&self.state, self.ask(prompt))
            .await
            .unwrap();
        assert!(!outcome.started);
        outcome.task
    }

    fn holding(&self) -> String {
        format!("holdturn={}", self.tmp.join("release-local").display())
    }

    fn release_local(&self) {
        std::fs::write(self.tmp.join("release-local"), "").unwrap();
    }

    async fn run_on(&self, id: &str, nodes: &[&str]) -> OrchTask {
        let (status, body) = self
            .post(
                &format!("/api/orchestrator/tasks/{id}/machine-run/start"),
                Some(json!({ "node_ids": nodes })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        self.get(id)
    }

    async fn again_on(&self, id: &str, node: &str) -> (u16, Value) {
        self.post(
            &format!("/api/orchestrator/tasks/{id}/machine-run/{node}/run"),
            None,
        )
        .await
    }

    fn subs(&self, id: &str) -> Vec<OrchTask> {
        store::list_subthreads(&self.state.db, id).unwrap()
    }

    async fn all_done(&self, id: &str) -> OrchTask {
        self.wait_for(id, "every machine to finish", |t| {
            t.status == OrchTaskStatus::Completed
        })
        .await
    }
}

fn run(task: &OrchTask) -> &MachineRun {
    task.machine_run.as_ref().unwrap()
}

fn on<'a>(task: &'a OrchTask, node: &str) -> &'a MachineRunTarget {
    run(task).machines.iter().find(|m| m.node_id == node).unwrap()
}

fn thread_on(task: &OrchTask, node: &str) -> String {
    on(task, node).task_id.clone().unwrap()
}

#[tokio::test]
async fn nothing_runs_until_confirmed_and_then_each_ticked_machine_gets_its_own_thread() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let studio = fx.worker("studio").await;
        let parent = fx.confirming("Clear the unused threads").await;

        assert_eq!(parent.status, OrchTaskStatus::NeedsDecision);
        assert_eq!(parent.requested_node_id, None);
        assert_eq!(run(&parent).phase, MachineRunPhase::Confirming);
        assert_eq!(run(&parent).machines.len(), 3);
        assert!(run(&parent).machines.iter().all(|m| m.ready));
        fx.stays_quiet(&parent.id).await;
        assert!(fx.subs(&parent.id).is_empty());
        assert!(mini.turns().is_empty() && studio.turns().is_empty());

        let parent = fx.run_on(&parent.id, &["local", "node_mini"]).await;
        assert_eq!(on(&parent, "node_studio").not_run.as_deref(), Some("Not run"));
        let subs = fx.subs(&parent.id);
        assert_eq!(subs.len(), 2);
        assert_eq!(
            fx.get(&thread_on(&parent, "node_mini")).requested_node_id.as_deref(),
            Some("node_mini")
        );
        let turn = mini.turn(0).await;
        assert!(turn.prompt.contains("Clear the unused threads"), "{}", turn.prompt);
        assert!(turn.context_block.contains("on **mini** only"), "{}", turn.context_block);
        mini.end(0, None).await;

        let parent = fx.all_done(&parent.id).await;
        assert!(parent.latest_summary.contains("**mini**: done"), "{}", parent.latest_summary);
        assert!(parent.latest_summary.contains("**studio**: not run"));
        assert!(studio.turns().is_empty());
        assert!(fx.prompts(&parent.id).is_empty(), "the parent never runs an agent");
    })
    .await;
}

#[tokio::test]
async fn an_autonomous_action_starts_without_confirmation() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let outcome = spawn_orchestrator_task(
            &fx.state,
            SpawnTaskRequest {
                autonomy_mode: AutonomyMode::Turbo,
                ..fx.ask("Clear the unused threads")
            },
        )
        .await
        .unwrap();

        assert!(outcome.started);
        let subs = fx.subs(&outcome.task.id);
        assert_eq!(subs.len(), 2);
        assert!(subs.iter().all(|t| t.autonomy_mode == AutonomyMode::Full));
        mini.end(0, None).await;
        fx.all_done(&outcome.task.id).await;
    })
    .await;
}

#[tokio::test]
async fn a_failed_machine_does_not_hold_up_the_rest_and_only_it_is_retried() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let studio = fx.worker("studio").await;
        let parent = fx.confirming("Clear the unused threads").await;
        let parent = fx.run_on(&parent.id, &["node_mini", "node_studio"]).await;
        mini.end(0, Some("disk is full")).await;
        studio.end(0, None).await;

        let done = fx.all_done(&parent.id).await;
        let failed = thread_on(&done, "node_mini");
        assert_eq!(fx.get(&failed).status, OrchTaskStatus::Failed);
        assert!(done.latest_summary.contains("**mini**: failed"), "{}", done.latest_summary);
        assert!(done.latest_summary.contains("**studio**: done"));
        assert_eq!(fx.again_on(&parent.id, "node_studio").await.0, 409);

        let (status, body) = fx.again_on(&parent.id, "node_mini").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(mini.turn(1).await.task_id, failed);
        assert_eq!(fx.get(&parent.id).status, OrchTaskStatus::Paused);
        assert_eq!(fx.again_on(&parent.id, "node_mini").await.0, 409);
        mini.end(1, None).await;
        fx.all_done(&parent.id).await;
        assert_eq!(studio.turns().len(), 1);
        assert_eq!(fx.subs(&parent.id).len(), 2);
    })
    .await;
}

#[tokio::test]
async fn unavailable_machines_say_why_and_an_offline_one_runs_once_it_is_back() {
    within_deadline(async {
        let fx = fixture().await;
        fx.enable_hub().await;
        fx.unreachable("asleep", |n| n.status = WorkerNodeStatus::Offline);
        fx.unreachable("off", |n| n.enabled = false);
        fx.unreachable("shut", |_| {});
        fx.unreachable("old", |n| n.capabilities.supports_projectless_tasks = false);
        fx.unreachable("bare", |n| {
            n.capabilities.agents = serde_json::from_value(json!([{ "id": "codex", "available": true }])).unwrap();
        });
        let mut settings = fx.state.db.get_settings().unwrap();
        settings.node_routing_excluded_nodes = vec!["node_shut".into()];
        fx.state.db.save_settings(&settings).unwrap();
        let mini = fx.worker("mini").await;

        let parent = fx.confirming("Clear the unused threads").await;
        let why = |node: &str| on(&parent, node).not_run.clone().unwrap_or_default();
        assert_eq!(why("node_asleep"), "Offline");
        assert_eq!(why("node_off"), "Turned off");
        assert_eq!(why("node_shut"), "Excluded");
        assert_eq!(why("node_old"), "Needs a Roger update");
        assert_eq!(why("node_bare"), "mock is not available there");

        fx.run_on(&parent.id, &["node_mini", "node_asleep"]).await;
        mini.end(0, None).await;
        let done = fx.all_done(&parent.id).await;
        assert_eq!(fx.subs(&parent.id).len(), 1);
        assert!(done.latest_summary.contains("**asleep**: not run (Offline)"));
        let (status, body) = fx.again_on(&parent.id, "node_asleep").await;
        assert_eq!(status, 409);
        assert!(body.to_string().contains("Offline"), "{body}");

        fx.state.db.delete_worker_node("node_asleep").unwrap();
        let asleep = fx.worker("asleep").await;
        machine_runs::sweep(&fx.state).await;
        assert!(on(&fx.get(&parent.id), "node_asleep").ready);
        assert_eq!(fx.again_on(&parent.id, "node_asleep").await.0, 200);
        asleep.end(0, None).await;
        fx.all_done(&parent.id).await;
        assert_eq!(mini.turns().len(), 1);
    })
    .await;
}

#[tokio::test]
async fn a_machine_that_drops_out_finishes_on_return_without_a_second_turn() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let parent = fx.confirming("Clear the unused threads").await;
        let parent = fx.run_on(&parent.id, &["node_mini"]).await;
        let turn = mini.turn(0).await;
        *mini.away.lock().unwrap() = ReturnReport {
            finished: vec![FinishedTurn {
                task_id: turn.task_id.clone(),
                run_id: turn.run_id.clone(),
                outcome: "completed".into(),
                content: "Cleared 3 threads".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        mini.step(Step::DropOut);
        fx.wait_for(&turn.task_id, "the thread to notice", |t| {
            t.current_activity.as_deref() == Some("Waiting for mini")
        })
        .await;
        assert_eq!(fx.get(&parent.id).status, OrchTaskStatus::Paused);
        assert!(store::list_decisions(&fx.state.db, None).unwrap().is_empty());

        mini.step(Step::Return);
        fx.all_done(&parent.id).await;
        assert_eq!(mini.turns().len(), 1);
    })
    .await;
}

#[tokio::test]
async fn more_machines_than_a_sub_thread_round_allows() {
    within_deadline(async {
        let fx = fixture().await;
        let mut workers = Vec::new();
        for at in 0..10 {
            workers.push(fx.worker(&format!("m{at}")).await);
        }
        let parent = fx.confirming("Clear the unused threads").await;
        let nodes: Vec<String> = (0..10).map(|at| format!("node_m{at}")).collect();
        let nodes: Vec<&str> = nodes.iter().map(String::as_str).collect();
        fx.run_on(&parent.id, &nodes).await;
        assert_eq!(fx.subs(&parent.id).len(), 10);
        for worker in &workers {
            worker.end(0, None).await;
        }
        fx.all_done(&parent.id).await;
    })
    .await;
}

#[tokio::test]
async fn a_restart_keeps_both_a_waiting_card_and_a_run_that_is_under_way() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let waiting = fx.confirming("Clear the unused threads").await;
        let started = fx.confirming("Clear the unused threads").await;
        let started = fx.run_on(&started.id, &["node_mini"]).await;
        mini.turn(0).await;

        reconcile_interrupted_tasks(&fx.state, &HashSet::new()).await;
        machine_runs::sweep(&fx.state).await;
        assert_eq!(fx.get(&waiting.id).status, OrchTaskStatus::NeedsDecision);
        assert_eq!(fx.get(&started.id).status, OrchTaskStatus::Paused);

        store::update_task(
            &fx.state.db,
            &thread_on(&started, "node_mini"),
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Failed),
                ..Default::default()
            },
        )
        .unwrap();
        machine_runs::sweep(&fx.state).await;
        assert_eq!(fx.get(&started.id).status, OrchTaskStatus::Completed);
        fx.run_on(&waiting.id, &["local"]).await;
        fx.all_done(&waiting.id).await;
    })
    .await;
}

#[tokio::test]
async fn closing_cancels_only_the_machine_still_working() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let parent = fx.confirming(&fx.holding()).await;
        let parent = fx.run_on(&parent.id, &["local", "node_mini"]).await;
        let (here, there) = (thread_on(&parent, "local"), thread_on(&parent, "node_mini"));
        mini.end(0, None).await;
        fx.wait_for(&there, "mini to finish", |t| {
            matches!(t.status, OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip)
        })
        .await;
        assert_eq!(fx.get(&parent.id).status, OrchTaskStatus::Paused);

        let (status, body) = fx.accept(&parent.id, None).await;
        assert_eq!(status, 200, "{body}");
        fx.release_local();
        assert_eq!(fx.get(&here).status, OrchTaskStatus::Cancelled);
        assert_eq!(fx.get(&there).status, OrchTaskStatus::Completed);
        assert!(fx.get(&there).acknowledged_at.is_some());
        assert!(fx.get(&parent.id).acknowledged_at.is_some());
    })
    .await;
}

#[tokio::test]
async fn cancelling_the_confirmation_leaves_nothing_behind() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let parent = fx.confirming("Clear the unused threads").await;
        let deleted = fx
            .client
            .delete(format!("{}/api/orchestrator/tasks/{}", fx.base, parent.id))
            .send()
            .await
            .unwrap();
        assert!(deleted.status().is_success());
        assert!(store::get_task(&fx.state.db, &parent.id).unwrap().is_none());
        assert!(mini.turns().is_empty());
    })
    .await;
}

#[tokio::test]
async fn work_that_needs_a_repository_is_refused_and_the_choice_is_kept() {
    within_deadline(async {
        let fx = fixture().await;
        let pinned = |change: fn(&mut SpawnTaskRequest, &Fixture)| {
            let mut ask = SpawnTaskRequest {
                requested_node_id: None,
                consume_pending_launcher_node: true,
                ..fx.ask("Tidy")
            };
            change(&mut ask, &fx);
            ask
        };
        fx.state.workers.set_pending_launcher_node(Some("every".into()));
        for ask in [
            pinned(|ask, fx| ask.project_id = Some(fx.project_id.clone())),
            pinned(|ask, _| ask.work_key = Some("ORC-7".into())),
            pinned(|ask, _| {
                ask.loop_config = Some(OrchLoopConfig {
                    mode: LoopMode::SelfCheck,
                    ..Default::default()
                });
            }),
        ] {
            let refused = spawn_orchestrator_task(&fx.state, ask).await.unwrap_err().into_message();
            assert!(refused.contains("can't run on every machine"), "{refused}");
        }
        let kept = spawn_orchestrator_task(&fx.state, pinned(|_, _| {})).await.unwrap();
        assert!(kept.task.machine_run.is_some());
    })
    .await;
}

#[tokio::test]
async fn the_card_and_its_threads_stay_put() {
    within_deadline(async {
        let fx = fixture().await;
        let mini = fx.worker("mini").await;
        let parent = fx.confirming("Clear the unused threads").await;
        let path = |id: &str, end: &str| format!("/api/orchestrator/tasks/{id}/{end}");
        assert_eq!(fx.post(&path(&parent.id, "resume"), Some(json!({}))).await.0, 409);
        assert_eq!(fx.post(&path(&parent.id, "show-results"), None).await.0, 409);
        let switch = json!({ "agent_id": "mock", "model": "mock-other", "continue_last": true });
        assert_eq!(fx.post(&path(&parent.id, "model"), Some(switch)).await.0, 409);
        assert_eq!(fx.get(&parent.id).model, "mock-default");
        let parent = fx.run_on(&parent.id, &["node_mini"]).await;
        let sub = thread_on(&parent, "node_mini");
        mini.turn(0).await;
        for id in [&parent.id, &sub] {
            let moved = fx
                .post(&path(id, "node"), Some(json!({ "requested_node_id": "local" })))
                .await;
            assert_eq!(moved.0, 409);
        }
        let added = fx
            .tool(
                "orchestrator",
                "task_spawn_subthreads",
                json!({ "parent_task_id": parent.id, "items": [{ "title": "One more", "prompt": "Go" }] }),
            )
            .await;
        assert!(added.is_err());
    })
    .await;
}

#[tokio::test]
async fn the_dispatcher_is_told_the_user_must_confirm() {
    within_deadline(async {
        let fx = fixture().await;
        let out = fx
            .tool(
                "orchestrator",
                "task_spawn",
                json!({
                    "title": "Clear unused threads",
                    "prompt": "Clear the unused threads",
                    "agent_id": "mock",
                    "model": "mock-default",
                    "requested_node_id": "every",
                }),
            )
            .await
            .unwrap();
        assert_eq!(out["awaiting_confirmation"], true, "{out}");
        assert_eq!(out["task"]["machine_run"]["phase"], "confirming");
    })
    .await;
}
