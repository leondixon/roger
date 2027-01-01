//! Resumes the threads a backend restart cut off.
use super::bus::has_remaining_pending_gates;
use super::store::{self, QueuedStart, UpdateOrchTaskParams};
use super::ticket_manager::start_or_hold;
use super::types::{LoopPhase, OrchEvent, OrchTask, OrchTaskStatus};
use crate::state::AppState;
use std::collections::HashSet;
use std::time::Duration;

const MAX_RESUMES_IN_A_ROW: i64 = 3;
/// A resume older than this no longer counts towards the limit.
const RESUME_WINDOW_MINUTES: i64 = 10;
const START_GAP: Duration = Duration::from_millis(500);

const RESTART_RESUME_PROMPT: &str = "Roger's backend restarted and cut off your last turn. This is an automatic message, not a new request. Messages above may repeat ones you already acted on. Check the workspace and your last steps before redoing anything, then continue the same task. Stay in the same stage: if your plan is not approved yet, do not edit files. If you were waiting for an approval, ask again.";

pub struct ClaimedThreads {
    pub ids: Vec<String>,
    waiting: Vec<String>,
    claimed_at: String,
}

fn publish(state: &AppState, task: OrchTask) {
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task });
}

fn recent_resume_count(task: &OrchTask) -> i64 {
    let is_recent = task
        .auto_resumed_at
        .as_deref()
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .is_some_and(|at| {
            chrono::Utc::now().signed_duration_since(at)
                < chrono::Duration::minutes(RESUME_WINDOW_MINUTES)
        });
    if is_recent {
        task.auto_resume_count
    } else {
        0
    }
}

async fn was_cut_off(state: &AppState, task: &OrchTask, handed_off: bool) -> bool {
    if task.has_active_loop()
        && task
            .loop_state
            .as_ref()
            .is_some_and(|s| matches!(s.phase, LoopPhase::Checking | LoopPhase::WaitingRetry))
    {
        return true;
    }
    match task.status {
        OrchTaskStatus::Running => true,
        OrchTaskStatus::NeedsApproval => !has_remaining_pending_gates(state, &task.id).await,
        // Cancelling a turn for a shutdown can settle its open approval first, which pauses it.
        OrchTaskStatus::Paused | OrchTaskStatus::Queued => handed_off,
        _ => false,
    }
}

/// Marks every thread the restart cut off before any of them starts, so another restart in
/// between still finds them. Dev reloads always resume and never count towards the limit.
pub async fn claim_interrupted_threads(
    state: &AppState,
    reload_ids: &[String],
    shutdown_ids: &[String],
) -> ClaimedThreads {
    let claimed_at = store::now_rfc3339();
    let mut claimed = ClaimedThreads {
        ids: Vec::new(),
        waiting: Vec::new(),
        claimed_at: claimed_at.clone(),
    };
    let (tasks, enabled) = match (
        store::list_tasks_here(&state.db),
        state.db.get_settings(),
    ) {
        (Ok(tasks), Ok(settings)) => (tasks, settings.auto_resume_threads),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("[orchestrator] cannot look for threads to resume: {e}");
            return claimed;
        }
    };

    match store::list_waiting_in_line_ids(&state.db) {
        Ok(ids) => claimed.waiting = ids,
        Err(e) => eprintln!("[orchestrator] cannot look for waiting threads: {e}"),
    }
    match store::list_compute_queued_tasks(&state.db) {
        Ok(compute_queued) => {
            for task in compute_queued {
                if !claimed.waiting.contains(&task.id) {
                    claimed.waiting.push(task.id);
                }
            }
        }
        Err(e) => eprintln!("[orchestrator] cannot look for compute-queued threads: {e}"),
    }

    let mut interrupted = Vec::new();
    for task in tasks {
        if task.status == OrchTaskStatus::Queued && task.compute_paused_at.is_some() {
            if !claimed.waiting.contains(&task.id) {
                claimed.waiting.push(task.id);
            }
            continue;
        }
        match store::awaited_run_for_task(&state.db, &task.id) {
            Ok(Some(run)) => {
                if matches!(
                    task.status,
                    OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
                ) {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                    super::runner::wait_for_worker(state, &task, &run.node_id);
                }
                claimed.waiting.push(task.id);
                continue;
            }
            Ok(None) => {}
            Err(e) => eprintln!("[orchestrator] cannot look for the run of {}: {e}", task.id),
        }
        let reloaded = reload_ids.contains(&task.id);
        if claimed.waiting.contains(&task.id)
            || !(reloaded || enabled)
            || task.is_blocked()
            || state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }
        let handed_off = reloaded || shutdown_ids.contains(&task.id);
        if was_cut_off(state, &task, handed_off).await {
            interrupted.push((task, reloaded));
        }
    }
    interrupted.sort_by(|(a, _), (b, _)| b.updated_at.cmp(&a.updated_at));

    for (task, reloaded) in interrupted {
        let count = recent_resume_count(&task);
        let over_limit = !reloaded && count >= MAX_RESUMES_IN_A_ROW;
        state.orchestrator.clear_queued_merge_state(&task.id).await;
        state.orchestrator.clear_live_transcript(&task.id).await;
        let mut patch = UpdateOrchTaskParams {
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            ..Default::default()
        };
        if over_limit {
            patch.status = Some(OrchTaskStatus::Paused);
            patch.current_activity = Some(Some("Paused after repeated restarts".to_string()));
            patch.auto_resumed_at = Some(None);
            patch.auto_resume_count = Some(0);
            if let Some(mut loop_state) = task
                .loop_state
                .clone()
                .filter(|s| matches!(s.phase, LoopPhase::Checking | LoopPhase::WaitingRetry))
            {
                loop_state.phase = LoopPhase::Idle;
                patch.loop_state = Some(Some(loop_state));
            }
        } else {
            patch.status = Some(OrchTaskStatus::Running);
            patch.current_activity = Some(Some("Resuming after restart…".to_string()));
            patch.auto_resumed_at = Some(Some(claimed_at.clone()));
            patch.auto_resume_count = Some(if reloaded { count } else { count + 1 });
            if let Some(mut loop_state) = task
                .loop_state
                .clone()
                .filter(|s| matches!(s.phase, LoopPhase::Checking | LoopPhase::WaitingRetry))
            {
                loop_state.iteration = loop_state.iteration.max(1);
                loop_state.phase = LoopPhase::Running;
                patch.loop_state = Some(Some(loop_state));
            }
        }
        match store::update_task(&state.db, &task.id, patch) {
            Ok(Some(updated)) => {
                if over_limit {
                    if let Err(e) = super::subthreads::hold_parent_of(state, &updated) {
                        eprintln!(
                            "[orchestrator] failed to hold the parent of {}: {e}",
                            updated.id
                        );
                    }
                } else {
                    claimed.ids.push(updated.id.clone());
                }
                publish(state, updated);
            }
            Ok(None) => {}
            Err(e) => eprintln!("[orchestrator] cannot resume {}: {e}", task.id),
        }
    }
    claimed
}

impl ClaimedThreads {
    pub fn id_set(&self) -> HashSet<String> {
        self.ids.iter().chain(&self.waiting).cloned().collect()
    }

    /// False once the user stopped or messaged the thread while it waited in line.
    async fn still_waiting(&self, state: &AppState, id: &str) -> bool {
        let Ok(Some(task)) = store::get_task(&state.db, id) else {
            return false;
        };
        task.status == OrchTaskStatus::Running
            && task.auto_resumed_at.as_deref() == Some(self.claimed_at.as_str())
            && !state.orchestrator.is_task_active(id).await
            && !state.orchestrator.is_merge_active(id).await
    }

    pub async fn start(self, state: &AppState) {
        for (i, id) in self.ids.iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(START_GAP).await;
            }
            let starts = state.orchestrator.lock_starts().await;
            if !self.still_waiting(state, id).await {
                continue;
            }
            let start = QueuedStart {
                attachments: Vec::new(),
                restart_resume: true,
                held: None,
            };
            let resumed = start_or_hold(state, id, RESTART_RESUME_PROMPT.to_string(), start).await;
            drop(starts);
            let Err(err) = resumed else {
                continue;
            };
            if err.contains("already running") {
                continue;
            }
            eprintln!("[orchestrator] could not resume {id} after restart: {err}");
            if let Err(e) = pause_unresumable(state, id, &err) {
                eprintln!("[orchestrator] failed to pause {id}: {e}");
            }
        }
    }
}

pub(super) fn pause_unresumable(state: &AppState, id: &str, error: &str) -> Result<(), String> {
    let paused = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            current_activity: Some(Some(format!("Could not resume after restart: {error}"))),
            auto_resumed_at: Some(None),
            auto_resume_count: Some(0),
            ..Default::default()
        },
    )?;
    if let Some(task) = paused {
        publish(state, task);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::reconcile_stale_runtime_tasks;
    use crate::orchestrator::routes::reconcile_interrupted_tasks;
    use crate::orchestrator::store::CreateOrchTaskParams;
    use crate::orchestrator::types::{AfterResolve, ConflictResolution};
    use crate::models::PatchSettingsReq;

    struct Fixture {
        state: AppState,
        dir: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Fixture {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("roger-restart-resume-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let db = crate::db::Database::open(&dir).unwrap();
            let agents = crate::runtime::agent_registry::AgentRegistry::open(&dir).unwrap();
            agents.register_fast_mock();
            let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
            Self { state, dir }
        }

        fn thread(&self, status: OrchTaskStatus) -> String {
            let task = store::create_task(
                &self.state.db,
                CreateOrchTaskParams {
                    title: format!("{status:?}"),
                    goal: "Work".into(),
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            self.patch(
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(status),
                    ..Default::default()
                },
            );
            task.id
        }

        fn patch(&self, id: &str, patch: UpdateOrchTaskParams) {
            store::update_task(&self.state.db, id, patch).unwrap();
        }

        fn get(&self, id: &str) -> OrchTask {
            store::get_task(&self.state.db, id).unwrap().unwrap()
        }

        fn resumed_minutes_ago(&self, id: &str, minutes: i64, count: i64) {
            let at = chrono::Utc::now() - chrono::Duration::minutes(minutes);
            self.patch(
                id,
                UpdateOrchTaskParams {
                    auto_resumed_at: Some(Some(at.to_rfc3339())),
                    auto_resume_count: Some(count),
                    ..Default::default()
                },
            );
        }

        fn resume_prompts(&self, id: &str) -> usize {
            store::list_task_messages(&self.state.db, id)
                .unwrap()
                .iter()
                .filter(|m| m.content == RESTART_RESUME_PROMPT)
                .count()
        }
    }

    #[tokio::test]
    async fn claims_only_threads_the_restart_cut_off() {
        use OrchTaskStatus::*;
        let f = Fixture::new();
        let running = f.thread(Running);
        let approval = f.thread(NeedsApproval);
        let untouched: Vec<(String, OrchTaskStatus)> = [
            NeedsDecision, Paused, Queued, Testing, ReadyToShip, Shipping, Completed, Failed,
            Cancelled,
        ]
        .into_iter()
        .map(|status| (f.thread(status), status))
        .collect();

        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;

        // Most recently active first.
        assert_eq!(claimed.ids, vec![approval.clone(), running.clone()]);
        for id in [&running, &approval] {
            let task = f.get(id);
            assert_eq!(task.status, Running);
            assert_eq!(task.auto_resumed_at.as_deref(), Some(claimed.claimed_at.as_str()));
            assert_eq!(task.auto_resume_count, 1);
        }
        for (id, status) in untouched {
            assert_eq!(f.get(&id).status, status);
            assert!(f.get(&id).auto_resumed_at.is_none());
        }
    }

    #[tokio::test]
    async fn handed_off_threads_resume_even_if_shutdown_paused_them_but_not_if_they_handed_over() {
        let f = Fixture::new();
        let paused = f.thread(OrchTaskStatus::Paused);
        let decision = f.thread(OrchTaskStatus::NeedsDecision);
        let ready = f.thread(OrchTaskStatus::ReadyToShip);
        let ids = [paused.clone(), decision, ready];
        let claimed = claim_interrupted_threads(&f.state, &[], &ids).await;
        assert_eq!(claimed.ids, vec![paused]);
    }

    #[tokio::test]
    async fn turning_the_setting_off_leaves_only_dev_reloads_resuming() {
        let f = Fixture::new();
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                auto_resume_threads: Some(false),
                ..Default::default()
            })
            .unwrap();
        let crashed = f.thread(OrchTaskStatus::Running);
        let quit = f.thread(OrchTaskStatus::Running);
        let reloaded = f.thread(OrchTaskStatus::Running);
        let claimed =
            claim_interrupted_threads(&f.state, std::slice::from_ref(&reloaded), std::slice::from_ref(&quit)).await;
        assert_eq!(claimed.ids, vec![reloaded]);
        assert!(f.get(&crashed).auto_resumed_at.is_none());
        assert!(f.get(&quit).auto_resumed_at.is_none());
    }

    #[tokio::test]
    async fn repeated_restarts_stop_resuming_until_the_window_passes() {
        let f = Fixture::new();
        let looping = f.thread(OrchTaskStatus::Running);
        for expected in 1..=MAX_RESUMES_IN_A_ROW {
            let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
            assert_eq!(claimed.ids, vec![looping.clone()]);
            assert_eq!(f.get(&looping).auto_resume_count, expected);
        }
        assert!(claim_interrupted_threads(&f.state, &[], &[]).await.ids.is_empty());
        let stopped = f.get(&looping);
        assert_eq!(stopped.status, OrchTaskStatus::Paused);
        assert_eq!(
            stopped.current_activity.as_deref(),
            Some("Paused after repeated restarts")
        );
        assert!(stopped.auto_resumed_at.is_none());

        let old = f.thread(OrchTaskStatus::Running);
        f.resumed_minutes_ago(&old, RESUME_WINDOW_MINUTES + 1, MAX_RESUMES_IN_A_ROW);
        let reloaded = f.thread(OrchTaskStatus::Running);
        f.resumed_minutes_ago(&reloaded, 1, MAX_RESUMES_IN_A_ROW);
        let claimed = claim_interrupted_threads(&f.state, std::slice::from_ref(&reloaded), &[]).await;
        assert_eq!(claimed.id_set(), HashSet::from([old.clone(), reloaded.clone()]));
        assert_eq!(f.get(&old).auto_resume_count, 1);
        assert_eq!(f.get(&reloaded).auto_resume_count, MAX_RESUMES_IN_A_ROW);
    }

    #[tokio::test]
    async fn a_thread_stopped_or_messaged_while_in_line_is_not_started() {
        let f = Fixture::new();
        let stopped = f.thread(OrchTaskStatus::Running);
        let messaged = f.thread(OrchTaskStatus::Running);
        let waiting = f.thread(OrchTaskStatus::Running);
        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;

        crate::orchestrator::routes::stop_task_impl(&f.state, &stopped)
            .await
            .unwrap();
        super::super::runner::spawn_task_turn(f.state.clone(), messaged.clone(), "Hi".into())
            .await
            .unwrap();
        let after_message = f.get(&messaged);
        assert!(after_message.auto_resumed_at.is_none());
        assert_eq!(after_message.auto_resume_count, 0);

        claimed.start(&f.state).await;
        assert_eq!(f.resume_prompts(&stopped), 0);
        assert_eq!(f.get(&stopped).status, OrchTaskStatus::Paused);
        assert_eq!(f.resume_prompts(&messaged), 0);
        assert_eq!(f.resume_prompts(&waiting), 1);
        for id in [&messaged, &waiting] {
            f.state.orchestrator.stop_active_task(id).await;
        }
    }

    #[tokio::test]
    async fn a_finished_turn_clears_the_count() {
        let f = Fixture::new();
        // The mock agent asks for permission when a prompt mentions approval, as this one does.
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                acp_permission_mode: Some("bypass".into()),
                ..Default::default()
            })
            .unwrap();
        let id = f.thread(OrchTaskStatus::Running);
        claim_interrupted_threads(&f.state, &[], &[])
            .await
            .start(&f.state)
            .await;
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while f.state.orchestrator.is_task_active(&id).await || f.get(&id).auto_resumed_at.is_some()
        {
            assert!(std::time::Instant::now() < deadline, "turn never finished: {:?}", f.get(&id));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let task = f.get(&id);
        assert_eq!(task.auto_resume_count, 0);
        assert_ne!(task.status, OrchTaskStatus::Failed, "{:?}", task.error);
        assert_eq!(f.resume_prompts(&id), 1);
    }

    #[tokio::test]
    async fn a_thread_that_cannot_start_is_paused_with_the_reason() {
        let f = Fixture::new();
        let id = f.thread(OrchTaskStatus::Running);
        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
        f.state
            .db
            .with_conn(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER no_messages BEFORE INSERT ON orch_task_messages
                     BEGIN SELECT RAISE(FAIL, 'disk is full'); END;",
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        claimed.start(&f.state).await;
        let task = f.get(&id);
        assert_eq!(task.status, OrchTaskStatus::Paused);
        assert!(task.auto_resumed_at.is_none());
        let reason = task.current_activity.unwrap();
        assert!(reason.starts_with("Could not resume after restart:"), "{reason}");
        assert!(reason.contains("disk is full"), "{reason}");
    }

    fn cap(f: &Fixture, threads: u32) {
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_max_concurrent_tasks: Some(threads),
                ..Default::default()
            })
            .unwrap();
    }

    async fn active<'a>(f: &Fixture, ids: &'a [String]) -> Vec<&'a String> {
        let mut active = Vec::new();
        for id in ids {
            if f.state.orchestrator.is_task_active(id).await {
                active.push(id);
            }
        }
        active
    }

    #[tokio::test]
    async fn cut_off_threads_over_the_cap_wait_and_resume_as_resumes() {
        let f = Fixture::new();
        cap(&f, 1);
        let ids: Vec<String> = (0..3).map(|_| f.thread(OrchTaskStatus::Running)).collect();
        for id in &ids {
            f.patch(
                id,
                UpdateOrchTaskParams {
                    conflict_resolution: Some(Some(ConflictResolution {
                        mode: AfterResolve::Merge,
                        base_branch: "main".into(),
                        files: Vec::new(),
                        attempts: 1,
                        original_summary: String::new(),
                        handed_over: false,
                    })),
                    ..Default::default()
                },
            );
        }
        claim_interrupted_threads(&f.state, &[], &[])
            .await
            .start(&f.state)
            .await;

        let running = active(&f, &ids).await;
        assert_eq!(running.len(), 1);
        let running = running[0].clone();
        for id in ids.iter().filter(|id| **id != running) {
            let task = f.get(id);
            assert_eq!(task.status, OrchTaskStatus::Queued);
            assert!(task.queue_reason.is_some());
            assert_eq!(task.auto_resume_count, 1);
            assert_eq!(f.resume_prompts(id), 0);
        }

        f.state.orchestrator.stop_active_task(&running).await;
        assert!(super::super::ticket_manager::release_next_cap_queued(&f.state).await);
        let released = active(&f, &ids).await[0].clone();
        assert_ne!(released, running);
        let task = f.get(&released);
        assert_eq!(f.resume_prompts(&released), 1);
        assert_eq!(task.auto_resume_count, 1);
        assert!(task.auto_resumed_at.is_some());
        assert!(task.conflict_resolution.is_some());
        f.state.orchestrator.stop_active_task(&released).await;
    }

    #[tokio::test]
    async fn a_queued_resume_survives_another_restart() {
        let f = Fixture::new();
        cap(&f, 1);
        let ids = [
            f.thread(OrchTaskStatus::Running),
            f.thread(OrchTaskStatus::Running),
        ]
        .to_vec();
        claim_interrupted_threads(&f.state, &[], &[])
            .await
            .start(&f.state)
            .await;
        let running = active(&f, &ids).await[0].clone();
        let queued = ids.iter().find(|id| **id != running).unwrap().clone();
        f.state.orchestrator.stop_active_task(&running).await;

        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
        assert_eq!(claimed.ids, vec![running.clone()]);
        reconcile_interrupted_tasks(&f.state, &claimed.id_set()).await;
        claimed.start(&f.state).await;
        assert_eq!(active(&f, &ids).await, [&running]);
        assert_eq!(f.get(&queued).status, OrchTaskStatus::Queued);
        assert_eq!(f.get(&queued).auto_resume_count, 1);
        assert_eq!(f.resume_prompts(&queued), 0);

        f.state.orchestrator.stop_active_task(&running).await;
        assert!(super::super::ticket_manager::release_next_cap_queued(&f.state).await);
        assert_eq!(f.resume_prompts(&queued), 1);
        f.state.orchestrator.stop_active_task(&queued).await;
    }

    #[tokio::test]
    async fn compute_paused_and_compute_queued_tasks_survive_restart_reconciliation() {
        let f = Fixture::new();
        let compute_paused = f.thread(OrchTaskStatus::Queued);
        store::hold_prompt(&f.state.db, &compute_paused, "resume paused work").unwrap();
        store::set_queue_reason(
            &f.state.db,
            &compute_paused,
            Some("Paused for compute: CPU 95% >= 80% cap"),
        )
        .unwrap();
        f.patch(
            &compute_paused,
            UpdateOrchTaskParams {
                compute_paused_at: Some(Some(store::now_rfc3339())),
                ..Default::default()
            },
        );

        let compute_queued = f.thread(OrchTaskStatus::Queued);
        store::hold_prompt(&f.state.db, &compute_queued, "queued work").unwrap();
        store::set_queue_reason(&f.state.db, &compute_queued, Some("Worker offline")).unwrap();

        let orphaned_queued = f.thread(OrchTaskStatus::Queued);

        let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
        assert!(claimed.ids.is_empty());
        assert!(claimed.id_set().contains(&compute_paused));
        assert!(claimed.id_set().contains(&compute_queued));
        assert!(!claimed.id_set().contains(&orphaned_queued));

        reconcile_interrupted_tasks(&f.state, &claimed.id_set()).await;

        assert_eq!(f.get(&compute_paused).status, OrchTaskStatus::Queued);
        assert!(f.get(&compute_paused).compute_paused_at.is_some());
        assert_eq!(f.get(&compute_queued).status, OrchTaskStatus::Queued);
        assert_eq!(
            f.get(&compute_queued).queue_reason.as_deref(),
            Some("Worker offline")
        );
        assert_eq!(f.get(&orphaned_queued).status, OrchTaskStatus::Paused);
    }

    #[tokio::test]
    async fn threads_waiting_for_compute_stay_queued_through_a_restart() {
        use crate::orchestrator::ticket_manager::{admit_or_queue_task, release_next_compute_queued};
        for auto_resume in [true, false] {
            let f = Fixture::new();
            f.state
                .db
                .patch_settings(PatchSettingsReq {
                    auto_resume_threads: Some(auto_resume),
                    compute_queue_paused: Some(true),
                    ..Default::default()
                })
                .unwrap();
            let prompt = format!("holdturn={}", f.dir.join("held").display());
            let never_started = f.thread(OrchTaskStatus::Queued);
            assert!(admit_or_queue_task(&f.state, &never_started, prompt.clone(), false)
                .await
                .unwrap());
            let paused = f.thread(OrchTaskStatus::Queued);
            store::hold_prompt(&f.state.db, &paused, &prompt).unwrap();
            store::set_queue_reason(&f.state.db, &paused, Some("Paused for compute: CPU 95% > 80%"))
                .unwrap();
            f.patch(
                &paused,
                UpdateOrchTaskParams {
                    compute_paused_at: Some(Some(store::now_rfc3339())),
                    ..Default::default()
                },
            );
            let unexplained = f.thread(OrchTaskStatus::Queued);

            let recovery = f.state.orchestrator.begin_startup_recovery();
            let claimed = claim_interrupted_threads(&f.state, &[], &[]).await;
            reconcile_interrupted_tasks(&f.state, &claimed.id_set()).await;
            for id in [&paused, &never_started] {
                let task = f.get(id);
                assert_eq!(task.status, OrchTaskStatus::Queued, "auto-resume {auto_resume}");
                assert!(task.queue_reason.is_some());
                assert_eq!(store::held_prompt(&f.state.db, id).unwrap().as_ref(), Some(&prompt));
            }
            assert_eq!(f.get(&unexplained).status, OrchTaskStatus::Paused);

            f.state
                .db
                .patch_settings(PatchSettingsReq {
                    compute_queue_paused: Some(false),
                    compute_caps_enabled: Some(false),
                    ..Default::default()
                })
                .unwrap();
            assert!(!release_next_compute_queued(&f.state).await);
            assert_eq!(f.get(&paused).status, OrchTaskStatus::Queued);
            claimed.start(&f.state).await;
            drop(recovery);

            assert!(release_next_compute_queued(&f.state).await);
            assert_eq!(f.get(&paused).status, OrchTaskStatus::Running);
            let sent = store::list_task_messages(&f.state.db, &paused).unwrap();
            assert!(sent.iter().any(|m| m.role == "user" && m.content == prompt), "{sent:?}");
            f.state.orchestrator.stop_active_task(&paused).await;
        }
    }

    #[tokio::test]
    async fn the_watchdog_leaves_waiting_threads_alone_until_recovery_ends() {
        let f = Fixture::new();
        let id = f.thread(OrchTaskStatus::Running);
        let recovery = f.state.orchestrator.begin_startup_recovery();
        assert_eq!(reconcile_stale_runtime_tasks(&f.state, Duration::ZERO).await, 0);
        assert_eq!(f.get(&id).status, OrchTaskStatus::Running);
        drop(recovery);
        assert_eq!(reconcile_stale_runtime_tasks(&f.state, Duration::ZERO).await, 1);
    }

    #[test]
    fn existing_databases_and_settings_pick_up_the_new_fields() {
        let f = Fixture::new();
        let id = f.thread(OrchTaskStatus::Running);
        f.state
            .db
            .with_conn(|conn| {
                conn.execute_batch(
                    "ALTER TABLE orch_tasks DROP COLUMN auto_resumed_at;
                     ALTER TABLE orch_tasks DROP COLUMN auto_resume_count;
                     INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', '{}');",
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        let reopened = crate::db::Database::open(&f.dir).unwrap();
        let task = store::get_task(&reopened, &id).unwrap().unwrap();
        assert_eq!((task.auto_resumed_at, task.auto_resume_count), (None, 0));
        assert!(reopened.get_settings().unwrap().auto_resume_threads);
    }
}
