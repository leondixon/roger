use super::fixtures::spawn_test_server;
use super::super::*;
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::bus::{WakeupQueue, MAX_PENDING_WAKEUPS};
use super::super::types::*;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::models::{PatchSettingsReq, PermissionOption, PermissionRequestEvent};
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::collections::HashSet;
use uuid::Uuid;

#[tokio::test]
async fn orchestrator_bootstrap_and_reset() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_dispatch_agent: Some("claude".to_string()),
            orchestration_dispatch_model: Some("haiku".to_string()),
            orchestration_hard_agent: Some("agy".to_string()),
            orchestration_hard_model: Some("gemini-4-neon-high".to_string()),
            ..Default::default()
        })
        .unwrap();

    let r1: Value = client
        .get(format!("{base}/api/orchestrator"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let orch_id = r1["chat"]["id"].as_str().unwrap().to_string();
    assert_eq!(r1["chat"]["is_orchestrator"], true);
    assert_eq!(r1["chat"]["agent_id"], "claude");
    assert_eq!(r1["chat"]["model"], "haiku");
    assert_eq!(r1["tasks"].as_array().unwrap().len(), 0);
    assert_eq!(r1["decisions"].as_array().unwrap().len(), 0);
    assert_eq!(r1["artifacts"].as_array().unwrap().len(), 0);
    assert_eq!(r1["pending_permissions"].as_array().unwrap().len(), 0);
    assert_eq!(r1["pending_approvals"].as_array().unwrap().len(), 0);
    assert_eq!(r1["events"].as_array().unwrap().len(), 0);

    let r2: Value = client
        .get(format!("{base}/api/orchestrator"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["chat"]["id"], orch_id);

    // Reset archives previous orchestrator chat and creates a fresh one.
    let reset: Value = client
        .post(format!("{base}/api/orchestrator/reset"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let new_orch_id = reset["chat"]["id"].as_str().unwrap().to_string();
    assert_ne!(new_orch_id, orch_id);
    assert_eq!(reset["previous_chat_id"], orch_id);
    assert!(state.db.get_chat(&orch_id).unwrap().unwrap().archived);
    assert!(!state.db.get_chat(&new_orch_id).unwrap().unwrap().archived);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn project_repo_index_endpoints_and_canvas_mode_setting() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let s0 = state.db.get_settings().unwrap();
    assert_eq!(s0.orchestrator_canvas_mode, "orbit25");
    let network = state
        .db
        .patch_settings(PatchSettingsReq {
            orchestrator_canvas_mode: Some("network".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(network.orchestrator_canvas_mode, "network");
    let s1 = state
        .db
        .patch_settings(PatchSettingsReq {
            orchestrator_canvas_mode: Some("orbit".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(s1.orchestrator_canvas_mode, "orbit");
    let orbit25 = state
        .db
        .patch_settings(PatchSettingsReq {
            orchestrator_canvas_mode: Some("orbit25".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(orbit25.orchestrator_canvas_mode, "orbit25");
    let light = state
        .db
        .patch_settings(PatchSettingsReq {
            orchestrator_canvas_mode: Some("orbit25light".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(light.orchestrator_canvas_mode, "orbit25light");
    let s2 = state
        .db
        .patch_settings(PatchSettingsReq {
            orchestrator_canvas_mode: Some("unknown".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(s2.orchestrator_canvas_mode, "orbit25");

    // Create a real temp repo and register it as a project via HTTP POST /api/projects
    let repo_dir = tmp.join("sample-repo");
    std::fs::create_dir_all(repo_dir.join("src/payments")).unwrap();
    std::fs::create_dir_all(repo_dir.join("src/checkout")).unwrap();
    std::fs::write(
        repo_dir.join("package.json"),
        r#"{"name":"payments-svc","description":"Payments and checkout API service"}"#,
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/payments/webhooks.ts"), "export const w = 1;\n").unwrap();
    std::fs::write(repo_dir.join("src/payments/ledger.ts"), "export const l = 2;\n").unwrap();
    std::fs::write(repo_dir.join("src/checkout/session.ts"), "export const s = 3;\n").unwrap();
    std::fs::write(repo_dir.join("src/checkout/cart.ts"), "export const c = 4;\n").unwrap();

    let created: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({
            "name": "payments-svc",
            "path": repo_dir.to_string_lossy().to_string(),
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = created["id"].as_str().unwrap().to_string();

    // GET /api/projects/repo-indexes returns the indexed repo (building lazily if background task hasn't finished)
    let list_resp: Value = client
        .get(format!("{base}/api/projects/repo-indexes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let indexes = list_resp["indexes"].as_array().unwrap();
    assert_eq!(indexes.len(), 1);
    assert_eq!(indexes[0]["project_id"], pid);
    assert_eq!(indexes[0]["repo_name"], "payments-svc");
    assert!(indexes[0]["domains"].as_array().unwrap().len() >= 2);

    // POST /api/projects/{id}/repo-index re-indexes on demand and persists in SQLite
    let reindexed: Value = client
        .post(format!("{base}/api/projects/{pid}/repo-index"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reindexed["project_id"], pid);
    assert_eq!(
        reindexed["indexer_version"].as_u64(),
        Some(crate::workspace::repo_index::CURRENT_INDEXER_VERSION as u64)
    );
    let mut stale = state.db.get_repo_index(&pid).unwrap().unwrap();
    assert_eq!(
        stale.indexer_version,
        crate::workspace::repo_index::CURRENT_INDEXER_VERSION
    );

    // Stale cached index (indexer_version = 1) automatically re-indexes on GET
    stale.indexer_version = 1;
    stale.architecture_summary = "stale-v1-summary".to_string();
    state.db.upsert_repo_index(&stale).unwrap();
    let refreshed: Value = client
        .get(format!("{base}/api/projects/{pid}/repo-index"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        refreshed["indexer_version"].as_u64(),
        Some(crate::workspace::repo_index::CURRENT_INDEXER_VERSION as u64)
    );
    assert_ne!(refreshed["architecture_summary"], "stale-v1-summary");

    // Orchestrator context block reuses cached repo index
    let ctx_block = build_orchestrator_context_block(&state).await;
    assert!(ctx_block.contains("### Indexed Repositories"));
    assert!(ctx_block.contains("payments-svc"));

    // GET /api/orchestrator/repo-activity returns valid object
    let act_resp: Value = client
        .get(format!("{base}/api/orchestrator/repo-activity"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(act_resp["task_activity"].is_object());

    // Deleting project removes cached repo index
    let del = client
        .delete(format!("{base}/api/projects/{pid}"))
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::OK);
    assert!(state.db.get_repo_index(&pid).unwrap().is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn snapshot_lists_requests_from_outside_a_thread() {
    let (base, state, tmp) = spawn_test_server().await;
    let requests: Vec<_> = [Some("chat-launcher"), Some("otask_1"), None]
        .into_iter()
        .map(|chat_id| {
            let state = state.clone();
            tokio::spawn(async move {
                state
                    .approval_gate
                    .request_approval(
                        &state.db,
                        &state.events,
                        chat_id.map(str::to_string),
                        "slack",
                        "slack_post",
                        "Post a message".into(),
                        json!({}),
                    )
                    .await
            })
        })
        .collect();
    let mut listed = 0;
    for _ in 0..100 {
        let body: Value = reqwest::get(format!("{base}/api/orchestrator"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        listed = body["pending_approvals"].as_array().unwrap().len();
        if listed == requests.len() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(listed, requests.len());
    requests.iter().for_each(|r| r.abort());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn concurrent_get_orchestrator_creates_single_chat() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let futs: Vec<_> = (0..6)
        .map(|_| client.get(format!("{base}/api/orchestrator")).send())
        .collect();
    let resps = futures_util::future::join_all(futs).await;
    let mut ids = HashSet::new();
    for r in resps {
        let body: Value = r.unwrap().json().await.unwrap();
        ids.insert(body["chat"]["id"].as_str().unwrap().to_string());
    }
    assert_eq!(ids.len(), 1);
    let stored: i64 = state
        .db
        .with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM chats WHERE is_orchestrator = 1", [], |r| r.get(0))
                .map_err(|e| e.to_string())
        })
        .unwrap();
    assert_eq!(stored, 1);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn hidden_chat_message_migration_and_preview_preservation() {
    let tmp = std::env::temp_dir().join(format!("roger-hidden-msg-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE chats (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                model TEXT NOT NULL DEFAULT 'neon',
                project_id TEXT,
                pinned INTEGER NOT NULL DEFAULT 0,
                is_orchestrator INTEGER NOT NULL DEFAULT 0,
                last_message_preview TEXT NOT NULL DEFAULT '',
                last_message_at TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE chat_messages (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                model TEXT,
                attachments_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );
            INSERT INTO chats (id, title, is_orchestrator, created_at, updated_at) VALUES ('c1', 'Orchestrator', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
            INSERT INTO chat_messages (id, chat_id, role, content, created_at) VALUES ('m1', 'c1', 'user', 'Hello', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
    }

    let db = Database::open(&tmp).unwrap();
    let msgs = db.list_messages("c1").unwrap();
    assert_eq!(msgs.len(), 1);
    assert!(!msgs[0].hidden);

    // Visible message updates preview.
    db.create_message_full_hidden(
        "c1",
        "assistant",
        "Visible reply",
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        false,
    )
    .unwrap();
    let before = db.get_chat("c1").unwrap().unwrap().last_message_preview;
    assert_eq!(before, "Visible reply");

    // Hidden message is persisted with hidden=true and does NOT overwrite the preview.
    let hidden_msg = db
        .create_message_full_hidden(
            "c1",
            "user",
            "[ORCHESTRATOR_EVENT_WAKEUP] robotic payload",
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            true,
        )
        .unwrap();
    assert!(hidden_msg.hidden);
    assert_eq!(
        db.get_chat("c1").unwrap().unwrap().last_message_preview,
        "Visible reply"
    );
    let listed = db.list_messages("c1").unwrap();
    assert_eq!(listed.len(), 3);
    assert!(listed.iter().any(|m| m.id == hidden_msg.id && m.hidden));

    drop(db);
    // Re-opening is idempotent.
    let db2 = Database::open(&tmp).unwrap();
    assert_eq!(db2.list_messages("c1").unwrap().len(), 3);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn dispatcher_bridges_otask_permission_events_and_updates_status() {
    let (_base, state, tmp) = spawn_test_server().await;
    let _disp = spawn_dispatcher(state.clone());
    let mut bus_rx = state.orchestrator.subscribe();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Needs approval".into(),
            goal: "Run check".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();

    let perm = PermissionRequestEvent {
        id: "perm-1".into(),
        chat_id: task.id.clone(),
        agent_id: "mock".into(),
        tool_call_id: "tc-1".into(),
        title: "Run cargo test".into(),
        kind: "execute".into(),
        options: vec![PermissionOption {
            option_id: "allow".into(),
            name: "Allow".into(),
            kind: "allow_once".into(),
        }],
        created_at: "2026-01-01T00:00:00Z".into(),
    };
    // Normal chat permission event must be ignored by bridge.
    let mut normal_perm = perm.clone();
    normal_perm.id = "perm-normal".into();
    normal_perm.chat_id = "chat-regular-123".into();
    state
        .events
        .publish(ServerEvent::PermissionRequested(normal_perm));
    state
        .events
        .publish(ServerEvent::PermissionRequested(perm));

    let saw_perm = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Ok(ev) = bus_rx.recv().await {
            if let OrchEvent::PermissionRequested { task_id, .. } = ev {
                if task_id == task.id {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(saw_perm, "expected PermissionRequested bridged to OrchEventBus");
    assert_eq!(
        store::get_task(&state.db, &task.id)
            .unwrap()
            .unwrap()
            .status,
        OrchTaskStatus::NeedsApproval
    );

    state.events.publish(ServerEvent::PermissionResolved {
        id: "perm-1".into(),
        chat_id: task.id.clone(),
        outcome: "selected".into(),
        option_id: Some("allow".into()),
    });
    let saw_resolved = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Ok(ev) = bus_rx.recv().await {
            if let OrchEvent::PermissionResolved { task_id, .. } = ev {
                if task_id == task.id {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(saw_resolved);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn orch_event_ws_serialization_uses_snake_case_kind_tag() {
    let ev = ServerEvent::OrchestratorEvent(OrchEvent::TaskFailed {
        task_id: "otask_1".into(),
        title: "Build".into(),
        error: "boom".into(),
    });
    let raw = serde_json::to_string(&ev).unwrap();
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["type"], "orchestrator:event");
    assert_eq!(parsed["payload"]["kind"], "task_failed");
    assert_eq!(parsed["payload"]["task_id"], "otask_1");
    assert_eq!(parsed["payload"]["error"], "boom");
}

#[tokio::test]
async fn context_block_is_task_first_and_lists_pending_decisions() {
    let (_base, state, tmp) = spawn_test_server().await;
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Refactor API".into(),
            goal: "Split handlers".into(),
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            title: "Pagination style".into(),
            question: "Cursor or offset pagination?".into(),
            summary: String::new(),
            options: vec![],
            ..Default::default()
        },
    )
    .unwrap();

    let block = build_orchestrator_context_block(&state).await;
    assert!(block.contains("task_spawn"));
    assert!(block.contains("task_promote_worktree"));
    assert!(block.contains("task_publish_decision"));
    assert!(block.contains("Keep one topic in one Thread"));
    assert!(block.contains("Ask before splitting scope creep"));
    assert!(block.contains("do NOT silently spawn a second thread"));
    assert!(block.contains("worktree: `no`"));
    assert!(block.contains("mockup"));
    assert!(block.contains("Refactor API"));
    assert!(block.contains("Cursor or offset pagination?"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn wakeup_queue_is_bounded_and_preserves_newest_events() {
    let mut q = WakeupQueue::default();
    for i in 0..65 {
        q.push_bounded(OrchEvent::TaskFailed {
            task_id: format!("otask_{i}"),
            title: format!("Task {i}"),
            error: "err".into(),
        });
    }
    assert_eq!(q.events.len(), MAX_PENDING_WAKEUPS);
    assert_eq!(q.events.first().unwrap().task_id(), Some("otask_15"));
    assert_eq!(q.events.last().unwrap().task_id(), Some("otask_64"));
}

#[tokio::test]
async fn attached_thread_context_hydrates_live_sqlite_telemetry_and_fallback() {
    let (_base, state, tmp) = spawn_test_server().await;

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "roger".into(),
            description: String::new(),
            path: Some(tmp.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Fix WebSocket reconnect race".into(),
            goal: "Deduplicate reconnect listeners across tabs".into(),
            project_id: Some(proj.id.clone()),
            branch: Some("roger/fix-ws-race".into()),
            base_branch: Some("main".into()),
            worktree_path: Some(tmp.to_string_lossy().to_string()),
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();

    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            latest_summary: Some("Found duplicate subscription in ws.rs".into()),
            current_activity: Some(Some("Persisted activity".into())),
            ..Default::default()
        },
    )
    .unwrap();

    state
        .orchestrator
        .update_live_transcript(
            &task.id,
            "Running cargo test for ws hub".into(),
            "Patching subscribe loop now".into(),
            vec![],
            vec![crate::models::ToolCallRecord {
                id: "tc-1".into(),
                title: "cargo test ws_hub".into(),
                kind: "execute".into(),
                status: "running".into(),
                input: None,
                output: None,
                diff: None,
            }],
        )
        .await;

    store::add_task_message(
        &state.db,
        &task.id,
        "user",
        "Investigate duplicate WS events",
        vec![],
        vec![],
    )
    .unwrap();
    store::add_task_message(
        &state.db,
        &task.id,
        "assistant",
        "Narrowed it down to reconnect handler re-registering.",
        vec![],
        vec![],
    )
    .unwrap();

    store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("plan".into()),
            title: "Reconnect backoff strategy".into(),
            question: "Keep exponential backoff capped at 10s?".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![OrchDecisionQuestion {
                id: "q1".into(),
                prompt: "Max reconnect delay?".into(),
                section_heading: None,
                options: vec![
                    OrchDecisionOption {
                        id: "opt1".into(),
                        label: "10 seconds".into(),
                        description: None,
                        recommended: true,
                        terminal_command: None,
                    },
                    OrchDecisionOption {
                        id: "opt2".into(),
                        label: "30 seconds".into(),
                        description: None,
                        recommended: false,
                        terminal_command: None,
                    },
                ],
                allow_custom: true,
            }],
        },
    )
    .unwrap();

    store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "spec".into(),
            title: "WS Reconnect Fix Plan".into(),
            path: Some("docs/ws-fix.md".into()),
            content: Some("## Plan\nFix reconnect.".into()),
            metadata: None,
        },
    )
    .unwrap();

    let live_item = crate::models::AttachedContextItem {
        id: format!("thread:{}", task.id),
        kind: "thread".into(),
        ref_id: task.id.clone(),
        title: task.title.clone(),
        subtitle: "Running · roger".into(),
        url: None,
        snippet: "Stale client snippet".into(),
        metadata: None,
    };
    let deleted_item = crate::models::AttachedContextItem {
        id: "thread:otask_missing".into(),
        kind: "thread".into(),
        ref_id: "otask_missing".into(),
        title: "Deleted thread".into(),
        subtitle: "Completed · roger".into(),
        url: None,
        snippet: "Cached fallback summary".into(),
        metadata: None,
    };

    let block =
        build_attached_threads_context_block(&state, &[live_item, deleted_item]).await;

    assert!(block.starts_with("<attached_thread_context>"));
    assert!(block.ends_with("</attached_thread_context>"));
    assert!(block.contains("Fix WebSocket reconnect race"));
    assert!(block.contains("Project: roger"));
    assert!(block.contains("Branch: roger/fix-ws-race (base: main)"));
    assert!(block.contains("Worktree: yes"));
    assert!(block.contains("Live Activity: Running cargo test for ws hub"));
    assert!(block.contains("Active Tool Calls: cargo test ws_hub [running]"));
    assert!(block.contains("Live Draft Output: Patching subscribe loop now"));
    assert!(block.contains("Latest Summary: Found duplicate subscription in ws.rs"));
    assert!(block.contains("Pending Decisions (1):"));
    assert!(block.contains("Reconnect backoff strategy"));
    assert!(block.contains("Max reconnect delay? (options: 10 seconds | 30 seconds)"));
    assert!(block.contains("Artifacts (1):"));
    assert!(block.contains("[spec] WS Reconnect Fix Plan (`docs/ws-fix.md`)"));
    assert!(block.contains("Recent Messages (showing 2 of 2):"));
    assert!(block.contains("Narrowed it down to reconnect handler re-registering."));

    // Missing thread falls back gracefully to attached metadata.
    assert!(block.contains("Deleted thread"));
    assert!(block.contains("not found in SQLite"));
    assert!(block.contains("Cached fallback summary"));

    // Orchestrator context prompt includes guidance on answering attached-thread questions.
    let orch_block = build_orchestrator_context_block(&state).await;
    assert!(orch_block.contains("<attached_thread_context>"));
    assert!(orch_block.contains("interactive **Reply Card** in the user's Card Deck"));

    let _ = std::fs::remove_dir_all(&tmp);
}

