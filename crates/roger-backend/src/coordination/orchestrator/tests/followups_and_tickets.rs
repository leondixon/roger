use super::fixtures::{spawn_test_server, init_temp_git_repo, post_json};
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchTaskParams};
use super::super::types::*;
use crate::db::Database;
use axum::http::StatusCode;
use serde_json::json;
use std::collections::HashSet;
use uuid::Uuid;

fn linear_action(id: &str, key: &str) -> super::super::types::OrchSuggestedAction {
    super::super::types::OrchSuggestedAction {
        id: id.into(),
        label: format!("Plan {key}: something"),
        description: None,
        prompt: format!("Plan {key} from https://linear.app/acme/issue/{key}."),
        kind: "plan".into(),
        work_key: None,
        project_id: None,
    }
}

#[test]
fn work_key_column_migrates_legacy_tasks_table() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-wk-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db = Database::open(&tmp).unwrap();
    let task = store::create_task(
        &db,
        CreateOrchTaskParams { title: "Old thread".into(), ..Default::default() },
    )
    .unwrap();
    db.with_conn(|conn| {
        conn.execute("ALTER TABLE orch_tasks DROP COLUMN work_key", [])
            .map_err(|e| e.to_string())?;
        store::init_orchestrator_tables(conn)
    })
    .unwrap();
    let reloaded = store::get_task(&db, &task.id).unwrap().unwrap();
    assert_eq!(reloaded.title, "Old thread");
    assert!(reloaded.work_key.is_none());
    let _ = std::fs::remove_dir_all(&tmp);
}

fn ticket_test_db() -> (Database, std::path::PathBuf) {
    let tmp = std::env::temp_dir().join(format!("roger-orch-ticket-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    (Database::open(&tmp).unwrap(), tmp)
}

fn numbered_thread(db: &Database, title: &str) -> OrchTask {
    store::create_task(db, CreateOrchTaskParams { title: title.into(), ..Default::default() })
        .unwrap()
}

fn ticket_number(db: &Database, id: &str) -> i64 {
    store::get_task(db, id).unwrap().unwrap().ticket_number
}

#[test]
fn ticket_number_column_migrates_legacy_tasks_oldest_first() {
    let (db, tmp) = ticket_test_db();
    let ids: Vec<String> = ["Newest", "Oldest", "Middle"]
        .iter()
        .map(|title| numbered_thread(&db, title).id)
        .collect();
    db.with_conn(|conn| {
        conn.execute_batch(
            "DROP TRIGGER trg_orch_tasks_ticket_number;
             DROP INDEX idx_orch_tasks_ticket_number;
             DROP TABLE orch_ticket_counter;
             ALTER TABLE orch_tasks DROP COLUMN ticket_number;
             UPDATE orch_tasks SET created_at = CASE title
                 WHEN 'Oldest' THEN '2026-01-01T00:00:00Z'
                 WHEN 'Middle' THEN '2026-01-02T00:00:00Z'
                 ELSE '2026-01-03T00:00:00Z' END;",
        )
        .map_err(|e| e.to_string())?;
        store::init_orchestrator_tables(conn)
    })
    .unwrap();
    let numbers = || ids.iter().map(|id| ticket_number(&db, id)).collect::<Vec<_>>();
    assert_eq!(numbers(), [3, 1, 2]);

    db.with_conn(store::init_orchestrator_tables).unwrap();
    assert_eq!(numbers(), [3, 1, 2]);
    assert_eq!(numbered_thread(&db, "Next").ticket_number, 4);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn ticket_numbers_are_permanent_and_never_reused() {
    let (db, tmp) = ticket_test_db();
    let first = numbered_thread(&db, "First");
    let second = numbered_thread(&db, "Second");
    assert_eq!((first.ticket_number, second.ticket_number), (1, 2));

    assert!(store::delete_task(&db, &second.id).unwrap());
    db.with_conn(store::init_orchestrator_tables).unwrap();
    assert_eq!(numbered_thread(&db, "Third").ticket_number, 3);

    store::claim_work_key(&db, &first.id, "ABC-123").unwrap();
    assert_eq!(ticket_number(&db, &first.id), 1);
    store::clear_work_key(&db, &first.id).unwrap();
    assert_eq!(ticket_number(&db, &first.id), 1);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_tasks (id, title, created_at, updated_at)
             VALUES ('otask_raw', 'Raw', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .map_err(|e| e.to_string())
    })
    .unwrap();
    let raw = store::get_task(&db, "otask_raw").unwrap().unwrap();
    assert_eq!(serde_json::to_value(&raw).unwrap()["ticket_number"], 4);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn picking_several_items_assigns_each_to_its_own_worktree_thread() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    init_temp_git_repo(&repo);
    let project = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "repo".into(),
            description: String::new(),
            path: Some(repo.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let new_search = |title: &str| {
        let t = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: title.into(),
                project_id: Some(project.id.clone()),
                base_branch: Some("main".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let mut plain = linear_action("dup", "ABC-983");
        plain.label = "Tidy docs".into();
        plain.prompt = "Tidy the docs.".into();
        store::update_task(
            &state.db,
            &t.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                suggested_actions: Some(vec![
                    linear_action("dup", "ABC-983"),
                    linear_action("b", "ABC-869"),
                    plain,
                ]),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap()
    };
    let search = new_search("Find work");
    let ids: HashSet<_> = search.suggested_actions.iter().map(|a| a.id.clone()).collect();
    assert_eq!(ids.len(), 3, "duplicate action ids are made unique");
    assert_eq!(search.suggested_actions[0].work_key.as_deref(), Some("ABC-983"));
    assert!(search.suggested_actions[2].work_key.is_none());

    let url = format!("{base}/api/orchestrator/tasks/{}/spawn-followup", search.id);
    let mut started = Vec::new();
    for act in &search.suggested_actions {
        let (status, body) = post_json(
            url.clone(),
            json!({ "action_id": act.id, "sibling_titles": ["Some other item"] }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        started.push(serde_json::from_value::<OrchTask>(body).unwrap());
    }
    let worktrees: HashSet<_> =
        started.iter().map(|t| t.worktree_path.clone().unwrap()).collect();
    assert_eq!(worktrees.len(), 3);
    assert_eq!(started[0].work_key.as_deref(), Some("ABC-983"));
    assert_eq!(
        started[2].work_key,
        Some(format!("{}/{}", search.id, search.suggested_actions[2].id))
    );
    let msgs = store::list_task_messages(&state.db, &started[0].id).unwrap();
    assert!(msgs[0].content.contains("Some other item"));

    // Another search offering the same issue is refused and told who holds it.
    let second = new_search("Find work again");
    let second_url = format!("{base}/api/orchestrator/tasks/{}/spawn-followup", second.id);
    let count = store::list_tasks(&state.db, None, None, None).unwrap().len();
    let first_id = second.suggested_actions[0].id.clone();
    let (status, body) = post_json(second_url.clone(), json!({ "action_id": first_id })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.to_string().contains("ABC-983 is already assigned"), "{body}");
    assert_eq!(store::list_tasks(&state.db, None, None, None).unwrap().len(), count);
    assert!(super::super::runner::build_assignments_block(&state.db, None).unwrap().contains("ABC-983"));

    // Cancelling releases it, and reopening the old thread does not take it back.
    super::super::task_lifecycle::cancel_task_impl(&state, &started[0].id).await.unwrap();
    let (status, body) = post_json(second_url.clone(), json!({ "action_id": first_id })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    super::super::runner::spawn_task_turn(state.clone(), started[0].id.clone(), "again".into())
        .await
        .unwrap();
    assert!(store::get_task(&state.db, &started[0].id).unwrap().unwrap().work_key.is_none());

    // Accepting releases it too.
    state.orchestrator.stop_active_task(&started[1].id).await;
    store::update_task(
        &state.db,
        &started[1].id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    let (status, body) = post_json(
        format!("{base}/api/orchestrator/tasks/{}/accept", started[1].id),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    store::check_work_key_free(&state.db, "ABC-869", None).unwrap();

    // A start that cannot create its worktree leaves no thread and no assignment behind.
    std::fs::rename(repo.join(".git/refs"), repo.join(".git/refs-off")).unwrap();
    std::fs::create_dir(repo.join(".git/refs")).unwrap();
    let count = store::list_tasks(&state.db, None, None, None).unwrap().len();
    let (status, _) = post_json(second_url, json!({ "action_id": "b" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(store::list_tasks(&state.db, None, None, None).unwrap().len(), count);
    store::check_work_key_free(&state.db, "ABC-869", None).unwrap();

    for t in store::list_tasks(&state.db, None, None, None).unwrap() {
        state.orchestrator.stop_active_task(&t.id).await;
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn next_steps_sharing_an_issue_do_not_reserve_it() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-sh-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db = Database::open(&tmp).unwrap();
    let t = store::create_task(
        &db,
        CreateOrchTaskParams { title: "Audit".into(), ..Default::default() },
    )
    .unwrap();
    let updated = store::update_task(
        &db,
        &t.id,
        store::UpdateOrchTaskParams {
            suggested_actions: Some(vec![
                linear_action("a", "ABC-1"),
                linear_action("b", "ABC-1"),
            ]),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    assert!(updated.suggested_actions.iter().all(|a| a.work_key.is_none()));
    store::claim_work_key(&db, &t.id, "ABC-5").unwrap();
    let other = store::create_task(
        &db,
        CreateOrchTaskParams { title: "Other".into(), ..Default::default() },
    )
    .unwrap();
    assert!(store::claim_work_key(&db, &other.id, "ABC-5").is_err());
    assert!(store::normalize_work_key("not a key").is_err());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn audit_suggested_actions_persist_and_spawn_followup_seeds_plan_thread() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let audit_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Audit: Unit-Family Parsing".into(),
            goal: "Inspect unit alias handling".into(),
            project_id: None,
            branch: Some("main".into()),
            base_branch: Some("main".into()),
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();

    for (kind, title, path, content) in [
        (
            "doc",
            "Audit Report",
            None,
            Some("# Findings\n14 legacy aliases bypass canonical lookup."),
        ),
        ("spec", "Icon Notes", None, Some("9 icons sit off the grid.")),
        ("image", "Icon Screenshot", Some("/tmp/icons.png"), None),
    ] {
        store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: audit_task.id.clone(),
                decision_id: None,
                kind: kind.into(),
                title: title.into(),
                path: path.map(str::to_string),
                content: content.map(str::to_string),
                metadata: None,
            },
        )
        .unwrap();
    }

    let updated = store::update_task(
        &state.db,
        &audit_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            latest_summary: Some("Found 14 legacy aliases and 9 misaligned icons.".into()),
            suggested_actions: Some(vec![super::super::types::OrchSuggestedAction {
                id: "act_fix".into(),
                label: "Implement alias normalization".into(),
                description: Some("Map all 14 legacy keys".into()),
                prompt: "Implement canonical alias normalization from the audit.".into(),
                kind: "plan".into(),
                work_key: None,
                project_id: None,
            }]),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(updated.suggested_actions.len(), 1);
    assert_eq!(updated.suggested_actions[0].id, "act_fix");

    let reloaded = store::get_task(&state.db, &audit_task.id).unwrap().unwrap();
    assert_eq!(reloaded.suggested_actions.len(), 1);

    let resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "action_id": "act_fix"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let spawned: OrchTask = resp.json().await.unwrap();
    assert_ne!(spawned.id, audit_task.id);
    assert_eq!(spawned.title, "Implement alias normalization");
    assert!(spawned.worktree_path.is_none());

    let msgs = store::list_task_messages(&state.db, &spawned.id).unwrap();
    assert!(!msgs.is_empty());
    assert!(msgs[0].content.contains("Seeded Context from Audit Thread"));
    assert!(msgs[0].content.contains("Found 14 legacy aliases and 9 misaligned icons."));
    assert!(msgs[0].content.contains("14 legacy aliases bypass canonical lookup"));
    assert!(msgs[0].content.contains("9 icons sit off the grid."));
    assert!(msgs[0].content.contains("- image: Icon Screenshot (`/tmp/icons.png`)"));
    assert!(msgs[0].content.contains("task_request_decision"));

    state.orchestrator.stop_active_task(&spawned.id).await;

    // Also verify spawn-followup accepts attachments (e.g. from unified OrchestratorFollowupInput)
    // both with custom direction and attachment-only fallback.
    let attach_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "prompt": "",
            "attachments": [{
                "id": "att_1",
                "filename": "audit-note.png",
                "original_name": "audit-note.png",
                "mime": "image/png",
                "url": "/api/attachments/audit-note.png",
                "size": 512,
                "is_image": true,
                "created_at": "2026-12-20T00:00:00Z"
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(attach_resp.status(), StatusCode::OK);
    let spawned_attach: OrchTask = attach_resp.json().await.unwrap();
    assert!(spawned_attach.worktree_path.is_none());
    let attach_msgs = store::list_task_messages(&state.db, &spawned_attach.id).unwrap();
    assert!(!attach_msgs.is_empty());
    assert!(attach_msgs[0].content.contains("attached files"));
    assert!(attach_msgs[0].content.contains("Seeded Context from Audit Thread"));

    state.orchestrator.stop_active_task(&spawned_attach.id).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn run_actions_start_directly_and_only_when_the_saved_action_says_so() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let schema = crate::mcp::server::orchestrator::task_worker_tools()
        .into_iter()
        .find(|t| t.name == "task_complete")
        .map(|t| t.input_schema["properties"]["suggested_actions"]["items"].clone())
        .unwrap();
    assert!(schema["properties"]["kind"]["enum"]
        .as_array()
        .unwrap()
        .contains(&json!("run")));
    assert!(schema["required"].as_array().unwrap().contains(&json!("kind")));

    let action = |id: &str, kind: &str| super::super::types::OrchSuggestedAction {
        id: id.into(),
        label: format!("Action {id}"),
        description: None,
        prompt: "Push local main to origin/main.".into(),
        kind: kind.into(),
        work_key: None,
        project_id: None,
    };
    let source = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "so it's in main?".into(),
            model: "gemini-4-helium-xhigh".into(),
            agent_id: "agy".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let source = store::update_task(
        &state.db,
        &source.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            suggested_actions: Some(vec![
                action("push", "run"),
                action("typo", "deploy"),
                action("plan", "plan"),
            ]),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    let kinds: Vec<_> = source.suggested_actions.iter().map(|a| a.kind.as_str()).collect();
    assert_eq!(kinds, ["run", "plan", "plan"]);

    for (action_id, plan_mode, work_type, slot, runs, plans) in [
        ("push", json!(false), "mechanical_edit", RoutingSlot::Easy, true, false),
        ("typo", json!(null), "feature_spec", RoutingSlot::Hard, false, true),
        ("plan", json!(false), "codebase_research", RoutingSlot::Medium, false, false),
    ] {
        let resp = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/spawn-followup",
                source.id
            ))
            .json(&json!({ "action_id": action_id, "start_in_plan_mode": plan_mode }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{action_id}");
        let spawned: OrchTask = resp.json().await.unwrap();
        state.orchestrator.stop_active_task(&spawned.id).await;
        assert_eq!(spawned.work_type.as_deref(), Some(work_type), "{action_id}");
        assert_eq!(spawned.routing_slot, Some(slot), "{action_id}");
        let prompt = &store::list_task_messages(&state.db, &spawned.id).unwrap()[0].content;
        assert_eq!(prompt.contains("## Run This Directly"), runs, "{action_id}");
        assert_eq!(prompt.contains("Permission and approval prompts still apply"), runs);
        assert_eq!(prompt.contains("Start in Stage 1"), plans, "{action_id}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

