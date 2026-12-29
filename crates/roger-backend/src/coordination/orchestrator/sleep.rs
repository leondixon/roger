use crate::coordination::state::AppState;
use crate::runtime::providers::antigravity::prune_idle_acp_workers;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

const SLEEP_CHECK_INTERVAL: Duration = Duration::from_secs(30);

pub fn spawn_sleeper(state: AppState) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(SLEEP_CHECK_INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            prune_idle_acp_workers().await;
            sleep_idle_threads(&state, Instant::now()).await;
        }
    })
}

async fn sleep_idle_threads(state: &AppState, now: Instant) -> Vec<String> {
    let idle_for = match state.db.get_settings() {
        Ok(settings) if settings.compute_sleep_idle_minutes > 0 => {
            Duration::from_secs(u64::from(settings.compute_sleep_idle_minutes) * 60)
        }
        Ok(_) => return Vec::new(),
        Err(e) => {
            eprintln!("[sleep] cannot read the idle limit: {e}");
            return Vec::new();
        }
    };
    let candidates = state
        .acp_manager
        .lock_sessions()
        .await
        .idle_chats(idle_for, now);
    let mut slept = Vec::new();
    for task_id in candidates.into_iter().filter(|id| id.starts_with("otask_")) {
        if sleep_thread(state, &task_id, idle_for, now).await {
            slept.push(task_id);
        }
    }
    slept
}

async fn sleep_thread(state: &AppState, task_id: &str, idle_for: Duration, now: Instant) -> bool {
    if state.orchestrator.is_task_active(task_id).await {
        return false;
    }
    let leftovers = state.acp_manager.snapshot_chat_processes(task_id).await;
    let detached = {
        let mut sessions = state.acp_manager.lock_sessions().await;
        if state.orchestrator.is_merge_active(task_id).await {
            return false;
        }
        state
            .orchestrator
            .while_task_idle(task_id, || sessions.detach_if_idle(task_id, idle_for, now))
            .await
            .flatten()
    };
    let Some(detached) = detached else {
        return false;
    };
    state
        .acp_manager
        .terminate_detached(detached, leftovers)
        .await;
    true
}

pub async fn stop_thread_processes(state: &AppState, task_id: &str) {
    let leftovers = state.acp_manager.snapshot_chat_processes(task_id).await;
    state.orchestrator.stop_active_task(task_id).await;
    state
        .acp_manager
        .terminate_chat_processes(task_id, leftovers)
        .await;
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, reason = "test helpers")]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::lifecycle_tests::{
        commit_file, fixture, within_deadline, Fixture,
    };
    use crate::coordination::orchestrator::settle::close_task;
    use crate::coordination::orchestrator::types::OrchTaskStatus;
    use crate::models::UpsertAgentReq;
    use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
    use crate::runtime::agent_registry::resolve_mock_acp_binary;
    use crate::runtime::process_tree;
    use std::path::{Path, PathBuf};
    use tokio::sync::{mpsc, oneshot};

    const FORGETFUL_AGENT: &str = r#"#!/usr/bin/env python3
import json, sys

for raw in sys.stdin:
    msg = json.loads(raw)
    result = {"sessionId": "forgetful-session"} if msg.get("method") == "session/new" else {}
    if "id" in msg and "method" in msg:
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
"#;

    fn mock_binary() -> PathBuf {
        resolve_mock_acp_binary().expect("run `cargo build --bin roger-mock-acp` first")
    }

    fn register(f: &Fixture, id: &str, command: &str, args: Vec<String>) {
        f.state
            .agents
            .upsert(UpsertAgentReq {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                transport: "acp".into(),
                command: command.into(),
                args,
                env: Default::default(),
                default_model: "mock-default".into(),
                enabled: true,
            })
            .unwrap();
    }

    async fn sleepy_fixture() -> Fixture {
        let f = fixture().await;
        set_idle_minutes(&f, 10);
        let script = r#"sleep 60 >/dev/null 2>&1 </dev/null & echo $! > "$1"; exec "$0""#;
        register(
            &f,
            "mock-tree",
            "/bin/sh",
            vec![
                "-c".into(),
                script.into(),
                mock_binary().to_string_lossy().to_string(),
                f.tmp.join("tool.pid").to_string_lossy().to_string(),
            ],
        );
        f
    }

    fn set_idle_minutes(f: &Fixture, minutes: u32) {
        let mut settings = f.state.db.get_settings().unwrap();
        settings.compute_sleep_idle_minutes = minutes;
        f.state.db.save_settings(&settings).unwrap();
    }

    fn minutes_from_now(minutes: u64) -> Instant {
        Instant::now() + Duration::from_secs(minutes * 60)
    }

    fn turn_request(f: &Fixture, chat_id: &str, agent_id: &str, prompt: &str) -> AcpTurnRequest {
        AcpTurnRequest {
            chat_id: chat_id.into(),
            agent_id: agent_id.into(),
            model: Some("mock-default".into()),
            project: None,
            workspace_override: Some(f.tmp.clone()),
            branch: None,
            extra_dirs: Vec::new(),
            history: Vec::new(),
            context_block: prompt.into(),
            settings: f.state.db.get_settings().unwrap(),
            attachments_dir: f.state.db.attachments_dir.clone(),
            env_overrides: Default::default(),
        }
    }

    async fn run(f: &Fixture, request: AcpTurnRequest) -> Result<(), String> {
        let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(64);
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let manager = f.state.acp_manager.clone();
        let turn = tokio::spawn(async move { manager.stream_turn(request, tx, cancel_rx).await });
        while rx.recv().await.is_some() {}
        turn.await.unwrap()
    }

    async fn turn(f: &Fixture, chat_id: &str, agent_id: &str) {
        run(f, turn_request(f, chat_id, agent_id, "hello"))
            .await
            .unwrap();
    }

    async fn live_session(f: &Fixture, chat_id: &str, agent_id: &str) -> Option<String> {
        f.state
            .acp_manager
            .get_live_session_id(chat_id, agent_id, &f.tmp.to_string_lossy())
            .await
    }

    fn agent_pid(session_id: &str) -> u32 {
        session_id.split('-').nth(2).unwrap().parse().unwrap()
    }

    fn tool_pid(dir: &Path) -> u32 {
        std::fs::read_to_string(dir.join("tool.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    async fn running(pid: u32) -> bool {
        process_tree::start_time(pid).await.is_some()
    }

    fn saved_session(f: &Fixture, chat_id: &str, agent_id: &str) -> bool {
        f.state
            .db
            .get_acp_session(chat_id, agent_id, &f.tmp.to_string_lossy())
            .unwrap()
            .is_some()
    }

    #[tokio::test]
    async fn an_idle_thread_sleeps_and_its_next_turn_resumes_the_session() {
        within_deadline(async {
            let f = sleepy_fixture().await;
            let id = f.bare_thread("sleeps", None).id;
            turn(&f, &id, "mock-tree").await;
            let session = live_session(&f, &id, "mock-tree").await.unwrap();
            let (agent, tool) = (agent_pid(&session), tool_pid(&f.tmp));

            assert!(sleep_idle_threads(&f.state, minutes_from_now(9))
                .await
                .is_empty());
            assert!(running(agent).await && running(tool).await);

            let slept = sleep_idle_threads(&f.state, minutes_from_now(11)).await;
            assert_eq!(slept, std::slice::from_ref(&id));
            assert!(!running(agent).await);
            assert!(!running(tool).await);
            assert!(live_session(&f, &id, "mock-tree").await.is_none());
            assert!(saved_session(&f, &id, "mock-tree"));

            turn(&f, &id, "mock-tree").await;
            assert_eq!(live_session(&f, &id, "mock-tree").await, Some(session));
            let fresh_tool = tool_pid(&f.tmp);
            assert_ne!(fresh_tool, tool);
            stop_thread_processes(&f.state, &id).await;
            assert!(!running(fresh_tool).await);
        })
        .await;
    }

    #[tokio::test]
    async fn busy_and_handed_back_turns_never_sleep() {
        within_deadline(async {
            let f = sleepy_fixture().await;
            let (task, _) = f.thread("still working", None).await;
            f.open_turn(&task.id, "waitcancel busy").await;
            let later = minutes_from_now(60);

            assert!(sleep_idle_threads(&f.state, later).await.is_empty());
            assert!(f
                .state
                .acp_manager
                .lock_sessions()
                .await
                .idle_chats(Duration::ZERO, later)
                .is_empty());

            f.task_complete(&task.id).await;
            assert!(f.state.orchestrator.has_turn_handed_back(&task.id).await);
            assert!(sleep_idle_threads(&f.state, later).await.is_empty());

            stop_thread_processes(&f.state, &task.id).await;
        })
        .await;
    }

    #[tokio::test]
    async fn a_turn_the_coordinator_does_not_know_about_keeps_its_permission_request() {
        within_deadline(async {
            let f = sleepy_fixture().await;
            let id = f.bare_thread("asks", None).id;
            let mut request = turn_request(&f, &id, "mock-tree", "permission please");
            request.settings.execution_mode = "Ask".into();
            let manager = f.state.acp_manager.clone();
            let asking = run(&f, request);
            let answer = async {
                while manager.list_pending_permissions().await.is_empty() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                assert!(sleep_idle_threads(&f.state, minutes_from_now(60))
                    .await
                    .is_empty());
                let pending = manager.list_pending_permissions().await;
                manager
                    .resolve_permission(
                        &pending[0].id,
                        crate::models::PermissionDecisionReq {
                            outcome: "selected".into(),
                            option_id: Some("allow_once".into()),
                        },
                    )
                    .await
                    .unwrap();
            };
            let (result, ()) = tokio::join!(asking, answer);
            result.unwrap();
            stop_thread_processes(&f.state, &id).await;
        })
        .await;
    }

    #[tokio::test]
    async fn zero_never_sleeps_and_ordinary_chats_are_left_alone() {
        within_deadline(async {
            let f = sleepy_fixture().await;
            let id = f.bare_thread("thread", None).id;
            turn(&f, &id, "mock-tree").await;
            turn(&f, "chat-ordinary", "mock").await;
            assert!(saved_session(&f, "chat-ordinary", "mock"));
            let later = minutes_from_now(60);

            set_idle_minutes(&f, 0);
            assert!(sleep_idle_threads(&f.state, later).await.is_empty());
            assert!(live_session(&f, &id, "mock-tree").await.is_some());

            set_idle_minutes(&f, 10);
            assert_eq!(sleep_idle_threads(&f.state, later).await, [id]);
            assert!(live_session(&f, "chat-ordinary", "mock").await.is_some());
            stop_thread_processes(&f.state, "chat-ordinary").await;
        })
        .await;
    }

    #[tokio::test]
    async fn an_agent_that_cannot_resume_stays_awake() {
        use std::os::unix::fs::PermissionsExt;

        within_deadline(async {
            let f = sleepy_fixture().await;
            let script = f.tmp.join("forgetful-agent.py");
            std::fs::write(&script, FORGETFUL_AGENT).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            register(&f, "forgetful", &script.to_string_lossy(), Vec::new());
            let id = f.bare_thread("forgetful", None).id;
            turn(&f, &id, "forgetful").await;
            assert!(saved_session(&f, &id, "forgetful"));

            assert!(sleep_idle_threads(&f.state, minutes_from_now(60))
                .await
                .is_empty());
            assert!(live_session(&f, &id, "forgetful").await.is_some());
            stop_thread_processes(&f.state, &id).await;
        })
        .await;
    }

    #[tokio::test]
    async fn a_turn_starting_as_the_sleeper_runs_keeps_its_process() {
        within_deadline(async {
            let f = sleepy_fixture().await;
            let id = f.bare_thread("racing", None).id;
            turn(&f, &id, "mock").await;
            for _ in 0..10 {
                let request = turn_request(&f, &id, "mock", "again");
                let (result, _) = tokio::join!(
                    run(&f, request),
                    sleep_idle_threads(&f.state, minutes_from_now(60))
                );
                result.unwrap();
            }
            stop_thread_processes(&f.state, &id).await;
        })
        .await;
    }

    struct Started {
        id: String,
        pids: Vec<u32>,
        _stray: Option<tokio::process::Child>,
    }

    async fn started(f: &Fixture, title: &str) -> Started {
        let (task, worktree) = f.thread(title, None).await;
        commit_file(&worktree, &format!("{title}.txt"), "work\n");
        turn(f, &task.id, "mock-tree").await;
        let session = live_session(f, &task.id, "mock-tree").await.unwrap();
        let mut pids = vec![agent_pid(&session), tool_pid(&f.tmp)];
        let stray = cfg!(target_os = "macos").then(|| {
            tokio::process::Command::new(mock_binary())
                .env(process_tree::CHAT_ID_ENV, &task.id)
                .stdin(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap()
        });
        pids.extend(stray.as_ref().and_then(|child| child.id()));
        f.set_status(&task.id, OrchTaskStatus::ReadyToShip);
        Started {
            id: task.id,
            pids,
            _stray: stray,
        }
    }

    async fn assert_stopped(f: &Fixture, thread: &Started) {
        for &pid in &thread.pids {
            assert!(
                !running(pid).await,
                "process {pid} of {} survived",
                thread.id
            );
        }
        assert!(live_session(f, &thread.id, "mock-tree").await.is_none());
    }

    #[tokio::test]
    async fn cancelled_and_closed_threads_leave_no_process_and_stay_resumable() {
        within_deadline(async {
            let f = sleepy_fixture().await;

            let cancelled = started(&f, "cancelled").await;
            let path = format!("/api/orchestrator/tasks/{}/cancel", cancelled.id);
            let (status, body) = f.post(&path, None).await;
            assert_eq!(status, 200, "{body}");
            assert_stopped(&f, &cancelled).await;
            assert!(saved_session(&f, &cancelled.id, "mock-tree"));

            let closed = started(&f, "closed").await;
            close_task(&f.state, &closed.id).await.unwrap();
            assert_stopped(&f, &closed).await;
            assert!(saved_session(&f, &closed.id, "mock-tree"));
        })
        .await;
    }

    #[tokio::test]
    async fn merged_and_accepted_threads_leave_no_process() {
        within_deadline(async {
            let f = sleepy_fixture().await;

            let merged = started(&f, "merged").await;
            let (status, body) = f.merge(&merged.id, None).await;
            assert_eq!(status, 200, "{body}");
            assert_stopped(&f, &merged).await;

            let accepted = started(&f, "accepted").await;
            let close = Some(serde_json::json!({ "close_unmerged": true }));
            let (status, body) = f.accept(&accepted.id, close).await;
            assert_eq!(status, 200, "{body}");
            assert_stopped(&f, &accepted).await;
        })
        .await;
    }
}
