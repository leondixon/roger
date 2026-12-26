//! Ranks a thread's diff in the background once the user asks for its review guide.

use super::routes::capture_task_review_diff;
use super::store;
use super::types::OrchTask;
use crate::http::AppState;
use crate::workspace::review_ranking::{self, ChangeIntent, Ranking};

#[derive(Debug, Clone)]
pub enum ReviewJob {
    /// `rerun` records that the user asked again while the previous pass was still going.
    Running { rerun: bool },
    Failed { key: String, error: String },
}

pub fn ranking_subject(task_id: &str) -> String {
    format!("task:{task_id}")
}

pub fn job_for(state: &AppState, task_id: &str) -> Option<ReviewJob> {
    state.orchestrator.review_jobs.lock().ok()?.get(task_id).cloned()
}

pub fn schedule_ranking(state: &AppState, task_id: &str) {
    #[cfg(test)]
    if state.orchestrator.review_test_hook.lock().map_or(true, |h| h.is_none()) {
        return;
    }
    {
        let Ok(mut jobs) = state.orchestrator.review_jobs.lock() else {
            return;
        };
        if let Some(ReviewJob::Running { rerun }) = jobs.get_mut(task_id) {
            *rerun = true;
            return;
        }
        jobs.insert(task_id.to_string(), ReviewJob::Running { rerun: false });
    }
    let state = state.clone();
    let task_id = task_id.to_string();
    tokio::spawn(async move {
        loop {
            let outcome = rank_once(&state, &task_id).await;
            let Ok(mut jobs) = state.orchestrator.review_jobs.lock() else {
                return;
            };
            if matches!(jobs.get(&task_id), Some(ReviewJob::Running { rerun: true })) {
                jobs.insert(task_id.clone(), ReviewJob::Running { rerun: false });
                continue;
            }
            match outcome {
                Ok(()) => jobs.remove(&task_id),
                Err((key, error)) => {
                    eprintln!("[review_ranking] ranking failed for {task_id}: {error}");
                    jobs.insert(task_id.clone(), ReviewJob::Failed { key, error })
                }
            };
            return;
        }
    });
}

async fn rank_once(state: &AppState, task_id: &str) -> Result<(), (String, String)> {
    let task = match store::get_task(&state.db, task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return Ok(()),
        Err(e) => return Err((String::new(), e)),
    };
    let (diff, workspace) = capture_task_review_diff(state, &task, "auto").await;
    if !diff.available || diff.files.is_empty() {
        return Ok(());
    }
    let key = diff.diff_fingerprint.clone();
    let subject = ranking_subject(&task.id);
    // Changes that moved on since the user asked are left alone until they ask again.
    if !matches!(review_ranking::saved_ranking(state, &subject, &key), Some(None)) {
        return Ok(());
    }
    let rated = review_ranking::rate_diff(&workspace, &diff).await;
    let ranking = if review_ranking::needs_model(&rated.review) {
        let intent = task_intent(state, &task, &diff.commit_subjects);
        request(state, &task, &rated, &intent, &workspace)
            .await
            .map_err(|e| (key.clone(), e))?
    } else {
        Ranking::default()
    };
    review_ranking::store_ranking(state, &subject, &key, &ranking);
    Ok(())
}

async fn request(
    state: &AppState,
    task: &OrchTask,
    rated: &review_ranking::RatedDiff,
    intent: &ChangeIntent,
    workspace: &std::path::Path,
) -> Result<Ranking, String> {
    #[cfg(test)]
    {
        let hook = state.orchestrator.review_test_hook.lock().ok().and_then(|h| h.clone());
        let _ = (task, workspace);
        let prompt = review_ranking::build_prompt(&rated.review, intent, rated.guide.as_ref());
        let raw = hook.ok_or_else(|| "no test ranker".to_string())?(&prompt.user)?;
        return review_ranking::parse_ranking(&raw, &prompt);
    }
    #[cfg(not(test))]
    {
        let settings = state.db.get_settings().unwrap_or_default();
        review_ranking::request_ranking(rated, intent, &task.agent_id, workspace, &settings).await
    }
}

/// The goal plus everything the user asked for or agreed to afterwards.
fn task_intent(state: &AppState, task: &OrchTask, commit_subjects: &[String]) -> ChangeIntent {
    let mut lines = vec![format!("Goal: {}", task.goal)];
    for message in store::list_task_messages(&state.db, &task.id).unwrap_or_default() {
        if message.role == "user" {
            lines.push(format!("The user also asked: {}", message.content));
        }
    }
    for decision in store::list_decisions(&state.db, Some(&task.id)).unwrap_or_default() {
        if let Some(answer) = decision.answer {
            lines.push(format!("Agreed for \"{}\": {answer}", decision.title));
        }
    }
    for subject in commit_subjects.iter().take(12) {
        lines.push(format!("Commit: {subject}"));
    }
    ChangeIntent { title: task.title.clone(), lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::store::{CreateOrchTaskParams, UpdateOrchTaskParams};
    use crate::coordination::orchestrator::types::{OrchEvent, OrchTaskStatus};
    use crate::db::Database;
    use crate::http::build_router;
    use crate::models::{ChangeGuideResponse, RankingState};
    use crate::runtime::agent_registry::AgentRegistry;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    async fn settled(state: &AppState, task_id: &str) {
        for _ in 0..400 {
            if !matches!(job_for(state, task_id), Some(ReviewJob::Running { .. })) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("ranking did not settle");
    }

    #[tokio::test]
    async fn a_guide_is_only_generated_when_the_user_asks_for_it() {
        let tmp = std::env::temp_dir().join(format!("review-jobs-{}", uuid::Uuid::new_v4()));
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").args(args).current_dir(&repo).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "T"]);
        std::fs::write(repo.join("a.rs"), "fn a() {}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "initial"]);
        std::fs::write(repo.join("a.rs"), "fn a() {\n    charge();\n}\n").unwrap();

        let db = Database::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, AgentRegistry::open(&tmp).unwrap(), tmp.clone(), 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Charge".into(),
                goal: "Charge members".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: Some(repo.to_string_lossy().to_string()),
                agent_id: "claude".into(),
                model: String::new(),
                task_class: None,
                model_tier: None,
                work_key: None,
                allow_duplicate_work_key: false,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: None,
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams { status: Some(OrchTaskStatus::Completed), ..Default::default() },
        )
        .unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        *state.orchestrator.review_test_hook.lock().unwrap() = Some(Arc::new(move |prompt: &str| {
            assert!(prompt.contains("Goal: Charge members"));
            match counter.fetch_add(1, Ordering::SeqCst) {
                0 => Err("model offline".to_string()),
                _ => Ok(r#"{"hunks":[{"id":"h1","check":"Confirm members are only charged once"}]}"#.to_string()),
            }
        }));

        let app = build_router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let client = reqwest::Client::new();
        let url = format!("http://{addr}/api/orchestrator/tasks/{}/guide", task.id);
        let read = || async { client.get(&url).send().await.unwrap().json::<ChangeGuideResponse>().await.unwrap() };
        let generate = || async {
            let resp = client.post(format!("{url}/generate")).send().await.unwrap();
            assert!(resp.status().is_success(), "{}", resp.status());
            settled(&state, &task.id).await;
        };

        // Finishing a thread and looking at it generate nothing.
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskTurnFinished {
                task_id: task.id.clone(),
                title: task.title.clone(),
                summary: String::new(),
                assistant_message: String::new(),
            },
        );
        let before = read().await;
        assert_eq!(before.review.state, RankingState::NotGenerated);
        assert!(before.review.hunks.is_empty() && before.chapters.is_empty());
        assert_eq!(before.changed_files.len(), 1, "the reader can see there is something to guide");
        assert!(job_for(&state, &task.id).is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // A failed pass keeps the rules-only guide and can be asked for again.
        generate().await;
        let failed = read().await;
        assert_eq!(failed.review.state, RankingState::Failed);
        assert_eq!(failed.review.hunks.len(), 1);
        generate().await;
        let ranked = read().await;
        assert_eq!(ranked.review.state, RankingState::Ranked);
        assert_eq!(ranked.changed_files.len(), 1);
        generate().await;
        assert_eq!(calls.load(Ordering::SeqCst), 2, "a ranked diff is not ranked again");

        // New changes need a new request.
        std::fs::write(repo.join("a.rs"), "fn a() {\n    charge_twice();\n}\n").unwrap();
        let moved_on = read().await;
        assert_eq!(moved_on.review.state, RankingState::NotGenerated);
        assert_eq!(moved_on.changed_files.len(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
