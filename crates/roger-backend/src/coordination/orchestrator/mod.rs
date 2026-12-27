pub mod activity_summary;
pub mod artifact_side_chat;
pub mod autonomy;
pub mod blockers;
pub mod build_teams;
pub mod bus;
pub mod decision_chat;
pub mod domain_context;
pub mod fallback;
pub mod handoff;
pub mod home;
pub mod linear_blockers;
pub mod loop_runner;
pub mod media_snapshot;
pub mod nodes;
pub mod plan_change_summary;
pub mod plan_explainer;
pub mod plan_replies;
pub mod plan_side_chat;
pub mod presets;
pub mod restart_resume;
pub mod review_jobs;
pub mod routes;
pub mod runner;
pub mod settle;
mod side_chat_common;
pub mod sleep;
pub mod slack_threads;
pub mod standalone_chat;
pub mod status_refs;
pub mod stills;
pub mod store;
pub mod subthreads;
pub mod test_runner;
pub mod thread_catch_up;
pub mod ticket_graph;
pub mod ticket_manager;
pub mod turbo;
pub mod types;
pub mod waits;
pub mod wakeups;
pub mod worktree_gc;

pub use bus::{
    build_attached_threads_context_block, build_orchestrator_context_block, spawn_dispatcher,
    OrchestratorCoordinator,
};
pub use routes::{
    orchestrator_router, reconcile_interrupted_merges, reconcile_interrupted_tasks,
};
#[cfg(test)]
pub use routes::reconcile_stale_runtime_tasks;
pub use store::{init_orchestrator_tables, reset_interrupted_plan_replies};
pub use types::OrchEvent;

#[cfg(test)]
mod annotation_attachments_tests;
#[cfg(test)]
mod autonomy_tests;
#[cfg(test)]
mod blocker_tests;
#[cfg(test)]
mod build_teams_tests;
#[cfg(test)]
mod fallback_tests;
#[cfg(test)]
mod handoff_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod plan_change_summary_tests;
#[cfg(test)]
mod queued_messages_tests;
#[cfg(test)]
mod status_refs_tests;
#[cfg(test)]
mod thread_catch_up_tests;
#[cfg(test)]
mod subthreads_tests;
#[cfg(test)]
mod turbo_tests;
#[cfg(test)]
mod wakeups_tests;

#[cfg(test)]
mod tests {
    use super::bus::{WakeupQueue, MAX_PENDING_WAKEUPS};
    use super::routes::read_safe_workspace_text;
    use super::store::{
        self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
    };
    use super::types::*;
    use super::*;
    use crate::db::Database;
    use crate::events::ServerEvent;
    use crate::app::AppState;
    use crate::models::{PatchSettingsReq, PermissionOption, PermissionRequestEvent};
    use crate::runtime::agent_registry::AgentRegistry;
    use axum::http::StatusCode;
    use serde_json::{json, Value};
    use std::collections::HashSet;
    use tokio::net::TcpListener;
    use uuid::Uuid;

    async fn spawn_test_server() -> (String, AppState, std::path::PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-orch-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let app = crate::build_app(state.clone(), std::sync::Arc::new(String::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state, tmp)
    }

    #[tokio::test]
    async fn orchestrator_bootstrap_and_reset() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        state
            .db
            .patch_settings(PatchSettingsReq {
                orchestration_dispatcher_agent: Some("claude".to_string()),
                orchestration_dispatcher_model: Some("haiku".to_string()),
                orchestration_main_agent: Some("agy".to_string()),
                orchestration_main_model: Some("gemini-4-neon-high".to_string()),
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

        // Default orchestrator_canvas_mode is "network" and persists "orbit"
        let s0 = state.db.get_settings().unwrap();
        assert_eq!(s0.orchestrator_canvas_mode, "network");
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
        assert_eq!(s2.orchestrator_canvas_mode, "network");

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
    async fn task_lifecycle_isolation_decisions_artifacts_files_and_events() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // Write test files inside workspace tmp dir.
        std::fs::write(tmp.join("notes.md"), "# Plan\nShip it").unwrap();
        let png_bytes: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        std::fs::write(tmp.join("mockup.png"), png_bytes).unwrap();

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "demo".into(),
                description: String::new(),
                path: Some(tmp.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Design auth flow".into(),
                goal: "Write spec and mockup".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(task.id.starts_with("otask_"));
        assert_eq!(task.status, OrchTaskStatus::Queued);

        // Tasks are 100% isolated from chats table.
        assert!(state.db.get_chat(&task.id).unwrap().is_none());

        store::add_task_message(&state.db, &task.id, "user", "Draft spec", vec![], vec![]).unwrap();
        let decision = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "Auth storage".into(),
                question: "Use JWT or opaque session tokens?".into(),
                summary: "Trade-off between stateless and revocable.".into(),
                options: vec![
                    OrchDecisionOption {
                        id: "opaque".into(),
                        label: "Opaque tokens".into(),
                        description: Some("Easy instant revocation".into()),
                        recommended: true,
                    },
                    OrchDecisionOption {
                        id: "jwt".into(),
                        label: "JWT".into(),
                        description: None,
                        recommended: false,
                    },
                ],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(decision.id.starts_with("odec_"));

        let artifact = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: Some(decision.id.clone()),
                kind: "mockup".into(),
                title: "Login Mockup".into(),
                path: Some("mockup.png".into()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();
        assert!(artifact.id.starts_with("oart_"));

        // Progress events are ephemeral; non-progress events persist to orch_events.
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskProgress {
                task_id: task.id.clone(),
                activity: "Thinking".into(),
                tool_call: None,
                delta_preview: Some("…drafting".into()),
            },
        );
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskCreated { task: task.clone() },
        );
        let events = store::list_events(&state.db, 50).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, "task_created");

        // GET /api/orchestrator/tasks and /tasks/{id}
        let tasks_resp: Value = client
            .get(format!("{base}/api/orchestrator/tasks"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(tasks_resp["tasks"].as_array().unwrap().len(), 1);

        let detail: Value = client
            .get(format!("{base}/api/orchestrator/tasks/{}", task.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(detail["task"]["id"], task.id);
        assert_eq!(detail["messages"].as_array().unwrap().len(), 1);
        assert_eq!(detail["decisions"].as_array().unwrap().len(), 1);
        assert_eq!(detail["artifacts"].as_array().unwrap().len(), 1);

        // Safe file read + traversal rejection
        let file_resp: Value = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/file?path=notes.md",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(file_resp["display_path"], "notes.md");
        assert_eq!(file_resp["content"], "# Plan\nShip it");
        assert_eq!(file_resp["truncated"], false);

        let traversal = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/file?path=../etc/passwd",
                task.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(traversal.status(), StatusCode::FORBIDDEN);
        assert!(read_safe_workspace_text(&tmp, "/etc/passwd").is_err());

        // Safe image read
        let img_resp = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/image?path=mockup.png",
                task.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(img_resp.status(), StatusCode::OK);
        assert_eq!(
            img_resp.headers().get("content-type").unwrap(),
            "image/png"
        );
        assert_eq!(img_resp.bytes().await.unwrap().as_ref(), png_bytes);

        // Diff and guide routes respond cleanly
        let diff_resp = client
            .get(format!("{base}/api/orchestrator/tasks/{}/diff", task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(diff_resp.status(), StatusCode::OK);
        let guide_resp = client
            .get(format!("{base}/api/orchestrator/tasks/{}/guide", task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(guide_resp.status(), StatusCode::OK);

        // Resolve decision with resume=false
        let resolved: OrchDecision = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                decision.id
            ))
            .json(&json!({ "answer": "", "option_id": "opaque", "resume": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resolved.status, "resolved");
        assert_eq!(resolved.answer.as_deref(), Some("Opaque tokens"));

        // Dismiss a second decision
        let d2 = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "Extra".into(),
                question: "Keep banner?".into(),
                summary: String::new(),
                options: vec![],
                ..Default::default()
            },
        )
        .unwrap();
        let dismissed: OrchDecision = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/dismiss",
                d2.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(dismissed.status, "dismissed");

        // Cancel and delete task
        let cancelled: OrchTask = client
            .post(format!("{base}/api/orchestrator/tasks/{}/cancel", task.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);

        let deleted: Value = client
            .delete(format!("{base}/api/orchestrator/tasks/{}", task.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(store::get_task(&state.db, &task.id).unwrap().is_none());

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
    async fn send_task_message_validates_empty_and_missing_task() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let empty_resp = client
            .post(format!("{base}/api/orchestrator/tasks/otask_missing/send"))
            .json(&json!({ "content": "   " }))
            .send()
            .await
            .unwrap();
        assert_eq!(empty_resp.status(), StatusCode::BAD_REQUEST);

        let missing_resp = client
            .post(format!("{base}/api/orchestrator/tasks/otask_missing/send"))
            .json(&json!({ "content": "Please add tests" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

        // DecisionRequested should not trigger redundant chat wakeups (cards surface directly via WS).
        let dec = OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_1".into(),
            kind: "decision".into(),
            title: "Pick layout".into(),
            question: "Which layout?".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![],
            status: "pending".into(),
            answer: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            resolved_at: None,
            outcome: None,
        };
        let dec_ev = OrchEvent::DecisionRequested {
            decision: dec,
            task_title: "UX".into(),
            artifacts: vec![],
        };
        assert!(!dec_ev.triggers_wakeup());

        drop(state);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn task_messages_persist_attachments_and_migrate_legacy_table() {
        let tmp = std::env::temp_dir().join(format!("roger-orch-att-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("clankers.db");
        {
            // Simulate a legacy DB created before attachments_json existed on orch_task_messages.
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE orch_tasks (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    goal TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL DEFAULT 'queued',
                    project_id TEXT,
                    branch TEXT,
                    worktree_path TEXT,
                    agent_id TEXT NOT NULL DEFAULT 'agy',
                    model TEXT NOT NULL DEFAULT 'gemini-4-neon-high',
                    latest_summary TEXT NOT NULL DEFAULT '',
                    current_activity TEXT,
                    error TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE orch_task_messages (
                    id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    role TEXT NOT NULL,
                    content TEXT NOT NULL DEFAULT '',
                    thoughts_json TEXT NOT NULL DEFAULT '[]',
                    tool_calls_json TEXT NOT NULL DEFAULT '[]',
                    created_at TEXT NOT NULL
                );
                INSERT INTO orch_tasks (id, title, created_at, updated_at)
                VALUES ('otask_legacy', 'Legacy', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                INSERT INTO orch_task_messages (id, task_id, role, content, created_at)
                VALUES ('omsg_legacy', 'otask_legacy', 'user', 'Initial prompt', '2026-01-01T00:00:00Z');",
            )
            .unwrap();
        }

        let db = Database::open(&tmp).unwrap();
        let att = crate::models::Attachment {
            id: "att_1".into(),
            filename: "shot.png".into(),
            original_name: "pasted-image.png".into(),
            mime: "image/png".into(),
            size: 1234,
            url: "/api/attachments/shot.png".into(),
            is_image: true,
            created_at: "2026-01-01T00:00:01Z".into(),
        };
        store::add_task_message_with_attachments(
            &db,
            "otask_legacy",
            "user",
            "Check this screenshot",
            vec![att.clone()],
            vec![],
            vec![],
        )
        .unwrap();

        let msgs = store::list_task_messages(&db, "otask_legacy").unwrap();
        assert_eq!(msgs.len(), 2);
        assert!(msgs[0].attachments.is_empty());
        assert_eq!(msgs[1].attachments.len(), 1);
        assert_eq!(msgs[1].attachments[0].filename, "shot.png");
        assert!(msgs[1].attachments[0].is_image);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn worker_context_and_task_complete_guide_plain_english_outcome_notes() {
        let task = OrchTask {
            ticket_number: 1,
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            id: "otask_test".into(),
            title: "Polish Review Cards".into(),
            goal: "Make summaries scannable".into(),
            status: OrchTaskStatus::Running,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            task_class: None,
            model_tier: None,
            work_key: None,
            latest_summary: String::new(),
            current_activity: None,
            queue_reason: None,
            compute_paused_at: None,
            error: None,
            suggested_actions: vec![],
            run_targets: vec![],
            merge_queued: false,
            merge_queued_strategy: None,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            merge_push_error: None,
            auto_resumed_at: None,
            auto_resume_count: 0,
            merge_blocker: None,
            conflict_resolution: None,
            work_stage: "building".into(),
            parent_task_id: None,
            source_task_ids: vec![],
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: vec![],
            autonomy_mode: AutonomyMode::Off,
            loop_config: None,
            loop_state: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
        };
        let ctx = super::runner::build_worker_context_block(&task);
        assert!(!ctx.contains("Orchestrator (Opus) Build"));
        assert!(ctx.contains("### Parallel Work"));
        assert!(ctx.contains("`invoke_subagent`"));

        let mut claude_single = task.clone();
        claude_single.agent_id = "claude".into();
        claude_single.model = "opus-high".into();
        let claude_ctx = super::runner::build_worker_context_block(&claude_single);
        assert!(claude_ctx.contains("### Parallel Work"));
        assert!(claude_ctx.contains("`Explore` or `Plan`"));
        assert!(!claude_ctx.contains("Orchestrator (Opus) Build"));

        let mut opus_led = task.clone();
        opus_led.agent_id = "claude".into();
        opus_led.model = "opus-orchestrator-high".into();
        let opus_ctx = super::runner::build_worker_context_block(&opus_led);
        assert!(opus_ctx.contains("### Orchestrator (Opus) Build"));
        assert!(opus_ctx.contains("`subagent_type: \"builder\"`"));

        let mut subthread = task.clone();
        subthread.parent_task_id = Some("otask_parent".into());
        let sub_ctx = super::runner::build_worker_context_block(&subthread);
        assert!(!sub_ctx.contains("### Parallel Work"));
        assert!(!sub_ctx.contains("### Build Team"));
        assert!(!sub_ctx.contains("### Orchestrator (Opus) Build"));

        let mut writer = subthread.clone();
        writer.task_class = Some("writer".into());
        writer.model = "opus-orchestrator-high".into();
        let writer_ctx = super::runner::build_worker_context_block(&writer);
        assert!(!writer_ctx.contains("### Parallel Work"));
        assert!(!writer_ctx.contains("### Build Team"));
        assert!(!writer_ctx.contains("### Orchestrator (Opus) Build"));

        assert!(ctx.contains("plain-English"));
        assert!(ctx.contains("Review Card"));
        assert!(ctx.contains("prototype and confirm the new visual idea"));
        assert!(ctx.contains("skip prototyping"));

        let preserved = super::runner::compact_outcome_fallback(
            "- First outcome bullet\n\n-   Second   outcome bullet\n",
            400,
        );
        assert_eq!(preserved, "- First outcome bullet\n- Second outcome bullet");

        let table = "Two left.\n\n| Address | Still to do |\n|---|---|\n| uat.app | Add DNS |";
        assert_eq!(super::runner::compact_outcome_fallback(table, 400), table);

        let tools = crate::mcp::server::orchestrator::task_worker_tools();
        let complete = tools
            .iter()
            .find(|t| t.name == "task_complete")
            .expect("task_complete tool");
        assert!(complete.description.contains("plain-English"));
        let summary_desc = complete.input_schema["properties"]["summary"]["description"]
            .as_str()
            .unwrap_or_default();
        assert!(summary_desc.contains("Review Card"));
    }

    #[test]
    fn compact_outcome_fallback_preserves_long_followup_replies_and_truncates_cleanly() {
        // 1. Multi-bullet follow-up reply well over the old 480-char cutoff must remain 100% intact.
        let followup_reply = [
            "Here is why the Review Card summary got cut off and how the fix behaves:",
            "",
            "- **Root cause in runner fallback:** Previously `compact_outcome_fallback` hard-sliced assistant replies at 480 characters, cutting directly through the middle of bullet #2 and leaving dangling tokens like `**I…`.",
            "- **Generous safety cap:** The fallback cap is now raised so multi-bullet answers, headings, and paragraphs render completely on Review Cards without dropping later points.",
            "- **Clean markdown boundaries:** If an extraordinarily long response ever exceeds the safety cap, huge fenced code blocks are stripped first and truncation stops cleanly on a complete bullet, paragraph, or sentence boundary without leaving unclosed bold or inline-code markers.",
            "",
            "Everything was verified across backend and frontend unit tests."
        ]
        .join("\n");
        assert!(followup_reply.chars().count() > 700);
        let preserved = super::runner::compact_outcome_fallback(
            &followup_reply,
            super::runner::OUTCOME_FALLBACK_MAX_CHARS,
        );
        assert_eq!(preserved, followup_reply);
        assert!(!preserved.ends_with('…'));

        // 2. Huge fenced code blocks are stripped cleanly while surrounding bullets remain intact.
        let huge_code = "let x = 1;\n".repeat(45);
        let with_huge_code = format!(
            "- **First point:** Kept intact before the code dump.\n\n```rust\n{huge_code}```\n\n- **Second point:** Also preserved cleanly after the code dump."
        );
        let stripped = super::runner::compact_outcome_fallback(
            &with_huge_code,
            super::runner::OUTCOME_FALLBACK_MAX_CHARS,
        );
        assert!(stripped.contains("**First point:** Kept intact"));
        assert!(stripped.contains("**Second point:** Also preserved cleanly"));
        assert!(!stripped.contains("```"));

        // 3. Extreme-length multi-bullet reply truncates on a complete bullet boundary (never `• **I…`).
        let regression_reply = [
            "- **First answer:** Explains the current orchestration lifecycle and why Review Cards read from `latest_summary` when a worker finishes a normal follow-up turn.",
            "- **Second answer:** Walks through the exact truncation path and confirms that `store::update_task` also respects the higher summary limit.",
            "- **Important third point:** Would previously get sliced right after `**I` at a hard character offset!"
        ]
        .join("\n");
        // Set max_chars so bullet 1 + bullet 2 fit, while bullet 3 would be sliced right inside `**Important`.
        let cap = regression_reply.find("**Important").unwrap() + 3;
        let cut_bullets = super::runner::compact_outcome_fallback(&regression_reply, cap);
        assert!(cut_bullets.chars().count() <= cap);
        assert!(cut_bullets.contains("**First answer:**"));
        assert!(cut_bullets.contains("**Second answer:**"));
        assert!(!cut_bullets.contains("**I"));
        assert_eq!(cut_bullets.matches("**").count() % 2, 0);
        assert_eq!(cut_bullets.matches('`').count() % 2, 0);

        // 4. Single giant sentence with bold, inline code, and links never cuts mid-word or leaves unclosed tokens.
        let giant_bold = "- Details covering **the orchestrator worker fallback pipeline and `compact_outcome_fallback` behavior** plus [the architecture spec](https://example.com/very/long/path/to/spec) and many trailing words";
        for test_cap in [40, 55, 72, 95, 130, 155] {
            let out = super::runner::compact_outcome_fallback(giant_bold, test_cap);
            assert!(
                out.chars().count() <= test_cap,
                "len {} exceeded cap {} for {:?}",
                out.chars().count(),
                test_cap,
                out
            );
            assert_eq!(
                out.matches("**").count() % 2,
                0,
                "unbalanced bold markers at cap {test_cap}: {out:?}"
            );
            assert_eq!(
                out.matches('`').count() % 2,
                0,
                "unbalanced backticks at cap {test_cap}: {out:?}"
            );
            assert!(
                !out.contains("](https://") || out.contains(')'),
                "unclosed markdown link at cap {test_cap}: {out:?}"
            );
            // Verify we didn't slice mid-word (last token before `…` should be a full word from input).
            let without_ellipsis = out.trim_end_matches('…').trim_end();
            assert!(!without_ellipsis.is_empty());
        }

        // 5. Store update_task preserves summaries > 2,000 chars up to the new cap without mid-token slicing.
        let tmp = std::env::temp_dir().join(format!("roger-summary-cap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let task = store::create_task(
            &db,
            CreateOrchTaskParams {
                title: "Long follow-up".into(),
                goal: "Answer follow-up".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-1".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let long_3500 = (1..=35)
            .map(|i| {
                format!(
                    "- **Point #{i}:** Detailed explanation of behavior {i} with `symbol_{i}` preserved cleanly."
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(long_3500.chars().count() > 2_500);
        assert!(long_3500.chars().count() < super::runner::OUTCOME_FALLBACK_MAX_CHARS);
        let updated = store::update_task(
            &db,
            &task.id,
            store::UpdateOrchTaskParams {
                latest_summary: Some(long_3500.clone()),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated.latest_summary, long_3500);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn git_sync(dir: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_temp_git_repo(dir: &std::path::Path) {
        std::fs::create_dir_all(dir).unwrap();
        git_sync(dir, &["init", "-b", "main"]);
        git_sync(dir, &["config", "user.name", "Test User"]);
        git_sync(dir, &["config", "user.email", "test@example.com"]);
        std::fs::write(dir.join("shared.txt"), "base line\n").unwrap();
        git_sync(dir, &["add", "-A"]);
        git_sync(dir, &["commit", "-m", "initial commit"]);
    }

    #[tokio::test]
    async fn worktree_diff_isolation_merge_conflict_guard_and_discard_cleanup() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("repo");
        init_temp_git_repo(&repo_dir);

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "demo-repo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        // 1. Create a worktree task and make BOTH a committed change and an untracked file.
        let wt1 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("feature one"),
        )
        .await
        .unwrap();

        std::fs::write(wt1.path.join("shared.txt"), "base line\ncommitted from wt1\n").unwrap();
        git_sync(&wt1.path, &["add", "shared.txt"]);
        git_sync(&wt1.path, &["commit", "-m", "wt1 committed edit"]);
        std::fs::write(wt1.path.join("notes_wt1.txt"), "untracked line\n").unwrap();

        // Dirty main with an unrelated file to verify worktree diff stays 100% isolated.
        std::fs::write(repo_dir.join("dirty_on_main.txt"), "unrelated\n").unwrap();

        let task1 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Feature One".into(),
                goal: "Ship feature one".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt1.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt1.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        // Diff endpoint must show BOTH committed shared.txt and untracked notes_wt1.txt,
        // and must NOT include dirty_on_main.txt.
        let diff1: crate::models::GitDiffResponse = client
            .get(format!("{base}/api/orchestrator/tasks/{}/diff", task1.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(diff1.available);
        let paths: HashSet<&str> = diff1.files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains("shared.txt"), "expected committed file in diff: {paths:?}");
        assert!(paths.contains("notes_wt1.txt"), "expected untracked file in diff: {paths:?}");
        assert!(!paths.contains("dirty_on_main.txt"), "dirty main leaked into worktree diff");
        assert!(diff1.raw_diff.contains("committed from wt1"));
        assert!(diff1.raw_diff.contains("untracked line"));

        // Merge must fail with 409 Conflict while main is dirty, keeping worktree intact.
        let dirty_merge = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(dirty_merge.status(), StatusCode::CONFLICT);
        assert!(wt1.path.is_dir(), "worktree should remain intact on dirty-main conflict");

        // Clean main and retry merge: should auto-commit notes_wt1.txt, merge into main, and remove worktree.
        std::fs::remove_file(repo_dir.join("dirty_on_main.txt")).unwrap();
        let merge_ok = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(merge_ok.status(), StatusCode::OK);
        let merge_body: Value = merge_ok.json().await.unwrap();
        assert_eq!(merge_body["merge"]["merged"], true);
        assert_eq!(merge_body["merge"]["auto_committed"], true);
        assert_eq!(merge_body["merge"]["cleaned_worktree"], true);
        assert!(merge_body["task"]["worktree_path"].is_null());
        assert!(!wt1.path.exists(), "worktree directory should be removed after merge");
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("notes_wt1.txt")).unwrap(),
            "untracked line\n"
        );
        assert!(std::fs::read_to_string(repo_dir.join("shared.txt"))
            .unwrap()
            .contains("committed from wt1"));

        // 2. Conflicting merge must abort cleanly (leaving main pristine) and keep worktree intact.
        let wt2 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("conflicting edit"),
        )
        .await
        .unwrap();
        std::fs::write(wt2.path.join("shared.txt"), "wt2 conflict version\n").unwrap();
        std::fs::write(repo_dir.join("shared.txt"), "main conflicting version\n").unwrap();
        git_sync(&repo_dir, &["add", "shared.txt"]);
        git_sync(&repo_dir, &["commit", "-m", "main divergent edit"]);

        let task2 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Conflicting Task".into(),
                goal: "Test conflict handling".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt2.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt2.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let conflict_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
            .send()
            .await
            .unwrap();
        assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
        let conflict_json: Value = conflict_resp.json().await.unwrap();
        assert!(
            conflict_json["error"]
                .as_str()
                .unwrap_or("")
                .contains("shared.txt"),
            "conflict error should list conflicting file: {conflict_json}"
        );
        assert!(wt2.path.is_dir(), "worktree must be kept on merge conflict");
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("shared.txt")).unwrap(),
            "main conflicting version\n"
        );

        let del_resp: Value = client
            .delete(format!("{base}/api/orchestrator/tasks/{}", task2.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(del_resp["deleted"], true);
        assert_eq!(del_resp["cleaned_worktree"], true);
        assert!(!wt2.path.exists(), "worktree directory should be deleted on Discard");

        let branch_check = std::process::Command::new("git")
            .args(["show-ref", "--verify", "--quiet", &format!("refs/heads/{}", wt2.branch)])
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(!branch_check.success(), "roger/* branch should be deleted on Discard");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn no_diff_worktree_accept_cleans_worktree_even_with_dirty_main_and_rejects_modified_worktree() {
        let tmp = std::env::temp_dir().join(format!("roger-orch-nodiff-{}", Uuid::new_v4()));
        let repo_dir = tmp.join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();

        let git_sync = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .expect("git command should execute");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        git_sync(&repo_dir, &["init", "-b", "main"]);
        git_sync(&repo_dir, &["config", "user.email", "test@roger.dev"]);
        git_sync(&repo_dir, &["config", "user.name", "Roger Test"]);
        std::fs::write(repo_dir.join("README.md"), "# Base\n").unwrap();
        git_sync(&repo_dir, &["add", "."]);
        git_sync(&repo_dir, &["commit", "-m", "init"]);

        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let app = crate::build_app(state.clone(), std::sync::Arc::new(String::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Test Repo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        // Dirty main checkout with local WIP changes to prove Accept/no-op cleanup never touches it.
        std::fs::write(repo_dir.join("local_wip.txt"), "keep my local work\n").unwrap();

        // 1. Clean untouched worktree task + artifact (like a staging test run).
        let wt_clean = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("connext test email"),
        )
        .await
        .unwrap();

        let clean_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Run Connext test email".into(),
                goal: "Submit staging test email".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt_clean.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt_clean.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &clean_task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                latest_summary: Some("Submitted test email with HTTP 200.".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let log_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: clean_task.id.clone(),
                decision_id: None,
                kind: "doc".into(),
                title: "Response Log".into(),
                path: None,
                content: Some("HTTP 200 OK".into()),
                metadata: None,
            },
        )
        .unwrap();

        let clean_diff: crate::models::GitDiffResponse = client
            .get(format!("{base}/api/orchestrator/tasks/{}/diff", clean_task.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(clean_diff.available);
        assert!(clean_diff.files.is_empty());
        assert_eq!(clean_diff.commits_ahead, 0);

        let accept_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/accept", clean_task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(accept_resp.status(), StatusCode::OK);
        let accept_json: Value = accept_resp.json().await.unwrap();
        assert_eq!(accept_json["cleaned_worktree"], true);
        assert!(accept_json["task"]["worktree_path"].is_null());
        assert_eq!(accept_json["task"]["status"], "completed");
        assert!(!wt_clean.path.exists(), "empty worktree should be removed on Accept");

        // Task and its artifact remain preserved for History, and primary checkout WIP is untouched.
        assert!(store::get_task(&state.db, &clean_task.id).unwrap().is_some());
        assert!(store::get_artifact(&state.db, &log_art.id).unwrap().is_some());
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("local_wip.txt")).unwrap(),
            "keep my local work\n"
        );

        // 2. Modified worktree must be rejected by Accept with 409 Conflict, keeping worktree intact.
        let wt_dirty = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("dirty edit"),
        )
        .await
        .unwrap();
        std::fs::write(wt_dirty.path.join("draft.txt"), "new edit\n").unwrap();
        let dirty_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Dirty Task".into(),
                goal: "Has uncommitted edits".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt_dirty.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt_dirty.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let reject_dirty = client
            .post(format!("{base}/api/orchestrator/tasks/{}/accept", dirty_task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(reject_dirty.status(), StatusCode::CONFLICT);
        assert!(wt_dirty.path.is_dir(), "worktree with edits must never be deleted by Accept");

        // 3. Worktree with an empty commit ahead of main reports commits_ahead=1 and is rejected by Accept.
        let wt_empty_commit = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("empty commit"),
        )
        .await
        .unwrap();
        git_sync(&wt_empty_commit.path, &["commit", "--allow-empty", "-m", "empty marker"]);
        let empty_commit_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Empty Commit Task".into(),
                goal: "Has empty commit".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt_empty_commit.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt_empty_commit.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let empty_commit_diff: crate::models::GitDiffResponse = client
            .get(format!("{base}/api/orchestrator/tasks/{}/diff", empty_commit_task.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(empty_commit_diff.available);
        assert!(empty_commit_diff.files.is_empty());
        assert_eq!(empty_commit_diff.commits_ahead, 1);

        let reject_empty_commit = client
            .post(format!("{base}/api/orchestrator/tasks/{}/accept", empty_commit_task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(reject_empty_commit.status(), StatusCode::CONFLICT);
        assert!(wt_empty_commit.path.is_dir());

        // 4. Merge fast-path on a clean untouched worktree succeeds as noop even while main is dirty.
        let wt_noop = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("noop merge"),
        )
        .await
        .unwrap();
        let noop_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Noop Merge Task".into(),
                goal: "Verify dirty main does not block noop cleanup".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt_noop.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt_noop.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let noop_merge = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", noop_task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(noop_merge.status(), StatusCode::OK);
        let noop_json: Value = noop_merge.json().await.unwrap();
        assert_eq!(noop_json["merge"]["noop"], true);
        assert_eq!(noop_json["merge"]["cleaned_worktree"], true);
        assert!(!wt_noop.path.exists());
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("local_wip.txt")).unwrap(),
            "keep my local work\n"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn mockup_artifact_preview_serves_isolated_html_with_scoped_auth() {
        let tmp = std::env::temp_dir().join(format!("roger-orch-mockup-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let auth_secret = "master-secret-do-not-leak";
        let app = crate::build_app(state.clone(), std::sync::Arc::new(auth_secret.to_string()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Prototype interactive tabs".into(),
                goal: "Render clickable HTML mockup".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: Some(tmp.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let inline_html = "<!doctype html><button onclick=\"window.clicked=true\">Tab</button>";
        let inline_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "mockup".into(),
                title: "Inline Prototype".into(),
                path: None,
                content: Some(inline_html.into()),
                metadata: None,
            },
        )
        .unwrap();

        let file_html = "<!doctype html><script>document.body.dataset.ok='1'</script>";
        std::fs::write(tmp.join("proto.html"), file_html).unwrap();
        let file_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "mockup".into(),
                title: "File Prototype".into(),
                path: Some("proto.html".into()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();

        let doc_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "doc".into(),
                title: "Notes".into(),
                path: None,
                content: Some("# Notes".into()),
                metadata: None,
            },
        )
        .unwrap();

        // 1. Unauthenticated request is rejected
        let unauth = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/preview", inline_art.id))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // 2. Scoped preview token (?pt=...) succeeds for its exact artifact and serves interactive CSP
        let inline_pt = crate::compute_artifact_preview_token(auth_secret, &inline_art.id);
        assert!(!inline_pt.contains(auth_secret));
        let ok_resp = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/preview?pt={inline_pt}",
                inline_art.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);
        assert_eq!(
            ok_resp.headers().get("content-type").unwrap(),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            ok_resp.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        assert_eq!(ok_resp.headers().get("cache-control").unwrap(), "no-store");
        let csp = ok_resp
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("sandbox allow-scripts"), "csp={csp}");
        assert!(!csp.contains("allow-same-origin"), "csp={csp}");
        assert!(csp.contains("script-src 'unsafe-inline'"), "csp={csp}");
        assert!(csp.contains("connect-src 'none'"), "csp={csp}");
        let inline_body = ok_resp.text().await.unwrap();
        assert!(inline_body.contains(inline_html), "body missing inline html");
        assert!(
            inline_body.contains("data-roger-design-bridge"),
            "body missing design bridge script"
        );

        // 3. Scoped preview token cannot open another artifact or other API routes
        let wrong_art = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/preview?pt={inline_pt}",
                file_art.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_art.status(), StatusCode::UNAUTHORIZED);

        let other_route = client
            .get(format!("{base}/api/orchestrator?pt={inline_pt}"))
            .send()
            .await
            .unwrap();
        assert_eq!(other_route.status(), StatusCode::UNAUTHORIZED);

        // 4. File-backed mockup preview works with its own scoped token
        let file_pt = crate::compute_artifact_preview_token(auth_secret, &file_art.id);
        let file_resp = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/preview?pt={file_pt}",
                file_art.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(file_resp.status(), StatusCode::OK);
        let file_body = file_resp.text().await.unwrap();
        assert!(file_body.contains(file_html), "body missing file html");
        assert!(
            file_body.contains("data-roger-design-bridge"),
            "body missing design bridge script"
        );

        // 5. Non-mockup artifacts are rejected with 400 Bad Request
        let doc_pt = crate::compute_artifact_preview_token(auth_secret, &doc_art.id);
        let doc_resp = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/preview?pt={doc_pt}",
                doc_art.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(doc_resp.status(), StatusCode::BAD_REQUEST);

        // 6. Missing artifact returns 404 Not Found
        let missing_pt = crate::compute_artifact_preview_token(auth_secret, "oart_missing");
        let missing_resp = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/oart_missing/preview?pt={missing_pt}"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn promote_task_worktree_in_place_is_idempotent_emits_event_and_errors_cleanly() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("repo");
        init_temp_git_repo(&repo_dir);

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "avatar-repo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        // 1. Non-worktree task promotes in-place, persists fields, and emits TaskUpdated.
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Roger Avatar Prototype".into(),
                goal: "Prototype then build avatar".into(),
                project_id: Some(proj.id.clone()),
                branch: Some("main".into()),
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(task.worktree_path.is_none());

        let mut bus_rx = state.orchestrator.subscribe();
        let promoted = super::runner::promote_task_worktree(
            &state,
            &task.id,
            None,
            Some("roger avatar factory"),
        )
        .await
        .expect("promote non-worktree task");

        assert!(promoted.promoted);
        assert_eq!(promoted.task.id, task.id);
        let wt_path = promoted
            .task
            .worktree_path
            .as_deref()
            .expect("worktree_path should be set");
        assert!(std::path::Path::new(wt_path).is_dir());
        let wt_branch = promoted
            .task
            .branch
            .as_deref()
            .expect("branch should be set");
        assert!(
            wt_branch.starts_with("roger/roger-avatar-factory-"),
            "unexpected branch: {wt_branch}"
        );
        assert_eq!(promoted.task.base_branch.as_deref(), Some("main"));

        // Verify persisted in SQLite.
        let reloaded = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(reloaded.worktree_path.as_deref(), Some(wt_path));
        assert_eq!(reloaded.branch.as_deref(), Some(wt_branch));
        assert_eq!(reloaded.base_branch.as_deref(), Some("main"));

        // Verify TaskUpdated event was emitted.
        let saw_update = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while let Ok(ev) = bus_rx.recv().await {
                if let OrchEvent::TaskUpdated { task: updated } = ev {
                    if updated.id == task.id && updated.worktree_path.as_deref() == Some(wt_path) {
                        return true;
                    }
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(saw_update, "expected TaskUpdated event on worktree promotion");

        // Context block now reflects `worktree: yes` for the promoted task.
        let ctx_block = build_orchestrator_context_block(&state).await;
        assert!(ctx_block.contains("worktree: `yes`"));

        // 2. Second promotion on the same task is idempotent and preserves existing worktree.
        let again = super::runner::promote_task_worktree(
            &state,
            &task.id,
            Some("main"),
            Some("different-hint"),
        )
        .await
        .expect("idempotent re-promotion");
        assert!(!again.promoted);
        assert_eq!(again.task.worktree_path.as_deref(), Some(wt_path));
        assert_eq!(again.task.branch.as_deref(), Some(wt_branch));
        assert_eq!(again.task.base_branch.as_deref(), Some("main"));

        // 3. MCP tool `task_promote_worktree` works end-to-end on another non-worktree task.
        let task2 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Spec Thread".into(),
                goal: "Write spec then implement".into(),
                project_id: Some(proj.id.clone()),
                branch: Some("main".into()),
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let mcp_resp: Value = client
            .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "task_promote_worktree",
                    "arguments": {
                        "task_id": task2.id,
                        "branch": "main",
                        "worktree_hint": "spec-impl"
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mcp_text = mcp_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("mcp tool json text");
        let mcp_data: Value = serde_json::from_str(mcp_text).unwrap();
        assert_eq!(mcp_data["promoted"], true);
        assert!(mcp_data["task"]["worktree_path"].as_str().is_some());
        assert!(mcp_data["task"]["branch"]
            .as_str()
            .unwrap()
            .starts_with("roger/spec-impl-"));
        assert_eq!(mcp_data["task"]["base_branch"], "main");

        // 4. Clean error cases: missing task, non-git repo, missing project, cancelled task.
        let missing_err =
            super::runner::promote_task_worktree(&state, "otask_does_not_exist", None, None)
                .await
                .unwrap_err();
        assert!(
            missing_err.to_ascii_lowercase().contains("not found"),
            "unexpected missing err: {missing_err}"
        );

        let non_git_dir = tmp.join("plain-folder");
        std::fs::create_dir_all(&non_git_dir).unwrap();
        let non_git_proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "plain".into(),
                description: String::new(),
                path: Some(non_git_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let non_git_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Plain Folder Task".into(),
                goal: "Try promoting non-git folder".into(),
                project_id: Some(non_git_proj.id.clone()),
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let non_git_err =
            super::runner::promote_task_worktree(&state, &non_git_task.id, None, None)
                .await
                .unwrap_err();
        assert!(
            non_git_err.to_ascii_lowercase().contains("not a git repository"),
            "unexpected non-git err: {non_git_err}"
        );

        let no_proj_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "No Project Task".into(),
                goal: "No project attached".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let no_proj_err =
            super::runner::promote_task_worktree(&state, &no_proj_task.id, None, None)
                .await
                .unwrap_err();
        assert!(
            no_proj_err
                .to_ascii_lowercase()
                .contains("no associated project"),
            "unexpected no-project err: {no_proj_err}"
        );

        let cancelled_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Cancelled Task".into(),
                goal: "Already cancelled".into(),
                project_id: Some(proj.id.clone()),
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &cancelled_task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Cancelled),
                ..Default::default()
            },
        )
        .unwrap();
        let cancelled_err =
            super::runner::promote_task_worktree(&state, &cancelled_task.id, None, None)
                .await
                .unwrap_err();
        assert!(
            cancelled_err.to_ascii_lowercase().contains("cancelled"),
            "unexpected cancelled err: {cancelled_err}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn activity_summary_parses_helium_json_and_strips_fences() {
        let running_task = OrchTask {
            ticket_number: 1,
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            id: "otask_test".into(),
            title: "Improve thread view".into(),
            goal: "Show activity first".into(),
            status: OrchTaskStatus::Running,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            task_class: None,
            model_tier: None,
            work_key: None,
            latest_summary: String::new(),
            current_activity: Some("Running tests".into()),
            queue_reason: None,
            compute_paused_at: None,
            error: None,
            suggested_actions: vec![],
            run_targets: vec![],
            merge_queued: false,
            merge_queued_strategy: None,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            merge_push_error: None,
            auto_resumed_at: None,
            auto_resume_count: 0,
            merge_blocker: None,
            conflict_resolution: None,
            work_stage: "building".into(),
            parent_task_id: None,
            source_task_ids: vec![],
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: vec![],
            autonomy_mode: AutonomyMode::Off,
            loop_config: None,
            loop_state: None,
            created_at: "2026-12-20T00:00:00Z".into(),
            updated_at: "2026-12-20T00:00:00Z".into(),
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
        };

        let raw = r#"```json
{
  "headline": "Mapped out thread clicks and wired Helium-backed activity summaries.",
  "current_focus": "Verifying backend caching and fallback behavior",
  "steps": [
    { "phase": "Explored", "summary": "Reviewed how the threads dock and inspector route clicks.", "status": "done" },
    { "phase": "Built", "summary": "Added a cached activity-summary endpoint powered by Helium.", "status": "done" },
    { "phase": "Verifying", "summary": "Running backend unit tests to confirm caching works.", "status": "in_progress" }
  ]
}
```"#;

        let parsed = super::activity_summary::parse_ai_activity_json(
            raw,
            &running_task,
            "helium",
            Some("Gemini 4 Helium".into()),
            "fp123".into(),
            3,
            12,
        )
        .expect("should parse fenced Helium JSON");

        assert_eq!(parsed.source, "helium");
        assert_eq!(parsed.model.as_deref(), Some("Gemini 4 Helium"));
        assert_eq!(
            parsed.current_focus.as_deref(),
            Some("Verifying backend caching and fallback behavior")
        );
        assert_eq!(parsed.steps.len(), 3);
        assert_eq!(parsed.steps[2].status, "in_progress");
        assert_eq!(parsed.tool_call_count, 12);

        // Completed tasks drop current_focus and coerce in_progress steps to done.
        let mut done_task = running_task;
        done_task.status = OrchTaskStatus::Completed;
        let parsed_done = super::activity_summary::parse_ai_activity_json(
            raw,
            &done_task,
            "helium",
            Some("Gemini 4 Helium".into()),
            "fp124".into(),
            3,
            12,
        )
        .expect("should parse completed task JSON");
        assert!(parsed_done.current_focus.is_none());
        assert_eq!(parsed_done.steps[2].status, "done");
    }

    #[test]
    fn activity_summary_deterministic_fallback_groups_raw_tools_and_includes_live_state() {
        let task = OrchTask {
            ticket_number: 1,
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            id: "otask_det".into(),
            title: "Wire activity summary".into(),
            goal: "Make clicking a thread open clean activity".into(),
            status: OrchTaskStatus::Running,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            task_class: None,
            model_tier: None,
            work_key: None,
            latest_summary: String::new(),
            current_activity: Some("Editing inspector component".into()),
            queue_reason: None,
            compute_paused_at: None,
            error: None,
            suggested_actions: vec![],
            run_targets: vec![],
            merge_queued: false,
            merge_queued_strategy: None,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            merge_push_error: None,
            auto_resumed_at: None,
            auto_resume_count: 0,
            merge_blocker: None,
            conflict_resolution: None,
            work_stage: "building".into(),
            parent_task_id: None,
            source_task_ids: vec![],
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: vec![],
            autonomy_mode: AutonomyMode::Off,
            loop_config: None,
            loop_state: None,
            created_at: "2026-12-20T00:00:00Z".into(),
            updated_at: "2026-12-20T00:00:00Z".into(),
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
        };

        let make_tc = |id: &str, kind: &str, title: &str| crate::models::ToolCallRecord {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
            status: "completed".into(),
            input: None,
            output: None,
            diff: None,
        };

        let messages = vec![
            OrchTaskMessage {
                id: "m1".into(),
                task_id: task.id.clone(),
                role: "user".into(),
                content: "Build activity summaries".into(),
                attachments: vec![],
                thoughts: vec![],
                tool_calls: vec![],
                created_at: "2026-12-20T00:00:01Z".into(),
            },
            OrchTaskMessage {
                id: "m2".into(),
                task_id: task.id.clone(),
                role: "assistant".into(),
                content: "Implemented the backend endpoint and verified SQLite caching.".into(),
                attachments: vec![],
                thoughts: vec!["Checking how routes.rs wires orchestrator endpoints".into()],
                tool_calls: vec![
                    make_tc("tc1", "read", "read_file src/routes.rs"),
                    make_tc("tc2", "search", "grep helium backend/src"),
                    make_tc("tc3", "edit", "edit_file backend/src/routes.rs"),
                    make_tc("tc4", "command", "cargo test orchestrator"),
                ],
                created_at: "2026-12-20T00:00:02Z".into(),
            },
        ];

        let live = super::bus::LiveTaskTranscript {
            activity: "Polishing the timeline UI".into(),
            accumulated: "Updating the inspector component now.".into(),
            thoughts: vec!["Making sure raw tool calls stay collapsed by default".into()],
            tool_calls: vec![make_tc("tc5", "edit", "edit_file OrchestratorInspector.svelte")],
        };

        let fp_without_live = super::activity_summary::compute_activity_fingerprint(
            &task,
            &messages,
            &[],
            &[],
            None,
        );
        let fp_with_live = super::activity_summary::compute_activity_fingerprint(
            &task,
            &messages,
            &[],
            &[],
            Some(&live),
        );
        assert_ne!(fp_without_live, fp_with_live);

        let (_sys, prompt) = super::activity_summary::build_summarizer_prompts(
            &task,
            &messages,
            &[],
            &[],
            Some(&live),
        );
        assert!(prompt.contains("Currently active in-progress turn"));
        assert!(prompt.contains("2 read/search ops"));

        let fallback = super::activity_summary::build_deterministic_summary(
            &task,
            &messages,
            &[],
            &[],
            Some(&live),
            fp_with_live,
            3,
            5,
        );
        assert_eq!(fallback.source, "deterministic");
        assert_eq!(fallback.tool_call_count, 5);
        assert_eq!(
            fallback.current_focus.as_deref(),
            Some("Polishing the timeline UI")
        );
        let phases: Vec<&str> = fallback.steps.iter().map(|s| s.phase.as_str()).collect();
        assert!(phases.contains(&"Explored"));
        assert!(phases.contains(&"Built"));
        assert!(phases.contains(&"Verified"));
        // Deterministic fallback must not dump raw tool function names.
        for step in &fallback.steps {
            assert!(!step.summary.contains("read_file"));
            assert!(!step.summary.contains("edit_file"));
        }
    }

    #[tokio::test]
    async fn orchestrator_activity_summary_endpoint_caches_refreshes_and_falls_back() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // Point both CLIs to a fast-failing script so tests never spawn external host CLIs.
        let fail_script = tmp.join("fail-cli.sh");
        std::fs::write(&fail_script, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fail_script, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let fail_path = fail_script.to_string_lossy().to_string();
        state
            .db
            .patch_settings(PatchSettingsReq {
                antigravity_cli_path: Some(fail_path.clone()),
                claude_cli_path: Some(fail_path),
                ..Default::default()
            })
            .unwrap();

        // 404 on unknown task
        let missing = client
            .get(format!("{base}/api/orchestrator/tasks/otask_missing/activity-summary"))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Refactor notifications".into(),
                goal: "Deduplicate toast notifications across threads".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "agy".into(),
                model: "gemini-4-neon-high".into(),
                ..Default::default()
            },
        )
        .unwrap();

        store::add_task_message(
            &state.db,
            &task.id,
            "user",
            "Please deduplicate thread notifications",
            vec![],
            vec![],
        )
        .unwrap();
        store::add_task_message(
            &state.db,
            &task.id,
            "assistant",
            "Audited the notification store and added a key-based dedupe guard.",
            vec!["Checking how toasts are triggered on task completion".into()],
            vec![
                crate::models::ToolCallRecord {
                    id: "t1".into(),
                    title: "Read toast store".into(),
                    kind: "read".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
                crate::models::ToolCallRecord {
                    id: "t2".into(),
                    title: "Edit notification dedupe".into(),
                    kind: "edit".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
            ],
        )
        .unwrap();

        // First call computes summary and stores it in SQLite cache.
        let r1: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(r1.task_id, task.id);
        assert_eq!(r1.source, "deterministic");
        assert!(!r1.cached);
        assert_eq!(r1.message_count, 2);
        assert_eq!(r1.tool_call_count, 2);
        assert!(!r1.steps.is_empty());

        // Second call hits the SQLite cache immediately.
        let r2: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(r2.cached);
        assert_eq!(r2.fingerprint, r1.fingerprint);
        assert_eq!(r2.headline, r1.headline);
        assert_eq!(r2.steps, r1.steps);

        // Explicit ?refresh=true bypasses cache.
        let r3: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary?refresh=true",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!r3.cached);
        assert_eq!(r3.fingerprint, r1.fingerprint);

        // Adding a new turn invalidates the fingerprint and produces a fresh summary.
        store::add_task_message(
            &state.db,
            &task.id,
            "assistant",
            "Ran the full test suite and confirmed zero duplicate toasts.",
            vec![],
            vec![crate::models::ToolCallRecord {
                id: "t3".into(),
                title: "bun test".into(),
                kind: "command".into(),
                status: "completed".into(),
                input: None,
                output: None,
                diff: None,
            }],
        )
        .unwrap();

        let r4: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!r4.cached);
        assert_ne!(r4.fingerprint, r1.fingerprint);
        assert_eq!(r4.message_count, 3);
        assert_eq!(r4.tool_call_count, 3);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn plan_decisions_migrate_legacy_table_and_persist_questions() {
        let tmp = std::env::temp_dir().join(format!("roger-orch-plan-mig-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("clankers.db");
        {
            // Simulate a legacy DB before kind and questions_json existed on orch_decisions.
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE orch_tasks (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    goal TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL DEFAULT 'queued',
                    project_id TEXT,
                    branch TEXT,
                    worktree_path TEXT,
                    agent_id TEXT NOT NULL DEFAULT 'agy',
                    model TEXT NOT NULL DEFAULT 'gemini-4-neon-high',
                    latest_summary TEXT NOT NULL DEFAULT '',
                    current_activity TEXT,
                    error TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE orch_decisions (
                    id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    title TEXT NOT NULL,
                    question TEXT NOT NULL,
                    summary TEXT NOT NULL DEFAULT '',
                    options_json TEXT NOT NULL DEFAULT '[]',
                    status TEXT NOT NULL DEFAULT 'pending',
                    answer TEXT,
                    created_at TEXT NOT NULL,
                    resolved_at TEXT
                );
                INSERT INTO orch_tasks (id, title, created_at, updated_at)
                VALUES ('otask_legacy', 'Legacy Task', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                INSERT INTO orch_decisions (id, task_id, title, question, summary, options_json, status, created_at)
                VALUES ('odec_legacy', 'otask_legacy', 'Old choice', 'Pick one?', '', '[]', 'pending', '2026-01-01T00:00:00Z');
                ",
            )
            .unwrap();
        }

        let db = Database::open(&tmp).unwrap();
        let legacy = store::get_decision(&db, "odec_legacy").unwrap().unwrap();
        assert_eq!(legacy.kind, "decision");
        assert!(legacy.questions.is_empty());

        let plan = store::create_decision(
            &db,
            CreateOrchDecisionParams {
                task_id: "otask_legacy".into(),
                kind: Some("plan".into()),
                title: "Workflow Plan".into(),
                question: String::new(), // Plan kind defaults question when omitted
                summary: "Three-stage workflow".into(),
                options: vec![],
                questions: vec![
                    OrchDecisionQuestion {
                        id: "skip".into(),
                        prompt: "Skip Plan Card for 1-file fixes?".into(),
                        section_heading: Some("1. Scope Rules".into()),
                        options: vec![
                            OrchDecisionOption {
                                id: "yes".into(),
                                label: "Skip trivial".into(),
                                description: Some("Fast path".into()),
                                recommended: true,
                            },
                            OrchDecisionOption {
                                id: "no".into(),
                                label: "Always plan".into(),
                                description: None,
                                recommended: false,
                            },
                        ],
                        allow_custom: true,
                    },
                    OrchDecisionQuestion {
                        id: String::new(), // auto-generates id
                        prompt: "Distinct badge?".into(),
                        section_heading: None,
                        options: vec![],
                        allow_custom: true,
                    },
                ],
            },
        )
        .unwrap();

        assert_eq!(plan.kind, "plan");
        assert!(!plan.question.is_empty());
        assert_eq!(plan.questions.len(), 2);
        assert_eq!(plan.questions[0].id, "skip");
        assert_eq!(plan.questions[0].options.len(), 2);
        assert!(plan.questions[1].id.starts_with("q_"));

        let reloaded = store::get_decision(&db, &plan.id).unwrap().unwrap();
        assert_eq!(reloaded.kind, "plan");
        assert_eq!(reloaded.questions, plan.questions);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn resolving_a_decision_with_resume_moves_thread_into_worktree_before_the_turn() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("plan-repo");
        init_temp_git_repo(&repo_dir);

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "plan-repo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Stacked Plan Flow".into(),
                goal: "Build stacked plan cards".into(),
                project_id: Some(proj.id.clone()),
                branch: Some("main".into()),
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        // 1. Resolving without resuming starts no turn, so no worktree is needed yet.
        let plan_v1 = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan v1".into(),
                question: String::new(),
                summary: "Initial draft".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();

        let rev_resp = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                plan_v1.id
            ))
            .json(&json!({
                "action": "revise",
                "answer": "Please split open questions into sub-decisions.",
                "resume": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(rev_resp.status(), StatusCode::OK);

        let after_revise = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert!(
            after_revise.worktree_path.is_none(),
            "resolving without resume must not create a worktree"
        );

        // 2. Resuming runs a turn, which must happen inside a worktree.
        let plan_v2 = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan v2".into(),
                question: String::new(),
                summary: "Updated stacked plan".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();

        let app_resp = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                plan_v2.id
            ))
            .json(&json!({
                "action": "approve",
                "answer": "Q1: Skip trivial\nQ2: Stacked sub-decisions",
                "resume": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(app_resp.status(), StatusCode::OK);
        let resolved: OrchDecision = app_resp.json().await.unwrap();
        assert_eq!(resolved.kind, "plan");
        assert_eq!(resolved.status, "resolved");

        let after_approve = store::get_task(&state.db, &task.id).unwrap().unwrap();
        let wt_path = after_approve
            .worktree_path
            .as_deref()
            .expect("resuming a thread must move it into a git worktree first");
        assert!(std::path::Path::new(wt_path).is_dir());
        assert!(after_approve
            .branch
            .as_deref()
            .is_some_and(|b| b.starts_with("roger/")));

        // Clean up temp worktree cleanly before removing temp dir.
        let _ = crate::workspace::git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            std::path::Path::new(wt_path),
            after_approve.branch.as_deref(),
        )
        .await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn orchestrator_merge_blocker_recovery_strategies_and_safety_guards() {
        let tmp =
            std::env::temp_dir().join(format!("roger-orch-merge-recovery-{}", Uuid::new_v4()));
        let repo_dir = tmp.join("repo");
        let data_dir = tmp.join("data");
        std::fs::create_dir_all(&repo_dir).unwrap();
        std::fs::create_dir_all(&data_dir).unwrap();

        let git_sync = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .expect("git must run");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };

        git_sync(&repo_dir, &["init", "-b", "main"]);
        git_sync(&repo_dir, &["config", "user.email", "test@roger.local"]);
        git_sync(&repo_dir, &["config", "user.name", "Roger Test"]);
        std::fs::write(repo_dir.join("shared.txt"), "base line\n").unwrap();
        std::fs::write(repo_dir.join("local.txt"), "local original\n").unwrap();
        git_sync(&repo_dir, &["add", "."]);
        git_sync(&repo_dir, &["commit", "-m", "initial commit"]);

        let db = Database::open(&data_dir).unwrap();
        let agents = AgentRegistry::open(&data_dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, data_dir.clone(), 0);
        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "RecoveryRepo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: "#888888".into(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        let app = crate::build_app(state.clone(), std::sync::Arc::new(String::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // --- 1. Dirty primary checkout -> structured dirty_primary blocker, then stash_and_merge ---
        let wt1 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("stash merge"),
        )
        .await
        .unwrap();
        std::fs::write(wt1.path.join("feature1.txt"), "from wt1\n").unwrap();

        // Dirty primary with both modified tracked file + untracked file.
        std::fs::write(repo_dir.join("local.txt"), "local modified wip\n").unwrap();
        std::fs::write(repo_dir.join("untracked_wip.txt"), "wip notes\n").unwrap();

        let task1 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Stash Merge Task".into(),
                goal: "Test stash_and_merge".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt1.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt1.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        // Default merge returns structured dirty_primary blocker.
        let blocked = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        let blocked_json: Value = blocked.json().await.unwrap();
        assert_eq!(blocked_json["blocker"]["code"], "dirty_primary");
        assert_eq!(blocked_json["blocker"]["primary_branch"], "main");
        assert_eq!(blocked_json["blocker"]["total_files"], 2);
        let strategies: Vec<&str> = blocked_json["blocker"]["suggested_strategies"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(strategies.contains(&"stash_and_merge"));
        assert!(strategies.contains(&"commit_wip_and_merge"));

        // Safety guard: repo_in_progress refuses even stash_and_merge.
        let fake_merge_head = repo_dir.join(".git").join("MERGE_HEAD");
        std::fs::write(&fake_merge_head, "0000000000000000000000000000000000000000\n").unwrap();
        let in_prog = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .json(&json!({ "strategy": "stash_and_merge" }))
            .send()
            .await
            .unwrap();
        assert_eq!(in_prog.status(), StatusCode::CONFLICT);
        let in_prog_json: Value = in_prog.json().await.unwrap();
        assert_eq!(in_prog_json["blocker"]["code"], "repo_in_progress");
        assert_eq!(in_prog_json["blocker"]["in_progress_op"], "merge");
        std::fs::remove_file(&fake_merge_head).unwrap();

        // Now run stash_and_merge: merges feature1.txt AND restores both dirty files.
        let stash_res = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .json(&json!({ "strategy": "stash_and_merge" }))
            .send()
            .await
            .unwrap();
        assert_eq!(stash_res.status(), StatusCode::OK);
        let stash_json: Value = stash_res.json().await.unwrap();
        assert_eq!(stash_json["merge"]["merged"], true);
        assert_eq!(stash_json["merge"]["stashed_primary"], true);
        assert_eq!(stash_json["merge"]["stash_restored"], true);
        assert!(stash_json["merge"]["warning"].is_null());
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("feature1.txt")).unwrap(),
            "from wt1\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("local.txt")).unwrap(),
            "local modified wip\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("untracked_wip.txt")).unwrap(),
            "wip notes\n"
        );

        // --- 2. commit_wip_and_merge commits primary WIP then merges cleanly ---
        let wt2 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("commit wip"),
        )
        .await
        .unwrap();
        std::fs::write(wt2.path.join("feature2.txt"), "from wt2\n").unwrap();

        let task2 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Commit WIP Task".into(),
                goal: "Test commit_wip_and_merge".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt2.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt2.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let wip_res = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
            .json(&json!({ "strategy": "commit_wip_and_merge" }))
            .send()
            .await
            .unwrap();
        assert_eq!(wip_res.status(), StatusCode::OK);
        let wip_json: Value = wip_res.json().await.unwrap();
        assert_eq!(wip_json["merge"]["merged"], true);
        assert!(wip_json["merge"]["wip_commit"].as_str().is_some());
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("feature2.txt")).unwrap(),
            "from wt2\n"
        );
        // Primary tree should now be completely clean after WIP commit + merge.
        assert!(git_sync(&repo_dir, &["status", "--porcelain"]).trim().is_empty());

        // --- 3. stash_and_merge when stash pop conflicts preserves stash@{0} and reports warning ---
        let wt3 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("stash conflict"),
        )
        .await
        .unwrap();
        std::fs::write(wt3.path.join("shared.txt"), "wt3 version of shared\n").unwrap();
        // Dirty same line in primary so stash pop will conflict with the freshly merged shared.txt.
        std::fs::write(repo_dir.join("shared.txt"), "primary dirty version of shared\n").unwrap();

        let task3 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Stash Pop Conflict Task".into(),
                goal: "Ensure stash is never dropped on pop conflict".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt3.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt3.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let pop_conflict = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task3.id))
            .json(&json!({ "strategy": "stash_and_merge" }))
            .send()
            .await
            .unwrap();
        assert_eq!(pop_conflict.status(), StatusCode::OK);
        let pop_json: Value = pop_conflict.json().await.unwrap();
        assert_eq!(pop_json["merge"]["merged"], true);
        assert_eq!(pop_json["merge"]["stashed_primary"], true);
        assert_eq!(pop_json["merge"]["stash_restored"], false);
        assert_eq!(pop_json["merge"]["stash_ref"], "stash@{0}");
        assert!(pop_json["merge"]["warning"]
            .as_str()
            .unwrap_or("")
            .contains("stash@{0}"));
        // Verify stash entry is preserved in git!
        assert!(
            !git_sync(&repo_dir, &["stash", "list"]).trim().is_empty(),
            "stash must remain intact when stash pop conflicts"
        );

        // Clean repo after pop-conflict test before testing merge conflict + rollback.
        git_sync(&repo_dir, &["checkout", "--theirs", "shared.txt"]);
        git_sync(&repo_dir, &["add", "shared.txt"]);
        git_sync(&repo_dir, &["reset", "--hard", "HEAD"]);
        git_sync(&repo_dir, &["stash", "drop"]);

        // --- 4. Merge conflict with dirty primary + stash_and_merge rolls back stash & offers rebase_in_thread ---
        let wt4 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("conflict rollback"),
        )
        .await
        .unwrap();
        std::fs::write(wt4.path.join("shared.txt"), "wt4 conflicting content\n").unwrap();
        // Diverge main on shared.txt and commit it.
        std::fs::write(repo_dir.join("shared.txt"), "main diverged content\n").unwrap();
        git_sync(&repo_dir, &["add", "shared.txt"]);
        git_sync(&repo_dir, &["commit", "-m", "main diverged"]);
        // Also leave an unrelated dirty edit on main to test stash rollback!
        std::fs::write(repo_dir.join("local.txt"), "keep me after conflict rollback\n").unwrap();

        let task4 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Conflict Rebase Task".into(),
                goal: "Test merge_conflict blocker and rebase_in_thread".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt4.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt4.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let conf_res = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task4.id))
            .json(&json!({ "strategy": "stash_and_merge" }))
            .send()
            .await
            .unwrap();
        assert_eq!(conf_res.status(), StatusCode::CONFLICT);
        let conf_json: Value = conf_res.json().await.unwrap();
        assert_eq!(conf_json["blocker"]["code"], "merge_conflict");
        assert_eq!(conf_json["blocker"]["suggested_strategies"], json!(["rebase_in_thread"]));
        assert!(wt4.path.is_dir(), "worktree must stay intact on conflict");
        // Verify stash was rolled back cleanly so local.txt dirty edit is still present!
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("local.txt")).unwrap(),
            "keep me after conflict rollback\n"
        );
        assert!(
            git_sync(&repo_dir, &["stash", "list"]).trim().is_empty(),
            "auto-stash should have been popped back on merge conflict rollback"
        );

        // Now trigger rebase_in_thread strategy and confirm it resumes the task with a rebase prompt.
        let rebase_res = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task4.id))
            .json(&json!({
                "strategy": "rebase_in_thread",
                "conflict_files": ["shared.txt"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(rebase_res.status(), StatusCode::OK);
        let rebase_json: Value = rebase_res.json().await.unwrap();
        assert_eq!(rebase_json["rebased_in_thread"], true);
        assert!(rebase_json["merge"].is_null());

        let msgs = store::list_task_messages(&state.db, &task4.id).unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.role == "user" && m.content.contains("git rebase main") && m.content.contains("shared.txt")),
            "expected rebase_in_thread to send conflict resolution prompt: {msgs:?}"
        );

        // Stop the mock worker turn & clean up temp directories.
        state.orchestrator.stop_active_task(&task4.id).await;
        let _ = crate::workspace::git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &wt4.path,
            Some(&wt4.branch),
        )
        .await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn background_activity_summary_warms_on_settle_and_serves_instant_cache_hit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_hook = calls.clone();
        state
            .orchestrator
            .set_summary_test_hook(Some(Arc::new(move |task, _sys, _user| {
                let n = calls_hook.fetch_add(1, Ordering::SeqCst) + 1;
                Box::pin(async move {
                    let payload = json!({
                        "headline": format!("Summary #{n} for {} ({})", task.title, task.status.as_str()),
                        "current_focus": if matches!(task.status, OrchTaskStatus::NeedsDecision) {
                            Some("Waiting on your decision")
                        } else {
                            None
                        },
                        "steps": [
                            {
                                "phase": "Completed",
                                "summary": format!("Pre-warmed background summary pass {n}."),
                                "status": if task.status == OrchTaskStatus::Failed { "failed" } else { "done" }
                            }
                        ]
                    })
                    .to_string();
                    Some((payload, "helium", "Gemini 4 Helium".to_string()))
                })
            })))
            .await;

        let mut bus_rx = state.orchestrator.subscribe();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Pre-warm summaries".into(),
                goal: "Warm activity summary on settle".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "agy".into(),
                model: "gemini-4-neon-high".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::add_task_message(
            &state.db,
            &task.id,
            "assistant",
            "Implemented proactive background summarization.",
            vec![],
            vec![],
        )
        .unwrap();

        // 1. Settle via TaskCompleted -> triggers immediate background Helium summary & WS push.
        let completed = store::update_task(
            &state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                latest_summary: Some("Background summaries are now pre-warmed.".into()),
                current_activity: Some(None),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskCompleted {
                task_id: completed.id.clone(),
                title: completed.title.clone(),
                summary: completed.latest_summary.clone(),
                artifacts: vec![],
            },
        );

        let pushed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                    if summary.task_id == task.id {
                        break summary;
                    }
                }
            }
        })
        .await
        .expect("expected live TaskActivitySummaryUpdated event after TaskCompleted");

        assert_eq!(pushed.source, "helium");
        assert_eq!(pushed.model.as_deref(), Some("Gemini 4 Helium"));
        assert!(pushed.headline.contains("Summary #1"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Verify WS serialization uses snake_case and event is ephemeral (not persisted to orch_events).
        let ws_json = serde_json::to_value(ServerEvent::OrchestratorEvent(
            OrchEvent::TaskActivitySummaryUpdated {
                summary: pushed.clone(),
            },
        ))
        .unwrap();
        assert_eq!(ws_json["payload"]["kind"], "task_activity_summary_updated");
        assert_eq!(ws_json["payload"]["summary"]["task_id"], task.id);
        let persisted_events = store::list_events(&state.db, 50).unwrap();
        assert!(
            !persisted_events
                .iter()
                .any(|e| e.event_type == "task_activity_summary_updated"),
            "TaskActivitySummaryUpdated must be ephemeral"
        );

        // GET /activity-summary must hit the pre-warmed SQLite cache immediately with 0 extra calls!
        let cached_resp: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(cached_resp.cached, "expected instant SQLite cache hit");
        assert_eq!(cached_resp.fingerprint, pushed.fingerprint);
        assert_eq!(cached_resp.headline, pushed.headline);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 2. DecisionRequested (`needs_decision`) -> immediately pre-warms updated summary.
        let decision = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "Confirm rollout".into(),
                question: "Enable for all threads?".into(),
                summary: "Cheap Helium summaries".into(),
                options: vec![],
                kind: None,
                questions: vec![],
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::NeedsDecision),
                ..Default::default()
            },
        )
        .unwrap();
        state.orchestrator.publish_event(
            &state,
            OrchEvent::DecisionRequested {
                decision,
                task_title: task.title.clone(),
                artifacts: vec![],
            },
        );

        let pushed_dec = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                    if summary.task_id == task.id && summary.headline.contains("Summary #2") {
                        break summary;
                    }
                }
            }
        })
        .await
        .expect("expected TaskActivitySummaryUpdated after DecisionRequested");
        assert_eq!(
            pushed_dec.current_focus.as_deref(),
            Some("Waiting on your decision")
        );

        let cached_dec: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(cached_dec.cached);
        assert_eq!(cached_dec.fingerprint, pushed_dec.fingerprint);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 3. TaskFailed -> immediately pre-warms failure summary.
        store::update_task(
            &state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Failed),
                error: Some(Some("Build failed".into())),
                ..Default::default()
            },
        )
        .unwrap();
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskFailed {
                task_id: task.id.clone(),
                title: task.title.clone(),
                error: "Build failed".into(),
            },
        );

        let pushed_fail = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                    if summary.task_id == task.id && summary.headline.contains("Summary #3") {
                        break summary;
                    }
                }
            }
        })
        .await
        .expect("expected TaskActivitySummaryUpdated after TaskFailed");

        let cached_fail: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(cached_fail.cached);
        assert_eq!(cached_fail.fingerprint, pushed_fail.fingerprint);
        assert_eq!(calls.load(Ordering::SeqCst), 3);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn background_activity_summary_deduplicates_inflight_and_skips_unchanged_fingerprint() {
        use super::activity_summary::{
            schedule_background_refresh, ActivitySummarySchedulerConfig, SummaryRefreshPriority,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::sync::Notify;

        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        state
            .orchestrator
            .set_summary_scheduler_config(ActivitySummarySchedulerConfig {
                milestone_cooldown: std::time::Duration::from_millis(60),
                milestone_debounce: std::time::Duration::from_millis(20),
            })
            .await;

        let calls = Arc::new(AtomicUsize::new(0));
        let started_notify = Arc::new(Notify::new());
        let release_notify = Arc::new(Notify::new());

        let calls_h = calls.clone();
        let started_h = started_notify.clone();
        let release_h = release_notify.clone();

        state
            .orchestrator
            .set_summary_test_hook(Some(Arc::new(move |task, _sys, _user| {
                let n = calls_h.fetch_add(1, Ordering::SeqCst) + 1;
                let started = started_h.clone();
                let release = release_h.clone();
                Box::pin(async move {
                    started.notify_one();
                    release.notified().await;
                    let payload = json!({
                        "headline": format!("Pass #{n} ({})", task.status.as_str()),
                        "current_focus": null,
                        "steps": [{ "phase": "Progress", "summary": format!("Step {n}."), "status": "done" }]
                    })
                    .to_string();
                    Some((payload, "helium", "Gemini 4 Helium".to_string()))
                })
            })))
            .await;

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Dedupe test".into(),
                goal: "Avoid redundant summarizer runs".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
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
                ..Default::default()
            },
        )
        .unwrap();
        state
            .orchestrator
            .update_live_transcript(
                &task.id,
                "Running tests".into(),
                "Working through the implementation cleanly.".into(),
                vec!["Inspecting routes".into(), "Checking cache".into()],
                vec![
                    crate::models::ToolCallRecord {
                        id: "tc1".into(),
                        title: "Read bus.rs".into(),
                        kind: "read".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                    crate::models::ToolCallRecord {
                        id: "tc2".into(),
                        title: "Edit runner.rs".into(),
                        kind: "edit".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                ],
            )
            .await;

        // Burst of 6 milestone triggers must coalesce into a single in-flight summarizer call.
        for _ in 0..6 {
            schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
        }

        tokio::time::timeout(std::time::Duration::from_secs(2), started_notify.notified())
            .await
            .expect("expected first milestone refresh to start");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Fire 4 more triggers while call #1 is still in-flight (with no fingerprint change).
        for _ in 0..4 {
            schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Release call #1 and wait past cooldown + debounce.
        release_notify.notify_one();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "unchanged fingerprint must not re-run summarizer"
        );

        // Even an Immediate trigger with unchanged fingerprint must skip without calling summarizer.
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let (runs, skips) = state.orchestrator.summary_schedule_stats(&task.id).await;
        assert_eq!(runs, 1);
        assert!(skips >= 1, "expected at least 1 fingerprint-matched skip");

        // Now simulate mid-turn task_complete followed by turn-end (clearing live transcript + saving message)
        // while call #2 is still in-flight -> must coalesce into call #3 for the final resting state!
        store::update_task(
            &state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                latest_summary: Some("Done".into()),
                ..Default::default()
            },
        )
        .unwrap();
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);
        tokio::time::timeout(std::time::Duration::from_secs(2), started_notify.notified())
            .await
            .expect("expected call #2 to start");
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // While call #2 is blocked, simulate turn end: clear live transcript and persist final message.
        state.orchestrator.clear_live_transcript(&task.id).await;
        store::add_task_message(
            &state.db,
            &task.id,
            "assistant",
            "All changes implemented and tests pass.",
            vec![],
            vec![],
        )
        .unwrap();
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);

        // Release call #2 -> scheduler must automatically kick off coalesced call #3.
        release_notify.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(2), started_notify.notified())
            .await
            .expect("expected coalesced call #3 for final resting fingerprint");
        assert_eq!(calls.load(Ordering::SeqCst), 3);

        let mut bus_rx = state.orchestrator.subscribe();
        release_notify.notify_one();
        let final_summary = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                    if summary.task_id == task.id && summary.headline.contains("Pass #3") {
                        break summary;
                    }
                }
            }
        })
        .await
        .expect("expected final summary broadcast for Pass #3");

        // Final GET must hit SQLite cache immediately with 0 additional summarizer calls.
        let resp: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(resp.cached);
        assert_eq!(resp.fingerprint, final_summary.fingerprint);
        assert_eq!(resp.headline, "Pass #3 (completed)");
        assert_eq!(calls.load(Ordering::SeqCst), 3);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn background_activity_summary_respects_milestone_threshold_cooldown_and_immediate_preemption()
    {
        use super::activity_summary::{
            schedule_background_refresh, ActivitySummarySchedulerConfig, SummaryRefreshPriority,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // Long 60s milestone cooldown so we can verify throttling AND immediate preemption on settle.
        state
            .orchestrator
            .set_summary_scheduler_config(ActivitySummarySchedulerConfig {
                milestone_cooldown: std::time::Duration::from_secs(60),
                milestone_debounce: std::time::Duration::from_millis(15),
            })
            .await;

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_h = calls.clone();
        state
            .orchestrator
            .set_summary_test_hook(Some(Arc::new(move |task, _sys, _user| {
                let n = calls_h.fetch_add(1, Ordering::SeqCst) + 1;
                Box::pin(async move {
                    let payload = json!({
                        "headline": format!("Milestone #{n} ({})", task.status.as_str()),
                        "current_focus": None::<String>,
                        "steps": [{ "phase": "Built", "summary": format!("Update {n}."), "status": "done" }]
                    })
                    .to_string();
                    Some((payload, "helium", "Gemini 4 Helium".to_string()))
                })
            })))
            .await;

        let mut bus_rx = state.orchestrator.subscribe();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Cooldown test".into(),
                goal: "Test milestone throttling and preemption".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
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
                ..Default::default()
            },
        )
        .unwrap();

        // 1. Only a single running tool call (below milestone threshold) -> skipped without burning cooldown.
        state
            .orchestrator
            .update_live_transcript(
                &task.id,
                "Reading file".into(),
                String::new(),
                vec![],
                vec![crate::models::ToolCallRecord {
                    id: "t1".into(),
                    title: "Read file".into(),
                    kind: "read".into(),
                    status: "running".into(),
                    input: None,
                    output: None,
                    diff: None,
                }],
            )
            .await;
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let (_, skips_before) = state.orchestrator.summary_schedule_stats(&task.id).await;
        assert!(skips_before >= 1);

        // 2. Complete the tool call & add a 2nd -> crosses threshold and runs promptly!
        state
            .orchestrator
            .update_live_transcript(
                &task.id,
                "Editing code".into(),
                String::new(),
                vec![],
                vec![
                    crate::models::ToolCallRecord {
                        id: "t1".into(),
                        title: "Read file".into(),
                        kind: "read".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                    crate::models::ToolCallRecord {
                        id: "t2".into(),
                        title: "Edit file".into(),
                        kind: "edit".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                ],
            )
            .await;
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
        let m1 = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                    if summary.task_id == task.id {
                        break summary;
                    }
                }
            }
        })
        .await
        .expect("expected first milestone summary to run");
        assert_eq!(m1.headline, "Milestone #1 (running)");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 3. More tool calls within the 60s cooldown -> throttled (no immediate second call).
        state
            .orchestrator
            .update_live_transcript(
                &task.id,
                "Running tests".into(),
                "Running full verification now.".into(),
                vec!["t1".into(), "t2".into()],
                vec![
                    crate::models::ToolCallRecord {
                        id: "t1".into(),
                        title: "Read file".into(),
                        kind: "read".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                    crate::models::ToolCallRecord {
                        id: "t2".into(),
                        title: "Edit file".into(),
                        kind: "edit".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                    crate::models::ToolCallRecord {
                        id: "t3".into(),
                        title: "Run tests".into(),
                        kind: "command".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                    crate::models::ToolCallRecord {
                        id: "t4".into(),
                        title: "Check lint".into(),
                        kind: "command".into(),
                        status: "completed".into(),
                        input: None,
                        output: None,
                        diff: None,
                    },
                ],
            )
            .await;
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "milestone within 60s cooldown must wait rather than spam"
        );

        // 4. Turn settles -> Immediate preempts the 60s sleeping timer immediately!
        state.orchestrator.clear_live_transcript(&task.id).await;
        store::add_task_message(
            &state.db,
            &task.id,
            "assistant",
            "Finished and verified.",
            vec![],
            vec![],
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                latest_summary: Some("All done.".into()),
                ..Default::default()
            },
        )
        .unwrap();
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskTurnFinished {
                task_id: task.id.clone(),
                title: task.title.clone(),
                summary: "All done.".into(),
                assistant_message: "Finished and verified.".into(),
            },
        );

        let m2 = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                    if summary.task_id == task.id && summary.headline.contains("Milestone #2") {
                        break summary;
                    }
                }
            }
        })
        .await
        .expect("expected Immediate settle to preempt sleeping 60s milestone timer");
        assert_eq!(m2.headline, "Milestone #2 (completed)");
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let resp: OrchActivitySummary = client
            .get(format!(
                "{base}/api/orchestrator/tasks/{}/activity-summary",
                task.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(resp.cached);
        assert_eq!(resp.fingerprint, m2.fingerprint);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn queued_auto_merge_for_running_threads_cancel_serialization_and_conflict_recovery() {
        let tmp = std::env::temp_dir().join(format!("roger-orch-queued-merge-{}", Uuid::new_v4()));
        let repo_dir = tmp.join("repo");
        let data_dir = tmp.join("data");
        std::fs::create_dir_all(&repo_dir).unwrap();
        std::fs::create_dir_all(&data_dir).unwrap();

        let git_sync = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .expect("git must run");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };

        git_sync(&repo_dir, &["init", "-b", "main"]);
        git_sync(&repo_dir, &["config", "user.email", "test@roger.local"]);
        git_sync(&repo_dir, &["config", "user.name", "Roger Test"]);
        std::fs::write(repo_dir.join("shared.txt"), "base line\n").unwrap();
        git_sync(&repo_dir, &["add", "."]);
        git_sync(&repo_dir, &["commit", "-m", "initial commit"]);

        let db = Database::open(&data_dir).unwrap();
        let agents = AgentRegistry::open(&data_dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, data_dir.clone(), 0);
        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "QueuedMergeRepo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: "#5e6ad2".into(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        let app = crate::build_app(state.clone(), std::sync::Arc::new(String::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();
        let mut bus_rx = state.orchestrator.subscribe();

        // --- 1. Clicking merge while a task is actively running queues (202) and auto-merges on completion ---
        let wt1 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("auto merge one"),
        )
        .await
        .unwrap();
        std::fs::write(wt1.path.join("auto1.txt"), "hello from auto1\n").unwrap();

        let task1 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Auto Merge One".into(),
                goal: "Queue merge while running".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt1.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt1.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let (run_id1, _cancel_rx1) = state.orchestrator.register_active_task(&task1.id).await;
        store::update_task(
            &state.db,
            &task1.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                ..Default::default()
            },
        )
        .unwrap();

        let q1 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(q1.status(), StatusCode::ACCEPTED);
        let q1_body: Value = q1.json().await.unwrap();
        assert_eq!(q1_body["queued"], true);
        assert_eq!(q1_body["task"]["merge_queued"], true);
        assert_eq!(q1_body["task"]["merge_queued_strategy"], "default");
        assert!(q1_body["merge"].is_null());

        // Simulate turn finishing cleanly (like runner.rs at end of turn).
        assert_eq!(
            state.orchestrator.finish_active_task(&task1.id, &run_id1).await,
            super::bus::FinishTaskOutcome::Normal
        );
        store::update_task(
            &state.db,
            &task1.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        super::routes::maybe_run_queued_merge(state.clone(), task1.id.clone()).await;

        let merged1 = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                if let Ok(OrchEvent::TaskMergeCompleted { task_id, merge, .. }) =
                    bus_rx.recv().await
                {
                    if task_id == task1.id {
                        break merge;
                    }
                }
            }
        })
        .await
        .expect("expected TaskMergeCompleted after running thread finished");
        assert!(merged1.merged);
        assert!(merged1.cleaned_worktree);
        assert!(!wt1.path.exists());
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("auto1.txt")).unwrap(),
            "hello from auto1\n"
        );
        let task1_after = store::get_task(&state.db, &task1.id).unwrap().unwrap();
        assert!(!task1_after.merge_queued);
        assert!(task1_after.worktree_path.is_none());

        // --- 2. Cancel queued merge via DELETE /merge and POST /merge { cancel: true } ---
        let wt2 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("cancel queued"),
        )
        .await
        .unwrap();
        std::fs::write(wt2.path.join("cancel_me.txt"), "do not auto merge\n").unwrap();

        let task2 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Cancel Queued Merge".into(),
                goal: "Test cancelling queued merge".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt2.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt2.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let (run_id2, _cancel_rx2) = state.orchestrator.register_active_task(&task2.id).await;
        store::update_task(
            &state.db,
            &task2.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                ..Default::default()
            },
        )
        .unwrap();

        let q2 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
            .json(&json!({ "strategy": "stash_and_merge" }))
            .send()
            .await
            .unwrap();
        assert_eq!(q2.status(), StatusCode::ACCEPTED);
        let q2_body: Value = q2.json().await.unwrap();
        assert_eq!(q2_body["task"]["merge_queued_strategy"], "stash_and_merge");

        let del2 = client
            .delete(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
            .send()
            .await
            .unwrap();
        assert_eq!(del2.status(), StatusCode::OK);
        let del2_body: Value = del2.json().await.unwrap();
        assert_eq!(del2_body["cancelled"], true);
        assert_eq!(del2_body["queued"], false);
        assert_eq!(del2_body["task"]["merge_queued"], false);

        // Re-queue and cancel via POST { cancel: true }.
        let q2b = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
            .send()
            .await
            .unwrap();
        assert_eq!(q2b.status(), StatusCode::ACCEPTED);

        let cancel2b = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
            .json(&json!({ "cancel": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(cancel2b.status(), StatusCode::OK);
        let cancel2b_body: Value = cancel2b.json().await.unwrap();
        assert_eq!(cancel2b_body["cancelled"], true);
        assert_eq!(cancel2b_body["task"]["merge_queued"], false);

        // Finishing task2 now must NOT auto-merge wt2.
        assert_eq!(
            state.orchestrator.finish_active_task(&task2.id, &run_id2).await,
            super::bus::FinishTaskOutcome::Normal
        );
        store::update_task(
            &state.db,
            &task2.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        super::routes::maybe_run_queued_merge(state.clone(), task2.id.clone()).await;
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        assert!(wt2.path.is_dir(), "cancelled queued merge must leave worktree intact");
        assert!(!repo_dir.join("cancel_me.txt").exists());

        // --- 3. Per-repo serialization: two completed tasks queued behind an active repo merge run cleanly one after another ---
        let wt3 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("serial three"),
        )
        .await
        .unwrap();
        std::fs::write(wt3.path.join("serial3.txt"), "from three\n").unwrap();
        let task3 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Serial Merge Three".into(),
                goal: "Serialize per repo".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt3.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt3.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task3.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        let wt4 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("serial four"),
        )
        .await
        .unwrap();
        std::fs::write(wt4.path.join("serial4.txt"), "from four\n").unwrap();
        let task4 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Serial Merge Four".into(),
                goal: "Serialize per repo".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt4.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt4.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task4.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        // Simulate another merge currently holding the repo lock.
        let canonical_repo = std::fs::canonicalize(&repo_dir)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let repo_lock = state.orchestrator.repo_merge_lock_for(&canonical_repo).await;
        let held_guard = repo_lock.lock_owned().await;

        let q3 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task3.id))
            .send()
            .await
            .unwrap();
        assert_eq!(q3.status(), StatusCode::ACCEPTED);
        let q4 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task4.id))
            .send()
            .await
            .unwrap();
        assert_eq!(q4.status(), StatusCode::ACCEPTED);

        // Release the lock: both queued merges should run sequentially without git lock collisions.
        drop(held_guard);
        let mut completed_serial: HashSet<String> = HashSet::new();
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while completed_serial.len() < 2 {
                if let Ok(OrchEvent::TaskMergeCompleted { task_id, merge, .. }) =
                    bus_rx.recv().await
                {
                    if task_id == task3.id || task_id == task4.id {
                        assert!(merge.merged);
                        completed_serial.insert(task_id);
                    }
                }
            }
        })
        .await
        .expect("both serialized repo merges should complete cleanly");
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("serial3.txt")).unwrap(),
            "from three\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("serial4.txt")).unwrap(),
            "from four\n"
        );

        // --- 4. Conflict during queued auto-merge pauses, clears queue flag, and emits TaskMergeBlocked ---
        let wt5 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("conflict queued"),
        )
        .await
        .unwrap();
        std::fs::write(wt5.path.join("shared.txt"), "branch 5 change\n").unwrap();
        git_sync(&wt5.path, &["add", "shared.txt"]);
        git_sync(&wt5.path, &["commit", "-m", "branch 5 edit"]);

        // Diverge main on the exact same line so auto-merge hits a conflict.
        std::fs::write(repo_dir.join("shared.txt"), "main divergent change\n").unwrap();
        git_sync(&repo_dir, &["add", "shared.txt"]);
        git_sync(&repo_dir, &["commit", "-m", "main divergent edit"]);

        let task5 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Conflict Queued Merge".into(),
                goal: "Test conflict pauses cleanly".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt5.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt5.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let (run_id5, _cancel_rx5) = state.orchestrator.register_active_task(&task5.id).await;
        store::update_task(
            &state.db,
            &task5.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                ..Default::default()
            },
        )
        .unwrap();

        let q5 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task5.id))
            .send()
            .await
            .unwrap();
        assert_eq!(q5.status(), StatusCode::ACCEPTED);

        assert_eq!(
            state.orchestrator.finish_active_task(&task5.id, &run_id5).await,
            super::bus::FinishTaskOutcome::Normal
        );
        store::update_task(
            &state.db,
            &task5.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        super::routes::maybe_run_queued_merge(state.clone(), task5.id.clone()).await;

        let blocked5 = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                if let Ok(OrchEvent::TaskMergeBlocked {
                    task_id, blocker, ..
                }) = bus_rx.recv().await
                {
                    if task_id == task5.id {
                        break blocker;
                    }
                }
            }
        })
        .await
        .expect("expected TaskMergeBlocked on git conflict")
        .expect("expected structured MergeBlockerInfo");
        assert_eq!(
            blocked5.code,
            crate::workspace::git_diff::MergeBlockerCode::MergeConflict
        );
        assert!(blocked5
            .suggested_strategies
            .iter()
            .any(|s| s == "rebase_in_thread"));
        let task5_after = store::get_task(&state.db, &task5.id).unwrap().unwrap();
        assert!(!task5_after.merge_queued);
        assert!(wt5.path.is_dir(), "worktree must remain intact on conflict");
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("shared.txt")).unwrap(),
            "main divergent change\n"
        );

        // --- 5. Safety: pending decision blocks merge and cancelling a task clears merge_queued ---
        let _dec = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task5.id.clone(),
                title: "Confirm conflict strategy".into(),
                question: "How to proceed?".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let blocked_dec = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task5.id))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_dec.status(), StatusCode::CONFLICT);

        // Cancel clears merge_queued.
        let (_run_id_c, _cancel_rx_c) = state.orchestrator.register_active_task(&task2.id).await;
        store::update_task(
            &state.db,
            &task2.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                merge_queued: Some(true),
                merge_queued_strategy: Some(Some("default".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let cancelled = super::routes::cancel_task_impl(&state, &task2.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);
        assert!(!cancelled.merge_queued);
        assert!(cancelled.merge_queued_strategy.is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn task_spawn_defaults_to_worktree_unless_repo_disabled_and_plan_approval_respects_repo_setting() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("wt-policy-repo");
        init_temp_git_repo(&repo_dir);

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "wt-policy-repo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        assert!(proj.default_use_worktree);

        // 1. Omitting `use_worktree` defaults to an isolated worktree when repo has default_use_worktree=true.
        let default_spawn_resp: Value = client
            .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Direct edit default worktree",
                        "project_id": proj.id,
                        "start": false
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let default_spawn: Value = serde_json::from_str(
            default_spawn_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("default spawn json text"),
        )
        .unwrap();
        let spawned_wt_path = default_spawn["task"]["worktree_path"]
            .as_str()
            .expect("omitting use_worktree should create a worktree by default")
            .to_string();
        let spawned_branch = default_spawn["task"]["branch"]
            .as_str()
            .expect("worktree branch")
            .to_string();
        assert!(std::path::Path::new(&spawned_wt_path).is_dir());
        assert!(spawned_branch.starts_with("roger/"));

        // 2. Explicit `use_worktree: false` is ignored: threads never run on the primary checkout.
        let stage1_resp: Value = client
            .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Stage 1 Plan",
                        "project_id": proj.id,
                        "use_worktree": false,
                        "start": false
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let stage1: Value = serde_json::from_str(
            stage1_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("stage1 json text"),
        )
        .unwrap();
        let stage1_wt_path = stage1["task"]["worktree_path"]
            .as_str()
            .expect("use_worktree=false must still create a worktree");
        assert!(std::path::Path::new(stage1_wt_path).is_dir());

        // 3. Disabling `default_use_worktree` per repo disables both default task_spawn worktrees
        //    and Plan approval auto-promotion for that repo.
        state
            .db
            .update_project(
                &proj.id,
                crate::models::UpdateProjectReq {
                    default_use_worktree: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();

        let opt_out_spawn_resp: Value = client
            .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "In-place edit repo",
                        "project_id": proj.id,
                        "start": false
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let opt_out_spawn: Value = serde_json::from_str(
            opt_out_spawn_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("opt-out spawn json text"),
        )
        .unwrap();
        assert!(
            opt_out_spawn["task"]["worktree_path"].is_null(),
            "repo with default_use_worktree=false must not create a worktree when use_worktree is omitted"
        );

        let opt_out_task_id = opt_out_spawn["task"]["id"].as_str().unwrap().to_string();
        let plan_dec = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: opt_out_task_id.clone(),
                kind: Some("plan".into()),
                title: "In-place Plan".into(),
                question: String::new(),
                summary: "Plan for in-place repo".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();

        let app_resp = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                plan_dec.id
            ))
            .json(&json!({
                "action": "approve",
                "answer": "Approved",
                "resume": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(app_resp.status(), StatusCode::OK);

        let after_approve = store::get_task(&state.db, &opt_out_task_id)
            .unwrap()
            .unwrap();
        assert!(
            after_approve.worktree_path.is_none(),
            "approving a plan on a repo with default_use_worktree=false must stay in primary checkout"
        );

        let _ = crate::workspace::git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            std::path::Path::new(&spawned_wt_path),
            Some(&spawned_branch),
        )
        .await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A project on a real git repo whose saved folder has since been renamed, and where it went.
    fn create_moved_project(
        state: &AppState,
        tmp: &std::path::Path,
        name: &str,
    ) -> (crate::models::Project, std::path::PathBuf) {
        let saved = tmp.join(name);
        init_temp_git_repo(&saved);
        let proj = create_folder_project(state, name, &saved.to_string_lossy());
        let moved = tmp.join(format!("{name}-moved"));
        std::fs::rename(&saved, &moved).unwrap();
        (proj, moved)
    }

    fn create_folder_project(state: &AppState, name: &str, path: &str) -> crate::models::Project {
        state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: name.into(),
                description: String::new(),
                path: Some(path.into()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap()
    }

    fn point_project_at(state: &AppState, project_id: &str, folder: &std::path::Path) {
        state
            .db
            .update_project(
                project_id,
                crate::models::UpdateProjectReq {
                    path: Some(folder.to_string_lossy().to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
    }

    fn create_project_thread(state: &AppState, project_id: &str, title: &str) -> OrchTask {
        store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: title.into(),
                goal: title.into(),
                project_id: Some(project_id.into()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn missing_folder_message(proj: &crate::models::Project) -> String {
        format!(
            "Project folder not found: {}. Update the folder for \"{}\", then try again.",
            proj.path, proj.name
        )
    }

    /// Returns whether the tool refused, and its text.
    async fn call_task_spawn(base: &str, mut arguments: Value) -> (bool, String) {
        arguments["agent_id"] = json!("mock");
        arguments["model"] = json!("mock-default");
        let (status, body) = post_json(
            format!("{base}/mcp/orchestrator?role=orchestrator"),
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "task_spawn", "arguments": arguments }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        (
            body["result"]["isError"].as_bool().unwrap_or(false),
            body["result"]["content"][0]["text"].as_str().unwrap().to_string(),
        )
    }

    fn task_count(state: &AppState) -> usize {
        store::list_tasks(&state.db, None, None, None).unwrap().len()
    }

    #[tokio::test]
    async fn missing_project_folder_refuses_new_threads_without_leaving_a_card() {
        let (base, state, tmp) = spawn_test_server().await;
        let (proj, moved) = create_moved_project(&state, &tmp, "gone-repo");
        let source = create_project_thread(&state, &proj.id, "Audit");
        let blocker = create_project_thread(&state, &proj.id, "Blocker");
        let before = task_count(&state);

        let spawn = json!({ "title": "New work", "project_id": proj.id });
        for extra in [
            json!({}),
            json!({ "start": false }),
            json!({ "use_worktree": true }),
            json!({ "blocked_by": [blocker.id] }),
        ] {
            let mut args = spawn.clone();
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let (refused, text) = call_task_spawn(&base, args).await;
            assert!(refused, "{extra}: {text}");
            assert_eq!(text, missing_folder_message(&proj), "{extra}");
            assert_eq!(task_count(&state), before, "{extra} left a card behind");
        }

        let followup = format!("{base}/api/orchestrator/tasks/{}/spawn-followup", source.id);
        let (status, body) = post_json(followup, json!({ "prompt": "Carry on" })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"], missing_folder_message(&proj));
        assert_eq!(task_count(&state), before);

        point_project_at(&state, &proj.id, &moved);
        let (refused, text) = call_task_spawn(&base, spawn).await;
        assert!(!refused, "{text}");
        let spawned: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(spawned["started"], true, "{text}");
        assert!(std::path::Path::new(spawned["task"]["worktree_path"].as_str().unwrap()).is_dir());

        state
            .orchestrator
            .stop_active_task(spawned["task"]["id"].as_str().unwrap())
            .await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn missing_project_folder_refuses_replies_and_plan_approval_until_the_path_is_fixed() {
        let (base, state, tmp) = spawn_test_server().await;
        let (proj, moved) = create_moved_project(&state, &tmp, "gone-repo");
        let replied = create_project_thread(&state, &proj.id, "Reply thread");
        let planned = create_project_thread(&state, &proj.id, "Plan thread");
        let plan = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: planned.id.clone(),
                kind: Some("plan".into()),
                title: "Plan".into(),
                question: String::new(),
                summary: "Plan".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();

        let send = format!("{base}/api/orchestrator/tasks/{}/send", replied.id);
        let resolve = format!("{base}/api/orchestrator/decisions/{}/resolve", plan.id);
        let approval = json!({ "action": "approve", "answer": "Approved", "resume": true });

        let resume = format!("{base}/api/orchestrator/tasks/{}/resume", replied.id);
        for (url, request) in [
            (send.clone(), json!({ "content": "Carry on" })),
            (resume, json!({})),
        ] {
            let (status, body) = post_json(url, request).await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["error"], missing_folder_message(&proj));
        }
        assert!(store::list_task_messages(&state.db, &replied.id).unwrap().is_empty());
        assert!(!state.orchestrator.is_task_busy(&replied.id).await);
        let after_reply = store::get_task(&state.db, &replied.id).unwrap().unwrap();
        assert_eq!(after_reply.status, replied.status);

        let (status, body) = post_json(resolve.clone(), approval.clone()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"], missing_folder_message(&proj));
        let pending = store::get_decision(&state.db, &plan.id).unwrap().unwrap();
        assert_eq!(pending.status, "pending");
        assert_eq!(pending.outcome, None);
        assert!(store::list_task_messages(&state.db, &planned.id).unwrap().is_empty());

        point_project_at(&state, &proj.id, &moved);
        for (url, request, thread) in [
            (resolve, approval, &planned),
            (send, json!({ "content": "Carry on" }), &replied),
        ] {
            let (status, body) = post_json(url, request).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let task = store::get_task(&state.db, &thread.id).unwrap().unwrap();
            assert!(std::path::Path::new(task.worktree_path.as_deref().unwrap()).is_dir());
            state.orchestrator.stop_active_task(&thread.id).await;
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn missing_project_folder_only_stops_threads_that_would_run_from_it() {
        let (base, state, tmp) = spawn_test_server().await;

        let (in_place, _) = create_moved_project(&state, &tmp, "in-place-repo");
        state
            .db
            .update_project(
                &in_place.id,
                crate::models::UpdateProjectReq {
                    default_use_worktree: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        let thread = create_project_thread(&state, &in_place.id, "In place");
        let send = format!("{base}/api/orchestrator/tasks/{}/send", thread.id);
        let (status, body) = post_json(send, json!({ "content": "Carry on" })).await;
        assert!(!status.is_success(), "{body}");
        assert_eq!(body["error"], missing_folder_message(&in_place));
        let (refused, text) =
            call_task_spawn(&base, json!({ "title": "New", "project_id": in_place.id })).await;
        assert!(refused, "{text}");
        assert_eq!(text, missing_folder_message(&in_place));

        let saved = tmp.join("kept-repo");
        init_temp_git_repo(&saved);
        let kept = create_folder_project(&state, "kept-repo", &saved.to_string_lossy());
        let worktree = crate::workspace::git_diff::create_git_worktree(
            &saved,
            &state.db.worktrees_dir,
            &kept.name,
            Some("main"),
            Some("own worktree"),
        )
        .await
        .unwrap();
        let thread = create_project_thread(&state, &kept.id, "Has worktree");
        store::update_task(
            &state.db,
            &thread.id,
            store::UpdateOrchTaskParams {
                worktree_path: Some(Some(worktree.path.to_string_lossy().to_string())),
                ..Default::default()
            },
        )
        .unwrap();
        std::fs::rename(&saved, tmp.join("kept-repo-moved")).unwrap();
        let send = format!("{base}/api/orchestrator/tasks/{}/send", thread.id);
        let (status, body) = post_json(send, json!({ "content": "Carry on" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        state.orchestrator.stop_active_task(&thread.id).await;

        let plain = tmp.join("plain-folder");
        std::fs::create_dir_all(&plain).unwrap();
        for proj in [
            create_folder_project(&state, "no-folder", ""),
            create_folder_project(&state, "not-a-repo", &plain.to_string_lossy()),
        ] {
            let (refused, text) =
                call_task_spawn(&base, json!({ "title": "New", "project_id": proj.id })).await;
            assert!(!refused, "{}: {text}", proj.name);
            let spawned: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(spawned["started"], true, "{}: {text}", proj.name);
            state
                .orchestrator
                .stop_active_task(spawned["task"]["id"].as_str().unwrap())
                .await;
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn linear_action(id: &str, key: &str) -> super::types::OrchSuggestedAction {
        super::types::OrchSuggestedAction {
            id: id.into(),
            label: format!("Plan {key}: something"),
            description: None,
            prompt: format!("Plan {key} from https://linear.app/acme/issue/{key}."),
            kind: "plan".into(),
            work_key: None,
            project_id: None,
        }
    }

    async fn post_json(url: String, body: Value) -> (StatusCode, Value) {
        let resp = reqwest::Client::new().post(url).json(&body).send().await.unwrap();
        let status = resp.status();
        (status, resp.json().await.unwrap())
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
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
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
        assert!(super::runner::build_assignments_block(&state.db, None).unwrap().contains("ABC-983"));

        // Cancelling releases it, and reopening the old thread does not take it back.
        super::routes::cancel_task_impl(&state, &started[0].id).await.unwrap();
        let (status, body) = post_json(second_url.clone(), json!({ "action_id": first_id })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        super::runner::spawn_task_turn(state.clone(), started[0].id.clone(), "again".into())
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
                suggested_actions: Some(vec![super::types::OrchSuggestedAction {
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

        let action = |id: &str, kind: &str| super::types::OrchSuggestedAction {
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

        for (action_id, plan_mode, class, tier, runs, plans) in [
            ("push", json!(false), "run", "main", true, false),
            ("typo", json!(null), "spec", "main", false, true),
            ("plan", json!(false), "audit", "sub", false, false),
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
            assert_eq!(spawned.task_class.as_deref(), Some(class), "{action_id}");
            assert_eq!(spawned.model_tier.as_deref(), Some(tier), "{action_id}");
            let prompt = &store::list_task_messages(&state.db, &spawned.id).unwrap()[0].content;
            assert_eq!(prompt.contains("## Run This Directly"), runs, "{action_id}");
            assert_eq!(prompt.contains("Permission and approval prompts still apply"), runs);
            assert_eq!(prompt.contains("Start in Stage 1"), plans, "{action_id}");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn per_stage_model_routing_plan_approval_switches_and_persists_while_revise_keeps_stage1()
    {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Create a read-only Stage-1 Plan task on Neon High
        let task_a = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Stage-1 Plan Task A".into(),
                goal: "Design routing".into(),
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

        let dec_revise = store::create_decision(
            &state.db,
            store::CreateOrchDecisionParams {
                task_id: task_a.id.clone(),
                kind: Some("plan".into()),
                title: "Plan v1".into(),
                question: "Approve plan v1?".into(),
                summary: "Draft plan".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();

        // Revising a Plan must NEVER switch the model even if `model` is sent
        let rev_resp = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                dec_revise.id
            ))
            .json(&json!({
                "answer": "Please clarify error handling.",
                "action": "revise",
                "resume": false,
                "model": "gemini-pro-orchestrator-neon"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(rev_resp.status(), StatusCode::OK);
        let after_revise = store::get_task(&state.db, &task_a.id).unwrap().unwrap();
        assert_eq!(after_revise.model, "gemini-4-neon-high");

        // Approving a Plan WITHOUT opting in keeps the Stage-1 model by default
        let dec_default = store::create_decision(
            &state.db,
            store::CreateOrchDecisionParams {
                task_id: task_a.id.clone(),
                kind: Some("plan".into()),
                title: "Plan v2".into(),
                question: "Approve plan v2?".into(),
                summary: "Revised plan".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();
        let default_resp = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                dec_default.id
            ))
            .json(&json!({
                "answer": "Approved.",
                "action": "approve",
                "resume": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(default_resp.status(), StatusCode::OK);
        let after_default_approve = store::get_task(&state.db, &task_a.id).unwrap().unwrap();
        assert_eq!(after_default_approve.model, "gemini-4-neon-high");

        // 2. Opting into Orchestrator (Neon) on Plan approval switches & persists across follow-up turns
        let task_b = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Stage-1 Plan Task B".into(),
                goal: "Implement feature".into(),
                project_id: None,
                branch: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: None,
                agent_id: "claude".into(),
                model: "claude-opus-5-5-high".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let dec_optin = store::create_decision(
            &state.db,
            store::CreateOrchDecisionParams {
                task_id: task_b.id.clone(),
                kind: Some("plan".into()),
                title: "Plan B".into(),
                question: "Approve Plan B?".into(),
                summary: "Ready for build".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();

        let mut bus_rx = state.orchestrator.subscribe();
        let optin_resp = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/resolve",
                dec_optin.id
            ))
            .json(&json!({
                "answer": "Approved — use Orchestrator (Neon).",
                "action": "approve",
                "resume": false,
                "model": "gemini-pro-orchestrator-neon"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(optin_resp.status(), StatusCode::OK);

        let after_optin = store::get_task(&state.db, &task_b.id).unwrap().unwrap();
        assert_eq!(after_optin.model, "gemini-pro-orchestrator-neon");
        assert_eq!(after_optin.agent_id, "agy");

        // Confirm TaskUpdated event carried the switched model
        let mut saw_model_update = false;
        while let Ok(ev) = bus_rx.try_recv() {
            if let super::types::OrchEvent::TaskUpdated { task } = ev {
                if task.id == task_b.id && task.model == "gemini-pro-orchestrator-neon" {
                    saw_model_update = true;
                }
            }
        }
        assert!(saw_model_update, "expected TaskUpdated with switched model");

        // Follow-up turn on the same thread keeps the persisted Orchestrator (Neon) model
        let send_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/send", task_b.id))
            .json(&json!({ "content": "Also add edge-case handling." }))
            .send()
            .await
            .unwrap();
        assert_eq!(send_resp.status(), StatusCode::OK);
        let after_followup: OrchTask = send_resp.json().await.unwrap();
        assert_eq!(after_followup.model, "gemini-pro-orchestrator-neon");
        assert_eq!(after_followup.agent_id, "agy");

        state.orchestrator.stop_active_task(&task_b.id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn smart_followup_routing_uses_sub_model_for_research_and_main_model_for_plan() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        state
            .db
            .patch_settings(crate::models::PatchSettingsReq {
                orchestration_main_agent: Some("agy".into()),
                orchestration_main_model: Some("gemini-4-neon-high".into()),
                orchestration_sub_agent: Some("agy".into()),
                orchestration_sub_model: Some("gemini-4-helium-xhigh".into()),
                ..Default::default()
            })
            .unwrap();

        // Source audit thread ran on the Sub-agent model (Helium XHigh)
        let audit_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Audit: Routing Gap".into(),
                goal: "Inspect routing".into(),
                project_id: None,
                branch: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: None,
                agent_id: "agy".into(),
                model: "gemini-4-helium-xhigh".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &audit_task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                suggested_actions: Some(vec![
                    super::types::OrchSuggestedAction {
                        id: "act_plan".into(),
                        label: "Plan routing implementation".into(),
                        description: None,
                        prompt: "Design and implement routing.".into(),
                        kind: "plan".into(),
                        work_key: None,
                        project_id: None,
                    },
                    super::types::OrchSuggestedAction {
                        id: "act_research".into(),
                        label: "Scout remaining call sites".into(),
                        description: None,
                        prompt: "Audit remaining callers.".into(),
                        kind: "research".into(),
                        work_key: None,
                        project_id: None,
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();

        // 1. "plan" follow-up upgrades from sub-agent audit back to Main model (Neon High)
        let plan_resp = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/spawn-followup",
                audit_task.id
            ))
            .json(&json!({ "action_id": "act_plan" }))
            .send()
            .await
            .unwrap();
        assert_eq!(plan_resp.status(), StatusCode::OK);
        let plan_task: OrchTask = plan_resp.json().await.unwrap();
        assert_eq!(plan_task.model, "gemini-4-neon-high");
        assert_eq!(plan_task.agent_id, "agy");
        state.orchestrator.stop_active_task(&plan_task.id).await;

        // 2. "research" follow-up routes to Sub-agent model (Helium XHigh)
        let research_resp = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/spawn-followup",
                audit_task.id
            ))
            .json(&json!({ "action_id": "act_research" }))
            .send()
            .await
            .unwrap();
        assert_eq!(research_resp.status(), StatusCode::OK);
        let research_task: OrchTask = research_resp.json().await.unwrap();
        assert_eq!(research_task.model, "gemini-4-helium-xhigh");
        assert_eq!(research_task.agent_id, "agy");
        state.orchestrator.stop_active_task(&research_task.id).await;

        // 3. Explicit model_tier override works & invalid model_tier returns 400
        let tier_resp = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/spawn-followup",
                audit_task.id
            ))
            .json(&json!({
                "prompt": "Direct build",
                "model_tier": "orchestrator_neon"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(tier_resp.status(), StatusCode::OK);
        let tier_task: OrchTask = tier_resp.json().await.unwrap();
        assert_eq!(tier_task.agent_id, "claude");
        assert_eq!(tier_task.model, "sonnet-high");
        state.orchestrator.stop_active_task(&tier_task.id).await;

        let bad_tier = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/spawn-followup",
                audit_task.id
            ))
            .json(&json!({
                "prompt": "Bad tier",
                "model_tier": "bogus"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_tier.status(), StatusCode::BAD_REQUEST);

        // 4. Context block surfaces configured model tiers, dispatcher model, and live task models
        let ctx = super::bus::build_orchestrator_context_block(&state).await;
        assert!(ctx.contains("task_class"));
        assert!(ctx.contains("model_tier"));
        assert!(ctx.contains("sonnet-low"));
        assert!(ctx.contains("gemini-4-neon-high"));
        assert!(ctx.contains("gemini-4-helium-xhigh"));
        assert!(ctx.contains("sonnet-high"));
        assert!(ctx.contains("model: `gemini-4-helium-xhigh`"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn dispatcher_model_defaults_to_sonnet_low_and_syncs_live_on_settings_patch() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // Default settings use Claude 5.6 across dispatcher, main, build, and sub
        let s0 = state.db.get_settings().unwrap();
        assert_eq!(s0.orchestration_dispatcher_agent, "claude");
        assert_eq!(s0.orchestration_dispatcher_model, "sonnet-low");
        assert_eq!(s0.orchestration_sub_agent, "claude");
        assert_eq!(s0.orchestration_sub_model, "sonnet-medium");
        assert_eq!(s0.orchestration_build_agent, "claude");
        assert_eq!(s0.orchestration_build_model, "opus-orchestrator-high");
        // Direct builds skip the Opus lead; planned builds keep the Build tier when recognised later.
        assert_eq!(
            super::bus::resolve_model_for_tier(&state.db, Some("build")).unwrap(),
            ("claude".to_string(), "sonnet-high".to_string())
        );
        assert_eq!(
            super::bus::infer_model_tier_for_task(&state.db, "opus-orchestrator-high", None),
            Some("orchestrator_neon".to_string())
        );
        assert_eq!(
            super::bus::resolve_agent_for_model_switch("agy", None, "opus-orchestrator-high"),
            "claude"
        );
        assert_eq!(s0.orchestration_main_agent, "claude");
        assert_eq!(s0.orchestration_main_model, "opus-high");

        // Cross-provider switching resolves the matching agent explicitly
        assert_eq!(
            super::bus::resolve_agent_for_model_switch("claude", None, "gemini-pro-orchestrator-neon"),
            "agy"
        );
        assert_eq!(
            super::bus::resolve_agent_for_model_switch("claude", None, "gemini-4-neon-high"),
            "agy"
        );
        assert_eq!(
            super::bus::resolve_agent_for_model_switch("agy", None, "opus-medium"),
            "claude"
        );
        assert_eq!(
            super::bus::resolve_agent_for_model_switch("agy", None, "sonnet-high"),
            "claude"
        );
        assert_eq!(
            super::bus::resolve_agent_for_model_switch("agy", None, "claude-sonnet-5-6-high"),
            "claude"
        );

        // Initial orchestrator chat picks up the fast dispatcher model, not Opus High
        let r1: Value = client
            .get(format!("{base}/api/orchestrator"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let orch_id = r1["chat"]["id"].as_str().unwrap().to_string();
        assert_eq!(r1["chat"]["agent_id"], "claude");
        assert_eq!(r1["chat"]["model"], "sonnet-low");

        // Patching dispatcher settings via HTTP immediately updates the live orchestrator chat
        let patched: Value = client
            .patch(format!("{base}/api/settings"))
            .json(&json!({
                "orchestration_dispatcher_agent": "agy",
                "orchestration_dispatcher_model": "gemini-4-helium-low"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["orchestration_dispatcher_model"], "gemini-4-helium-low");

        let synced = state.db.get_chat(&orch_id).unwrap().unwrap();
        assert_eq!(synced.model, "gemini-4-helium-low");

        // Resetting the orchestrator chat also uses the configured dispatcher model
        let reset: Value = client
            .post(format!("{base}/api/orchestrator/reset"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reset["chat"]["model"], "gemini-4-helium-low");

        let _ = std::fs::remove_dir_all(&tmp);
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
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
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
                        },
                        OrchDecisionOption {
                            id: "opt2".into(),
                            label: "30 seconds".into(),
                            description: None,
                            recommended: false,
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

    #[tokio::test]
    async fn detached_merge_survives_client_disconnect_and_persists_closure() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("repo-disconnect");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let git_sync = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .expect("git should run");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git_sync(&repo_dir, &["init", "-b", "main"]);
        git_sync(&repo_dir, &["config", "user.name", "Test"]);
        git_sync(&repo_dir, &["config", "user.email", "test@example.com"]);
        std::fs::write(repo_dir.join("base.txt"), "base content\n").unwrap();
        git_sync(&repo_dir, &["add", "."]);
        git_sync(&repo_dir, &["commit", "-m", "initial"]);

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "roger".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        let wt = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("disconnect safe merge"),
        )
        .await
        .unwrap();
        std::fs::write(wt.path.join("shipped.txt"), "survived reload!\n").unwrap();
        git_sync(&wt.path, &["add", "shipped.txt"]);
        git_sync(&wt.path, &["commit", "-m", "add shipped file"]);

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Disconnect-safe merge".into(),
                goal: "Ensure merge finishes when Vite reloads renderer".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt.path.to_string_lossy().to_string()),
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
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        let mut bus_rx = state.orchestrator.subscribe();

        // Send a raw HTTP POST /merge and immediately drop the TCP socket to simulate
        // Vite forcing a full page reload mid-request.
        let addr_str = base.trim_start_matches("http://");
        {
            use tokio::io::AsyncWriteExt;
            let mut stream = tokio::net::TcpStream::connect(addr_str).await.unwrap();
            let req = format!(
                "POST /api/orchestrator/tasks/{}/merge HTTP/1.1\r\nHost: {addr_str}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                task.id
            );
            stream.write_all(req.as_bytes()).await.unwrap();
            stream.flush().await.unwrap();
            // Brief yield so the server accepts and enters the handler, then drop immediately.
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
            drop(stream);
        }

        // Detached merge task MUST complete: emit TaskMergeCompleted, land on main,
        // delete worktree & branch, and persist merged_at + acknowledged_at in SQLite.
        // Only catches a hang: the merge's many git calls take about 5s while the whole suite runs.
        let merge_ev = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                if let Ok(OrchEvent::TaskMergeCompleted { task_id, merge, .. }) =
                    bus_rx.recv().await
                {
                    if task_id == task.id {
                        break merge;
                    }
                }
            }
        })
        .await
        .expect("detached merge should complete and emit TaskMergeCompleted despite client disconnect");

        assert!(merge_ev.merged);
        assert!(merge_ev.cleaned_worktree);
        assert!(!wt.path.exists(), "worktree should be removed");
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("shipped.txt")).unwrap(),
            "survived reload!\n"
        );

        let after = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert!(after.worktree_path.is_none());
        assert!(!after.merge_in_progress);
        assert!(after.merged_at.is_some());
        assert!(after.acknowledged_at.is_some());

        // Idempotent retry on an already-merged task returns 200 OK instead of an error.
        let retry = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(retry.status(), StatusCode::OK);
        let retry_json: Value = retry.json().await.unwrap();
        assert_eq!(retry_json["merge"]["merged"], true);
        assert_eq!(retry_json["merge"]["noop"], true);

        // POST /accept persists acknowledged_at cleanly.
        let accept_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Clean accept task".into(),
                goal: "Check acknowledged_at".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &accept_task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        let acc_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/accept", accept_task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(acc_resp.status(), StatusCode::OK);
        let acc_after = store::get_task(&state.db, &accept_task.id).unwrap().unwrap();
        assert!(acc_after.acknowledged_at.is_some());

        // Sending a follow-up turn clears merged_at / acknowledged_at so the new result can be reviewed.
        let send_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/send", task.id))
            .json(&json!({ "content": "One more small tweak" }))
            .send()
            .await
            .unwrap();
        assert_eq!(send_resp.status(), StatusCode::OK);
        let resumed: OrchTask = send_resp.json().await.unwrap();
        assert!(resumed.merged_at.is_none());
        assert!(resumed.acknowledged_at.is_none());

        // prepare_dev_reload waits for active merges to finish before returning.
        assert!(state.orchestrator.try_claim_active_merge("otask_active_merge").await);
        let state_release = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            state_release
                .orchestrator
                .release_active_merge("otask_active_merge")
                .await;
        });
        let started = std::time::Instant::now();
        let prep_resp = client
            .post(format!("{base}/api/dev/prepare-reload"))
            .send()
            .await
            .unwrap();
        assert_eq!(prep_resp.status(), StatusCode::OK);
        assert!(
            started.elapsed() >= std::time::Duration::from_millis(100),
            "prepare_dev_reload should wait until active merge releases"
        );
        assert!(!state.orchestrator.has_active_merges().await);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn zombie_half_deleted_worktree_guard_and_startup_reconciliation() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("repo-zombie");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let git_sync = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .expect("git should run");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git_sync(&repo_dir, &["init", "-b", "main"]);
        git_sync(&repo_dir, &["config", "user.name", "Test"]);
        git_sync(&repo_dir, &["config", "user.email", "test@example.com"]);
        std::fs::write(repo_dir.join("keep_a.txt"), "important file A\n").unwrap();
        std::fs::write(repo_dir.join("keep_b.txt"), "important file B\n").unwrap();
        git_sync(&repo_dir, &["add", "."]);
        git_sync(&repo_dir, &["commit", "-m", "initial"]);

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "roger".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        // --- 1. Direct POST /merge guard against half-deleted zombie worktree ---
        let wt1 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("zombie merge click"),
        )
        .await
        .unwrap();
        std::fs::write(wt1.path.join("feature1.txt"), "feature 1\n").unwrap();
        git_sync(&wt1.path, &["add", "feature1.txt"]);
        git_sync(&wt1.path, &["commit", "-m", "add feature1"]);
        // Simulate git merge having already landed on main, followed by SIGKILL mid-worktree-remove.
        let merge_msg1 = format!("Merge 'Zombie Click Test' ({})", wt1.branch);
        git_sync(
            &repo_dir,
            &["merge", "--no-ff", "-m", &merge_msg1, &wt1.branch],
        );
        std::fs::remove_file(wt1.path.join("keep_a.txt")).unwrap();
        std::fs::remove_file(wt1.path.join("keep_b.txt")).unwrap();

        let task1 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Zombie Click Test".into(),
                goal: "Must never commit deleted zombie files onto main".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt1.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt1.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task1.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        let z_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(z_resp.status(), StatusCode::OK);
        let z_json: Value = z_resp.json().await.unwrap();
        assert_eq!(z_json["merge"]["merged"], true);
        assert_eq!(z_json["merge"]["auto_committed"], false);
        assert_eq!(z_json["merge"]["cleaned_worktree"], true);
        assert!(!wt1.path.exists(), "zombie worktree should be removed");
        // Critical: keep_a.txt and keep_b.txt MUST still exist untouched on main!
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("keep_a.txt")).unwrap(),
            "important file A\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("keep_b.txt")).unwrap(),
            "important file B\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("feature1.txt")).unwrap(),
            "feature 1\n"
        );
        let task1_after = store::get_task(&state.db, &task1.id).unwrap().unwrap();
        assert!(task1_after.worktree_path.is_none());
        assert!(task1_after.merged_at.is_some());
        assert!(task1_after.acknowledged_at.is_some());

        // --- 2. Startup reconciliation: pre-fix zombie, unlanded in-progress, and safety guard ---
        // 2a. Pre-fix half-deleted zombie (merge_in_progress = false, status = Completed)
        let wt2 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("prefixed zombie"),
        )
        .await
        .unwrap();
        std::fs::write(wt2.path.join("feature2.txt"), "feature 2\n").unwrap();
        git_sync(&wt2.path, &["add", "feature2.txt"]);
        git_sync(&wt2.path, &["commit", "-m", "add feature2"]);
        let merge_msg2 = format!("Merge 'Pre-fix Zombie' ({})", wt2.branch);
        git_sync(
            &repo_dir,
            &["merge", "--no-ff", "-m", &merge_msg2, &wt2.branch],
        );
        std::fs::remove_file(wt2.path.join("keep_a.txt")).unwrap();

        let task2 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Pre-fix Zombie".into(),
                goal: "Auto-cleaned on startup".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt2.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt2.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task2.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        // 2b. Interrupted merge where backend died BEFORE git merge landed
        let wt3 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("unlanded merge"),
        )
        .await
        .unwrap();
        std::fs::write(wt3.path.join("unlanded.txt"), "not merged yet\n").unwrap();

        let task3 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Unlanded Merge".into(),
                goal: "Should reset merge_in_progress cleanly".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt3.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt3.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task3.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                merge_in_progress: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

        // 2c. Already-merged worktree that has NEW untracked edits must NOT be auto-deleted
        let wt4 = crate::workspace::git_diff::create_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &proj.name,
            Some("main"),
            Some("extra edits"),
        )
        .await
        .unwrap();
        std::fs::write(wt4.path.join("feature4.txt"), "feature 4\n").unwrap();
        git_sync(&wt4.path, &["add", "feature4.txt"]);
        git_sync(&wt4.path, &["commit", "-m", "add feature4"]);
        let merge_msg4 = format!("Merge 'Extra Edits' ({})", wt4.branch);
        git_sync(
            &repo_dir,
            &["merge", "--no-ff", "-m", &merge_msg4, &wt4.branch],
        );
        std::fs::write(wt4.path.join("brand_new_untracked.txt"), "keep me\n").unwrap();

        let task4 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Extra Edits".into(),
                goal: "Must not auto-delete untracked edits".into(),
                project_id: Some(proj.id.clone()),
                branch: Some(wt4.branch.clone()),
                base_branch: Some("main".into()),
                worktree_path: Some(wt4.path.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task4.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        let reconciled_count = reconcile_interrupted_merges(state.clone()).await;
        assert_eq!(reconciled_count, 2, "expected task2 + task3 reconciled");

        // task2 was auto-cleaned & closed
        let t2 = store::get_task(&state.db, &task2.id).unwrap().unwrap();
        assert!(t2.worktree_path.is_none());
        assert!(t2.merged_at.is_some());
        assert!(t2.acknowledged_at.is_some());
        assert!(!wt2.path.exists());
        assert!(repo_dir.join("keep_a.txt").exists());

        // task3 had merge_in_progress reset, keeping worktree intact for retry
        let t3 = store::get_task(&state.db, &task3.id).unwrap().unwrap();
        assert!(!t3.merge_in_progress);
        assert!(t3.merged_at.is_none());
        assert!(t3.acknowledged_at.is_none());
        assert!(t3.worktree_path.is_some());
        assert!(wt3.path.join("unlanded.txt").exists());

        // task4 with brand-new untracked file was left untouched
        let t4 = store::get_task(&state.db, &task4.id).unwrap().unwrap();
        assert!(t4.merged_at.is_none());
        assert!(t4.worktree_path.is_some());
        assert!(wt4.path.join("brand_new_untracked.txt").exists());

        let _ = crate::workspace::git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &wt3.path,
            Some(&wt3.branch),
        )
        .await;
        let _ = crate::workspace::git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &wt4.path,
            Some(&wt4.branch),
        )
        .await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn reconcile_interrupted_and_stale_tasks_unstick_orphans_and_dismissed_ghosts() {
        let (_base, state, tmp) = spawn_test_server().await;

        let make_task = |title: &str, status: OrchTaskStatus, activity: Option<&str>| {
            let t = store::create_task(
                &state.db,
                CreateOrchTaskParams {
                    title: title.into(),
                    goal: title.into(),
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            store::update_task(
                &state.db,
                &t.id,
                store::UpdateOrchTaskParams {
                    status: Some(status),
                    current_activity: Some(activity.map(str::to_string)),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap()
        };

        // 1. Orphaned running -> paused
        let t_running = make_task("Orphan running", OrchTaskStatus::Running, Some("Editing file"));
        // 2. Orphaned needs_approval -> paused
        let t_approval = make_task("Orphan approval", OrchTaskStatus::NeedsApproval, Some("Waiting"));
        // 3. Handed-off running task (in skip_task_ids) -> untouched
        let t_handoff = make_task("Reload handoff", OrchTaskStatus::Running, Some("Reloading backend…"));
        // 4. Stale queued with dismissed decision -> cancelled
        let t_dismissed_queued = make_task("Dismissed queued ghost", OrchTaskStatus::Queued, None);
        let d_dismiss = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: t_dismissed_queued.id.clone(),
                title: "Pick style".into(),
                question: "Which style?".into(),
                summary: String::new(),
                ..Default::default()
            },
        )
        .unwrap();
        store::resolve_decision(&state.db, &d_dismiss.id, "dismissed", None).unwrap();
        // 5. Stale queued with no dismissed decision -> paused
        let t_plain_queued = make_task("Plain queued", OrchTaskStatus::Queued, None);
        // 6. needs_decision with 0 pending (latest dismissed) -> cancelled
        let t_nd_dismissed = make_task("ND dismissed", OrchTaskStatus::NeedsDecision, None);
        let d_nd = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: t_nd_dismissed.id.clone(),
                title: "Old plan".into(),
                question: "Approve?".into(),
                summary: String::new(),
                ..Default::default()
            },
        )
        .unwrap();
        store::resolve_decision(&state.db, &d_nd.id, "dismissed", None).unwrap();
        // 7. needs_decision with 0 pending (not dismissed) -> paused
        let t_nd_empty = make_task("ND empty", OrchTaskStatus::NeedsDecision, None);
        // 8. needs_decision WITH active pending decision -> untouched
        let t_nd_active = make_task("ND active", OrchTaskStatus::NeedsDecision, None);
        store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: t_nd_active.id.clone(),
                title: "Active card".into(),
                question: "Continue?".into(),
                summary: String::new(),
                ..Default::default()
            },
        )
        .unwrap();

        let mut skip = HashSet::new();
        skip.insert(t_handoff.id.clone());
        let count = reconcile_interrupted_tasks(&state, &skip).await;
        assert_eq!(count, 6);

        let r = store::get_task(&state.db, &t_running.id).unwrap().unwrap();
        assert_eq!(r.status, OrchTaskStatus::Paused);
        assert_eq!(r.current_activity.as_deref(), Some("Interrupted by backend restart"));

        let a = store::get_task(&state.db, &t_approval.id).unwrap().unwrap();
        assert_eq!(a.status, OrchTaskStatus::Paused);
        assert_eq!(
            a.current_activity.as_deref(),
            Some("Interrupted while waiting for approval")
        );

        let h = store::get_task(&state.db, &t_handoff.id).unwrap().unwrap();
        assert_eq!(h.status, OrchTaskStatus::Running);

        let dq = store::get_task(&state.db, &t_dismissed_queued.id).unwrap().unwrap();
        assert_eq!(dq.status, OrchTaskStatus::Cancelled);

        let pq = store::get_task(&state.db, &t_plain_queued.id).unwrap().unwrap();
        assert_eq!(pq.status, OrchTaskStatus::Paused);

        let ndd = store::get_task(&state.db, &t_nd_dismissed.id).unwrap().unwrap();
        assert_eq!(ndd.status, OrchTaskStatus::Cancelled);

        let nde = store::get_task(&state.db, &t_nd_empty.id).unwrap().unwrap();
        assert_eq!(nde.status, OrchTaskStatus::Paused);

        let nda = store::get_task(&state.db, &t_nd_active.id).unwrap().unwrap();
        assert_eq!(nda.status, OrchTaskStatus::NeedsDecision);

        // Now verify runtime stale watchdog respects min_stale_age and active tasks.
        let t_fresh_orphan = make_task("Fresh orphan", OrchTaskStatus::Running, Some("Just started"));
        let t_active_orphan = make_task("Active worker", OrchTaskStatus::Running, Some("Working"));
        let (_run_id, _cancel_rx) = state
            .orchestrator
            .register_active_task(&t_active_orphan.id)
            .await;
        // Backdate t_handoff updated_at by 60 seconds so it exceeds min_stale_age.
        let old_ts = (chrono::Utc::now() - chrono::Duration::seconds(60)).to_rfc3339();
        state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE orch_tasks SET updated_at = ?1 WHERE id = ?2",
                    rusqlite::params![old_ts, t_handoff.id],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();

        let watchdog_count =
            reconcile_stale_runtime_tasks(&state, std::time::Duration::from_secs(15)).await;
        assert_eq!(watchdog_count, 1);
        assert_eq!(
            store::get_task(&state.db, &t_handoff.id).unwrap().unwrap().status,
            OrchTaskStatus::Paused
        );
        assert_eq!(
            store::get_task(&state.db, &t_fresh_orphan.id)
                .unwrap()
                .unwrap()
                .status,
            OrchTaskStatus::Running
        );
        assert_eq!(
            store::get_task(&state.db, &t_active_orphan.id)
                .unwrap()
                .unwrap()
                .status,
            OrchTaskStatus::Running
        );

        state.orchestrator.stop_active_task(&t_active_orphan.id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn dismiss_decision_cancels_thread_when_last_pending_and_resume_restarts_paused() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let mut rx = state.orchestrator.subscribe();

        // Task with two pending decisions: dismissing the first must NOT cancel yet.
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Two decisions".into(),
                goal: "Test dismiss".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let d1 = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "D1".into(),
                question: "First?".into(),
                summary: String::new(),
                ..Default::default()
            },
        )
        .unwrap();
        let d2 = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "D2".into(),
                question: "Second?".into(),
                summary: String::new(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::NeedsDecision),
                ..Default::default()
            },
        )
        .unwrap();

        let r1 = client
            .post(format!("{base}/api/orchestrator/decisions/{}/dismiss", d1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(
            store::get_task(&state.db, &task.id).unwrap().unwrap().status,
            OrchTaskStatus::NeedsDecision
        );

        // Resume while pending decision remains -> 409 Conflict
        let resume_blocked = client
            .post(format!("{base}/api/orchestrator/tasks/{}/resume", task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(resume_blocked.status(), StatusCode::CONFLICT);

        // Dismissing the last pending decision cancels the task and emits TaskCancelled.
        let r2 = client
            .post(format!("{base}/api/orchestrator/decisions/{}/dismiss", d2.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        let after_d2 = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(after_d2.status, OrchTaskStatus::Cancelled);
        assert!(after_d2.current_activity.is_none());

        let saw_cancelled = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while let Ok(ev) = rx.recv().await {
                if let OrchEvent::TaskCancelled { task_id, .. } = ev {
                    if task_id == task.id {
                        return true;
                    }
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(saw_cancelled, "expected TaskCancelled event on dismiss");

        // Resume conflict while already active
        let paused = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Paused task".into(),
                goal: "Continue".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &paused.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                current_activity: Some(Some("Interrupted".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let (_rid, _crx) = state.orchestrator.register_active_task(&paused.id).await;
        let active_conflict = client
            .post(format!("{base}/api/orchestrator/tasks/{}/resume", paused.id))
            .send()
            .await
            .unwrap();
        assert_eq!(active_conflict.status(), StatusCode::CONFLICT);
        state.orchestrator.stop_active_task(&paused.id).await;

        // Resuming a genuinely paused task transitions it to Running.
        let resumed_resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/resume", paused.id))
            .send()
            .await
            .unwrap();
        assert_eq!(resumed_resp.status(), StatusCode::OK);
        let resumed: OrchTask = resumed_resp.json().await.unwrap();
        assert_eq!(resumed.status, OrchTaskStatus::Running);
        state.orchestrator.stop_active_task(&paused.id).await;

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn superseding_only_releases_turns_that_handed_back() {
        let orch = super::bus::OrchestratorCoordinator::new();
        let timeout = std::time::Duration::from_millis(50);

        let (busy_run, mut busy_cancel) = orch.register_active_task("otask_busy").await;
        orch.supersede_handed_back_turn("otask_busy", timeout).await;
        assert!(orch.is_task_busy("otask_busy").await);
        assert!(orch.is_current_run("otask_busy", &busy_run).await);
        assert!(busy_cancel.try_recv().is_err(), "a busy turn must not be cancelled");

        // A handed-back turn that ignores cancellation still cannot hold the task forever.
        let (_stuck_run, mut stuck_cancel) = orch.register_active_task("otask_stuck").await;
        orch.mark_turn_handed_back("otask_stuck").await;
        assert!(orch.is_task_active("otask_stuck").await);
        orch.supersede_handed_back_turn("otask_stuck", timeout).await;
        assert!(stuck_cancel.try_recv().is_ok());
        assert!(orch.try_register_active_task("otask_stuck").await.is_some());
        assert!(orch.is_task_busy("otask_stuck").await);
    }

    #[tokio::test]
    async fn resolve_turn_join_error_and_task_run_guard_mark_panicked_worker_failed() {
        // 1. Panicked turn JoinHandle produces an error message instead of None.
        let panic_join = tokio::spawn(async {
            panic!("boom in acp turn");
            #[allow(unreachable_code)]
            Ok::<(), String>(())
        })
        .await;
        let err = super::runner::resolve_turn_join_error(panic_join, None);
        assert_eq!(err.as_deref(), Some("Worker turn panicked unexpectedly"));

        // Existing stream error is preserved.
        let preserved = super::runner::resolve_turn_join_error(
            Ok(Err("secondary".into())),
            Some("primary".into()),
        );
        assert_eq!(preserved.as_deref(), Some("primary"));

        // 2. TaskRunGuard cleans up active_tasks and marks SQLite row Failed on outer panic.
        let (_base, state, tmp) = spawn_test_server().await;
        let mut rx = state.orchestrator.subscribe();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Panic worker".into(),
                goal: "Test guard".into(),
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
        let (run_id, _cancel_rx) = state.orchestrator.register_active_task(&task.id).await;
        let guard_state = state.clone();
        let guard_task_id = task.id.clone();
        let jh = tokio::spawn(async move {
            let _guard = super::runner::TaskRunGuard {
                state: guard_state,
                task_id: guard_task_id,
                run_id,
                disarmed: false,
            };
            panic!("outer worker panic");
        });
        assert!(jh.await.is_err());

        let saw_failed = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while let Ok(ev) = rx.recv().await {
                if let OrchEvent::TaskFailed { task_id, error, .. } = ev {
                    if task_id == task.id {
                        assert_eq!(error, "Worker task terminated unexpectedly");
                        return true;
                    }
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(saw_failed, "expected TaskFailed event from TaskRunGuard");
        assert!(!state.orchestrator.is_task_active(&task.id).await);
        let after = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(after.status, OrchTaskStatus::Failed);
        assert_eq!(after.error.as_deref(), Some("Worker task terminated unexpectedly"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn task_stop_mcp_pauses_orphaned_running_task() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Orphaned stop".into(),
                goal: "Stop me".into(),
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
                current_activity: Some(Some("Stale activity".into())),
                ..Default::default()
            },
        )
        .unwrap();

        let resp: Value = client
            .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "task_stop",
                    "arguments": { "task_id": task.id }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["stopped"], false);
        assert_eq!(parsed["task"]["status"], "paused");
        assert_eq!(parsed["task"]["current_activity"], "Stopped");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn stop_route_interrupts_live_turn_and_leaves_task_paused() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Live stop".into(),
                goal: "Stop me".into(),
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
        let (_run_id, mut cancel_rx) = state.orchestrator.register_active_task(&task.id).await;

        let resp = client
            .post(format!("{base}/api/orchestrator/tasks/{}/stop", task.id))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let stopped: Value = resp.json().await.unwrap();
        assert_eq!(stopped["status"], "paused");
        assert_eq!(stopped["current_activity"], "Stopped");
        assert!(cancel_rx.try_recv().is_ok());
        assert!(!state.orchestrator.is_task_active(&task.id).await);

        let missing = client
            .post(format!("{base}/api/orchestrator/tasks/nope/stop"))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 404);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn merge_syncs_and_pushes_to_origin_handles_divergence_and_retry() {
        use std::os::unix::fs::PermissionsExt;

        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let git_sync = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .expect("git should run");
            assert!(
                out.status.success(),
                "git {:?} in {} failed: {}",
                args,
                dir.display(),
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        let init_bare_and_clone = |name: &str| {
            let bare_dir = tmp.join(format!("{name}-origin.git"));
            let repo_dir = tmp.join(format!("{name}-repo"));
            let other_dir = tmp.join(format!("{name}-other"));
            std::fs::create_dir_all(&bare_dir).unwrap();
            std::fs::create_dir_all(&repo_dir).unwrap();
            git_sync(&bare_dir, &["init", "--bare", "-b", "main"]);
            git_sync(&repo_dir, &["init", "-b", "main"]);
            git_sync(&repo_dir, &["config", "user.name", "Test"]);
            git_sync(&repo_dir, &["config", "user.email", "test@example.com"]);
            git_sync(
                &repo_dir,
                &["remote", "add", "origin", &bare_dir.to_string_lossy()],
            );
            std::fs::write(repo_dir.join("base.txt"), "initial\n").unwrap();
            git_sync(&repo_dir, &["add", "."]);
            git_sync(&repo_dir, &["commit", "-m", "initial"]);
            git_sync(&repo_dir, &["push", "-u", "origin", "main"]);

            git_sync(
                &tmp,
                &[
                    "clone",
                    &bare_dir.to_string_lossy(),
                    &other_dir.to_string_lossy(),
                ],
            );
            git_sync(&other_dir, &["config", "user.name", "Other"]);
            git_sync(&other_dir, &["config", "user.email", "other@example.com"]);
            (bare_dir, repo_dir, other_dir)
        };

        let create_completed_wt_task =
            |state: &AppState,
             proj: &crate::models::Project,
             repo_dir: &std::path::Path,
             title: &str,
             filename: &str,
             content: &str| {
                let state = state.clone();
                let proj_id = proj.id.clone();
                let proj_name = proj.name.clone();
                let repo_dir = repo_dir.to_path_buf();
                let title = title.to_string();
                let filename = filename.to_string();
                let content = content.to_string();
                async move {
                    let wt = crate::workspace::git_diff::create_git_worktree(
                        &repo_dir,
                        &state.db.worktrees_dir,
                        &proj_name,
                        Some("main"),
                        Some(&title),
                    )
                    .await
                    .unwrap();
                    std::fs::write(wt.path.join(&filename), &content).unwrap();
                    let add_out = std::process::Command::new("git")
                        .args(["add", &filename])
                        .current_dir(&wt.path)
                        .output()
                        .unwrap();
                    assert!(add_out.status.success());
                    let c_out = std::process::Command::new("git")
                        .args(["commit", "-m", &title])
                        .current_dir(&wt.path)
                        .output()
                        .unwrap();
                    assert!(c_out.status.success());
                    let task = store::create_task(
                        &state.db,
                        CreateOrchTaskParams {
                            title,
                            goal: "sync origin test".into(),
                            project_id: Some(proj_id),
                            branch: Some(wt.branch),
                            base_branch: Some("main".into()),
                            worktree_path: Some(wt.path.to_string_lossy().to_string()),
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
                            status: Some(OrchTaskStatus::Completed),
                            ..Default::default()
                        },
                    )
                    .unwrap()
                    .unwrap()
                }
            };

        // 1. Happy path: merge updates both local main and origin/main.
        let (bare1, repo1, other1) = init_bare_and_clone("happy");
        let proj1 = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "happy-repo".into(),
                description: String::new(),
                path: Some(repo1.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        assert!(proj1.auto_push_on_merge);
        let t1 =
            create_completed_wt_task(&state, &proj1, &repo1, "Happy feature", "happy.txt", "ok\n")
                .await;
        let r1 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t1.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        let j1: Value = r1.json().await.unwrap();
        assert_eq!(j1["merge"]["pushed_to_origin"], true);
        assert_eq!(j1["merge"]["remote_name"], "origin");
        assert!(j1["merge"]["push_error"].is_null());
        assert_eq!(
            git_sync(&repo1, &["rev-parse", "main"]),
            git_sync(&bare1, &["rev-parse", "main"])
        );
        let t1_after = store::get_task(&state.db, &t1.id).unwrap().unwrap();
        assert!(t1_after.merged_at.is_some());
        assert!(t1_after.acknowledged_at.is_some());
        assert!(t1_after.merge_push_error.is_none());

        // 2. Remote ahead before merge: fast-forwards local main cleanly, merges, and pushes.
        git_sync(&other1, &["pull", "--ff-only", "origin", "main"]);
        std::fs::write(other1.join("remote_ahead.txt"), "from origin\n").unwrap();
        git_sync(&other1, &["add", "remote_ahead.txt"]);
        git_sync(&other1, &["commit", "-m", "remote ahead commit"]);
        git_sync(&other1, &["push", "origin", "main"]);

        let t2 =
            create_completed_wt_task(&state, &proj1, &repo1, "After remote", "after.txt", "yay\n")
                .await;
        let r2 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t2.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        let j2: Value = r2.json().await.unwrap();
        assert_eq!(j2["merge"]["synced_from_origin"], true);
        assert_eq!(j2["merge"]["pushed_to_origin"], true);
        assert!(repo1.join("remote_ahead.txt").exists());
        assert!(repo1.join("after.txt").exists());
        assert_eq!(
            git_sync(&repo1, &["rev-parse", "main"]),
            git_sync(&bare1, &["rev-parse", "main"])
        );

        // 3. Diverged remote before merge: pauses with remote_diverged blocker and never force-pushes.
        let (bare3, repo3, other3) = init_bare_and_clone("diverged");
        let proj3 = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "diverged-repo".into(),
                description: String::new(),
                path: Some(repo3.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let t3 = create_completed_wt_task(
            &state,
            &proj3,
            &repo3,
            "Diverged task",
            "div_wt.txt",
            "wt\n",
        )
        .await;
        std::fs::write(repo3.join("local_only.txt"), "local\n").unwrap();
        git_sync(&repo3, &["add", "local_only.txt"]);
        git_sync(&repo3, &["commit", "-m", "local divergence"]);

        std::fs::write(other3.join("remote_only.txt"), "remote\n").unwrap();
        git_sync(&other3, &["add", "remote_only.txt"]);
        git_sync(&other3, &["commit", "-m", "remote divergence"]);
        git_sync(&other3, &["push", "origin", "main"]);
        let origin_before = git_sync(&bare3, &["rev-parse", "main"]);

        // Switch primary checkout to a side branch first to confirm it is restored on pause.
        git_sync(&repo3, &["checkout", "-b", "side-branch"]);
        let r3 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t3.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::CONFLICT);
        let j3: Value = r3.json().await.unwrap();
        assert_eq!(j3["blocker"]["code"], "remote_diverged");
        assert_eq!(git_sync(&bare3, &["rev-parse", "main"]), origin_before);
        assert_eq!(git_sync(&repo3, &["branch", "--show-current"]), "side-branch");
        let t3_after = store::get_task(&state.db, &t3.id).unwrap().unwrap();
        assert!(t3_after.worktree_path.is_some());

        // 4. Push failure via pre-receive hook -> keeps card open with merge_push_error,
        //    then Retry push succeeds cleanly; also verify POST /accept dismisses a push warning.
        let (bare4, repo4, _other4) = init_bare_and_clone("hook");
        let hook_path = bare4.join("hooks").join("pre-receive");
        std::fs::write(&hook_path, "#!/bin/sh\necho \"branch protected\" >&2\nexit 1\n").unwrap();
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();

        let proj4 = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "hook-repo".into(),
                description: String::new(),
                path: Some(repo4.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let t4 = create_completed_wt_task(
            &state,
            &proj4,
            &repo4,
            "Hook blocked",
            "hooked.txt",
            "local ok\n",
        )
        .await;
        let r4 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t4.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r4.status(), StatusCode::OK);
        let j4: Value = r4.json().await.unwrap();
        assert_eq!(j4["merge"]["merged"], true);
        assert_eq!(j4["merge"]["pushed_to_origin"], false);
        assert!(j4["merge"]["push_error"]
            .as_str()
            .unwrap_or("")
            .contains("branch protected"));
        assert!(repo4.join("hooked.txt").exists());
        assert_ne!(
            git_sync(&repo4, &["rev-parse", "main"]),
            git_sync(&bare4, &["rev-parse", "main"])
        );
        let t4_failed = store::get_task(&state.db, &t4.id).unwrap().unwrap();
        assert!(t4_failed.merged_at.is_some());
        assert!(t4_failed.acknowledged_at.is_none());
        assert!(t4_failed
            .merge_push_error
            .as_deref()
            .unwrap_or("")
            .contains("branch protected"));

        // Remove hook and retry push -> pushes cleanly, clears error, sets acknowledged_at.
        std::fs::remove_file(&hook_path).unwrap();
        let r4_retry = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t4.id))
            .json(&json!({ "strategy": "retry_push" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r4_retry.status(), StatusCode::OK);
        let j4_retry: Value = r4_retry.json().await.unwrap();
        assert_eq!(j4_retry["merge"]["pushed_to_origin"], true);
        assert!(j4_retry["merge"]["push_error"].is_null());
        assert_eq!(
            git_sync(&repo4, &["rev-parse", "main"]),
            git_sync(&bare4, &["rev-parse", "main"])
        );
        let t4_done = store::get_task(&state.db, &t4.id).unwrap().unwrap();
        assert!(t4_done.merge_push_error.is_none());
        assert!(t4_done.acknowledged_at.is_some());

        // Dismiss via POST /accept clears merge_push_error and sets acknowledged_at.
        let t4_dismiss = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Dismiss push warning".into(),
                goal: "Check dismiss".into(),
                project_id: Some(proj4.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &t4_dismiss.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                merged_at: Some(Some(store::now_rfc3339())),
                merge_push_error: Some(Some("previous push failed".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let r_acc = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/accept",
                t4_dismiss.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_acc.status(), StatusCode::OK);
        let t4_dismissed = store::get_task(&state.db, &t4_dismiss.id).unwrap().unwrap();
        assert!(t4_dismissed.merge_push_error.is_none());
        assert!(t4_dismissed.acknowledged_at.is_some());

        // 5. Local-only repo (no origin) and auto_push_on_merge=false both skip push cleanly.
        let local_repo = tmp.join("local-only-repo");
        std::fs::create_dir_all(&local_repo).unwrap();
        git_sync(&local_repo, &["init", "-b", "main"]);
        git_sync(&local_repo, &["config", "user.name", "Test"]);
        git_sync(&local_repo, &["config", "user.email", "test@example.com"]);
        std::fs::write(local_repo.join("base.txt"), "local\n").unwrap();
        git_sync(&local_repo, &["add", "."]);
        git_sync(&local_repo, &["commit", "-m", "init"]);
        let proj_local = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "local-only".into(),
                description: String::new(),
                path: Some(local_repo.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(true),
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let t5 = create_completed_wt_task(
            &state,
            &proj_local,
            &local_repo,
            "Local only change",
            "local.txt",
            "hi\n",
        )
        .await;
        let r5 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t5.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r5.status(), StatusCode::OK);
        let j5: Value = r5.json().await.unwrap();
        assert_eq!(j5["merge"]["pushed_to_origin"], false);
        assert!(j5["merge"]["push_error"].is_null());

        let (bare6, repo6, _other6) = init_bare_and_clone("optout");
        let origin6_before = git_sync(&bare6, &["rev-parse", "main"]);
        let proj_optout = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "optout-repo".into(),
                description: String::new(),
                path: Some(repo6.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let t6 = create_completed_wt_task(
            &state,
            &proj_optout,
            &repo6,
            "Opt out change",
            "optout.txt",
            "stay local\n",
        )
        .await;
        let r6 = client
            .post(format!("{base}/api/orchestrator/tasks/{}/merge", t6.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r6.status(), StatusCode::OK);
        let j6: Value = r6.json().await.unwrap();
        assert_eq!(j6["merge"]["merged"], true);
        assert_eq!(j6["merge"]["pushed_to_origin"], false);
        assert!(j6["merge"]["push_error"].is_null());
        assert_eq!(git_sync(&bare6, &["rev-parse", "main"]), origin6_before);
        assert!(repo6.join("optout.txt").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }


    #[tokio::test]
    async fn mockup_published_by_path_stays_viewable_after_its_folder_is_removed() {
        let (base, state, tmp) = spawn_test_server().await;
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(worktree.join("card.html"), "<p>the mockup</p>").unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Mock".into(),
                goal: "Draw it".into(),
                worktree_path: Some(worktree.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mockup = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "mockup".into(),
                title: "Card".into(),
                path: Some("card.html".into()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();
        std::fs::remove_dir_all(&worktree).unwrap();

        let page = reqwest::get(format!(
            "{base}/api/orchestrator/artifacts/{}/preview",
            mockup.id
        ))
        .await
        .unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        assert!(page.text().await.unwrap().contains("<p>the mockup</p>"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn image_artifact_stays_viewable_after_its_folder_is_removed() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let worktree = tmp.join("Application Support").join("wt");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(worktree.join("shot one.png"), b"png-bytes").unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "QA".into(),
                goal: "Capture it".into(),
                worktree_path: Some(worktree.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let publish = |path: String| {
            store::create_artifact(
                &state.db,
                CreateOrchArtifactParams {
                    task_id: task.id.clone(),
                    decision_id: None,
                    kind: "image".into(),
                    title: "Screenshot".into(),
                    path: Some(path),
                    content: None,
                    metadata: None,
                },
            )
            .unwrap()
        };
        let absolute = publish(worktree.join("shot one.png").to_string_lossy().to_string());
        let relative = publish("shot one.png".into());
        let uncopied = publish("late.png".into());
        std::fs::write(worktree.join("late.png"), b"png-bytes").unwrap();
        super::media_snapshot::backfill(&state.db);

        std::fs::remove_dir_all(&worktree).unwrap();

        for artifact in [&absolute, &relative, &uncopied] {
            for route in ["media", "download"] {
                let resp = client
                    .get(format!("{base}/api/orchestrator/artifacts/{}/{route}", artifact.id))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), StatusCode::OK, "{route}");
                assert_eq!(resp.bytes().await.unwrap().as_ref(), b"png-bytes");
            }
        }

        assert!(store::delete_task(&state.db, &task.id).unwrap());
        assert!(!state.db.artifact_media_dir.join(&absolute.id).exists());
    }

    fn create_file_test_task(
        state: &AppState,
        project: &std::path::Path,
        worktree: Option<&std::path::Path>,
    ) -> OrchTask {
        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "files".into(),
                description: String::new(),
                path: Some(project.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Publish files".into(),
                goal: "Show them".into(),
                project_id: Some(project.id),
                worktree_path: worktree.map(|p| p.to_string_lossy().to_string()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn publish_file(state: &AppState, task: &OrchTask, kind: &str, path: &str) -> super::types::OrchArtifact {
        store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: kind.into(),
                title: "Published file".into(),
                path: Some(path.to_string()),
                content: None,
                metadata: None,
            },
        )
        .unwrap()
    }

    async fn get_artifact_route(base: &str, id: &str, route: &str) -> (StatusCode, String) {
        let resp = reqwest::get(format!("{base}/api/orchestrator/artifacts/{id}/{route}"))
            .await
            .unwrap();
        (resp.status(), resp.text().await.unwrap())
    }

    #[tokio::test]
    async fn mockup_outside_the_thread_folder_opens() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let file = tmp.join("orbit.html");
        std::fs::write(&file, "<body>orbit mock</body>").unwrap();
        let task = create_file_test_task(&state, &repo, None);
        let mockup = publish_file(&state, &task, "mockup", &file.to_string_lossy());

        let (status, html) = get_artifact_route(&base, &mockup.id, "preview").await;
        assert_eq!(status, StatusCode::OK, "{html}");
        assert!(html.contains("orbit mock"));
    }

    #[tokio::test]
    async fn mockup_still_opens_after_its_file_is_deleted() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo = tmp.join("repo");
        let scratch = tmp.join("scratch");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&scratch).unwrap();
        let file = scratch.join("orbit.html").to_string_lossy().to_string();
        let task = create_file_test_task(&state, &repo, None);
        let uncopied = publish_file(&state, &task, "mockup", &file);
        std::fs::write(&file, "<body>orbit mock</body>").unwrap();
        let copied = publish_file(&state, &task, "mockup", &file);
        super::media_snapshot::backfill(&state.db);

        std::fs::remove_dir_all(&scratch).unwrap();

        for artifact in [&copied, &uncopied] {
            for route in ["preview", "content", "download"] {
                let (status, body) = get_artifact_route(&base, &artifact.id, route).await;
                assert_eq!(status, StatusCode::OK, "{route}: {body}");
                assert!(body.contains("orbit mock"), "{route}: {body}");
            }
        }
    }

    #[tokio::test]
    async fn missing_artifact_file_gives_a_plain_message() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let task = create_file_test_task(&state, &repo, None);
        let gone = tmp.join("<b>gone.html").to_string_lossy().to_string();
        let mockup = publish_file(&state, &task, "mockup", &gone);

        let (status, page) = get_artifact_route(&base, &mockup.id, "preview").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(page.starts_with("<!doctype html>"), "{page}");
        assert!(page.contains("This file is no longer available"));
        assert!(!page.contains("<b>gone.html"));

        let (status, body) = get_artifact_route(&base, &mockup.id, "content").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(body.contains("This file is no longer available"));
    }

    #[tokio::test]
    async fn worktree_file_keeps_its_last_version_once_the_worktree_is_gone() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo = tmp.join("repo");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(repo.join("plan.md"), "main checkout plan").unwrap();
        std::fs::write(worktree.join("plan.md"), "first draft").unwrap();
        let task = create_file_test_task(&state, &repo, Some(&worktree));
        let plan = publish_file(&state, &task, "spec", "plan.md");

        std::fs::write(worktree.join("plan.md"), "final draft").unwrap();
        super::media_snapshot::refresh(&state.db, &task.id);
        std::fs::remove_dir_all(&worktree).unwrap();
        super::media_snapshot::refresh(&state.db, &task.id);

        let (status, body) = get_artifact_route(&base, &plan.id, "content").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("final draft"), "{body}");
        assert_eq!(
            super::decision_chat::resolve_primary_plan_markdown(&state, &task, "none").as_deref(),
            Some("final draft")
        );
    }

    #[tokio::test]
    async fn sensitive_files_are_neither_opened_nor_copied() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join(".env"), "TOKEN=hunter2").unwrap();
        let outside = tmp.join("credentials.json");
        std::fs::write(&outside, "hunter2").unwrap();
        let disguised = tmp.join("mock.html");
        std::os::unix::fs::symlink(&outside, &disguised).unwrap();
        let task = create_file_test_task(&state, &repo, None);

        for path in [&outside, &disguised] {
            let art = publish_file(&state, &task, "mockup", &path.to_string_lossy());
            for route in ["preview", "content", "download"] {
                let (status, body) = get_artifact_route(&base, &art.id, route).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
                assert!(!body.contains("hunter2"));
            }
            assert!(!state.db.artifact_media_dir.join(&art.id).exists());
        }
        let in_repo = publish_file(&state, &task, "doc", ".env");
        assert!(!state.db.artifact_media_dir.join(&in_repo.id).exists());

        // The thread's file route takes any requested path, so it stays limited to the folder.
        let plain = tmp.join("notes.txt");
        std::fs::write(&plain, "outside").unwrap();
        let resp = reqwest::Client::new()
            .get(format!("{base}/api/orchestrator/tasks/{}/file", task.id))
            .query(&[("path", plain.to_string_lossy().to_string())])
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn video_artifact_streams_ranges_and_is_never_decoded_as_text() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let video = tmp.join("walkthrough.mp4");
        std::fs::write(&video, b"0123456789ABCDEFGHIJ").unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Record walkthrough".into(),
                goal: "Show it".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let artifact = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "doc".into(),
                title: "Walkthrough".into(),
                path: Some(video.to_string_lossy().to_string()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();
        let url = format!("{base}/api/orchestrator/artifacts/{}", artifact.id);

        let content: Value = client
            .get(format!("{url}/content"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(content["content"].is_null());
        assert!(content["disk_path"].as_str().is_some());

        let full = client.get(format!("{url}/media")).send().await.unwrap();
        assert_eq!(full.status(), StatusCode::OK);
        assert_eq!(full.headers().get("content-type").unwrap(), "video/mp4");
        assert_eq!(full.headers().get("accept-ranges").unwrap(), "bytes");
        assert_eq!(full.bytes().await.unwrap().len(), 20);

        let part = client
            .get(format!("{url}/media"))
            .header("Range", "bytes=4-9")
            .send()
            .await
            .unwrap();
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.headers().get("content-range").unwrap(), "bytes 4-9/20");
        assert_eq!(part.bytes().await.unwrap().as_ref(), b"456789");

        let past_end = client
            .get(format!("{url}/media"))
            .header("Range", "bytes=50-")
            .send()
            .await
            .unwrap();
        assert_eq!(past_end.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }

    #[tokio::test]
    async fn video_url_and_worktree_artifacts_survive_worktree_removal_and_stay_restricted() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let repo = tmp.join("repo");
        let worktree = tmp.join("Application Support").join("worktrees").join("10s-clip");
        let out_dir = worktree.join("films").join("duck-bar").join("out");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&out_dir).unwrap();

        let mp4_path = out_dir.join("duck-bar.mp4");
        let webm_path = out_dir.join("clip.webm");
        let mov_path = out_dir.join("clip with space.mov");
        let mp4_bytes = b"MP4-0123456789-ABCDEFGHIJ";
        let webm_bytes = b"WEBM-9876543210";
        let mov_bytes = b"MOV-XYZ123456";
        std::fs::write(&mp4_path, mp4_bytes).unwrap();
        std::fs::write(&webm_path, webm_bytes).unwrap();
        std::fs::write(&mov_path, mov_bytes).unwrap();
        std::fs::write(worktree.join("notes.txt"), b"not a video").unwrap();

        let task = create_file_test_task(&state, &repo, Some(&worktree));
        let url_mp4 = publish_file(&state, &task, "url", &mp4_path.to_string_lossy());
        let kind_webm = publish_file(&state, &task, "video", "films/duck-bar/out/clip.webm");
        let file_uri_mov = publish_file(
            &state,
            &task,
            "url",
            &format!(
                "file://{}",
                mov_path.to_string_lossy().replace(' ', "%20")
            ),
        );
        let remote_mp4 = publish_file(&state, &task, "url", "https://example.com/clip.mp4");
        let traversal = publish_file(&state, &task, "url", "../outside.mp4");
        let text_file = publish_file(&state, &task, "doc", "notes.txt");

        let dl_remote = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/download", remote_mp4.id))
            .send()
            .await
            .unwrap();
        assert_eq!(dl_remote.status(), StatusCode::OK);
        assert_eq!(dl_remote.bytes().await.unwrap().as_ref(), b"https://example.com/clip.mp4");

        let remote_media = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/media", remote_mp4.id))
            .send()
            .await
            .unwrap();
        assert_eq!(remote_media.status(), StatusCode::BAD_REQUEST);

        let traversal_media = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/media", traversal.id))
            .send()
            .await
            .unwrap();
        assert_eq!(traversal_media.status(), StatusCode::FORBIDDEN);

        let non_media = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/media", text_file.id))
            .send()
            .await
            .unwrap();
        assert_eq!(non_media.status(), StatusCode::BAD_REQUEST);

        super::media_snapshot::refresh(&state.db, &task.id);
        std::fs::remove_dir_all(&worktree).unwrap();

        for (artifact, expected_mime, expected_bytes) in [
            (&url_mp4, "video/mp4", mp4_bytes.as_slice()),
            (&kind_webm, "video/webm", webm_bytes.as_slice()),
            (&file_uri_mov, "video/quicktime", mov_bytes.as_slice()),
        ] {
            let media_url = format!("{base}/api/orchestrator/artifacts/{}/media", artifact.id);
            let full = client.get(&media_url).send().await.unwrap();
            assert_eq!(full.status(), StatusCode::OK, "{}", artifact.id);
            assert_eq!(full.headers().get("content-type").unwrap(), expected_mime);
            assert_eq!(full.headers().get("accept-ranges").unwrap(), "bytes");
            assert_eq!(full.bytes().await.unwrap().as_ref(), expected_bytes);

            let range = client
                .get(&media_url)
                .header("Range", "bytes=2-7")
                .send()
                .await
                .unwrap();
            assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(
                range.headers().get("content-range").unwrap(),
                &format!("bytes 2-7/{}", expected_bytes.len())
            );
            assert_eq!(range.bytes().await.unwrap().as_ref(), &expected_bytes[2..=7]);

            let dl = client
                .get(format!("{base}/api/orchestrator/artifacts/{}/download", artifact.id))
                .send()
                .await
                .unwrap();
            assert_eq!(dl.status(), StatusCode::OK);
            assert_eq!(dl.bytes().await.unwrap().as_ref(), expected_bytes);
        }
    }

    #[tokio::test]
    async fn shell_script_artifact_content_and_run_terminal_endpoints() {
        use base64::Engine as _;

        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let repo_dir = tmp.join("repo");
        let scratch_dir = tmp.join("external-scratch");
        std::fs::create_dir_all(&repo_dir).unwrap();
        std::fs::create_dir_all(&scratch_dir).unwrap();

        let scratch_script = scratch_dir.join("set-staging-keys.sh");
        std::fs::write(
            &scratch_script,
            "#!/usr/bin/env bash\nset -euo pipefail\necho \"CWD=$(pwd)\"\necho \"✓ Updated staging\"\n",
        )
        .unwrap();

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "monorepo".into(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Finish staging deploy".into(),
                goal: "Run keys script".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        // 1. File-backed .sh artifact stored outside repo workspace (e.g. brain/scratch/*.sh)
        let scratch_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "doc".into(),
                title: "set-staging-keys.sh".into(),
                path: Some(scratch_script.to_string_lossy().to_string()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();

        let content_resp: Value = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/content",
                scratch_art.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(content_resp["content"]
            .as_str()
            .unwrap()
            .contains("Updated staging"));
        assert!(content_resp["disk_path"].as_str().is_some());

        // Run file-backed .sh artifact -> executes in task workspace (fallback when Helium skipped in test)
        let run_resp = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/run-terminal",
                scratch_art.id
            ))
            .json(&json!({ "cols": 80, "rows": 24 }))
            .send()
            .await
            .unwrap();
        assert_eq!(run_resp.status(), StatusCode::CREATED);
        let run_json: Value = run_resp.json().await.unwrap();
        let sid = run_json["session"]["id"].as_str().unwrap().to_string();
        assert_eq!(run_json["cwd_source"], "workspace");
        assert_eq!(run_json["interpreter"], "bash");

        let mut saw_clean_exit = false;
        for _ in 0..60 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = state.terminals.get_buffer(&sid).await {
                let text = String::from_utf8_lossy(
                    &base64::engine::general_purpose::STANDARD
                        .decode(&buf.data_b64)
                        .unwrap_or_default(),
                )
                .to_string();
                if buf.status == "exited"
                    && buf.exit_code == Some(0)
                    && text.contains("Updated staging")
                    && text.contains("repo")
                {
                    saw_clean_exit = true;
                    break;
                }
            }
        }
        assert!(saw_clean_exit, "expected scratch .sh artifact to run in repo workspace and exit 0");

        // 2. Content-only .sh artifact with no file path
        let inline_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "doc".into(),
                title: "inline-helper".into(),
                path: None,
                content: Some("#!/bin/sh\necho INLINE_SCRIPT_OK\n".into()),
                metadata: None,
            },
        )
        .unwrap();

        let inline_run = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/run-terminal",
                inline_art.id
            ))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(inline_run.status(), StatusCode::CREATED);
        let inline_json: Value = inline_run.json().await.unwrap();
        let inline_sid = inline_json["session"]["id"].as_str().unwrap().to_string();
        assert_eq!(inline_json["interpreter"], "sh");

        let mut saw_inline_ok = false;
        for _ in 0..60 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(buf) = state.terminals.get_buffer(&inline_sid).await {
                let text = String::from_utf8_lossy(
                    &base64::engine::general_purpose::STANDARD
                        .decode(&buf.data_b64)
                        .unwrap_or_default(),
                )
                .to_string();
                if buf.status == "exited"
                    && buf.exit_code == Some(0)
                    && text.contains("INLINE_SCRIPT_OK")
                {
                    saw_inline_ok = true;
                    break;
                }
            }
        }
        assert!(saw_inline_ok, "expected content-only script artifact to execute and exit 0");

        // 3. Non-shell markdown artifact must be rejected with 400 Bad Request
        let md_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "spec".into(),
                title: "architecture.md".into(),
                path: None,
                content: Some("# Architecture\nNot a shell script.".into()),
                metadata: None,
            },
        )
        .unwrap();
        let bad_run = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/run-terminal",
                md_art.id
            ))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_run.status(), StatusCode::BAD_REQUEST);

        // 4. Sensitive system paths on artifacts are blocked with 403 Forbidden
        let sensitive_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "doc".into(),
                title: "passwd.sh".into(),
                path: Some("/etc/passwd".into()),
                content: None,
                metadata: None,
            },
        )
        .unwrap();
        let blocked = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/content",
                sensitive_art.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked.status(), StatusCode::FORBIDDEN);

        // 5. Helium JSON cwd response parser handles plain and fenced JSON
        assert_eq!(
            routes::parse_helium_cwd_response(r#"{"cwd": "/tmp/my-repo"}"#).as_deref(),
            Some("/tmp/my-repo")
        );
        assert_eq!(
            routes::parse_helium_cwd_response("```json\n{\"cwd\":\"/tmp/sub\"}\n```").as_deref(),
            Some("/tmp/sub")
        );
        assert_eq!(routes::parse_helium_cwd_response("not json"), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn artifact_download_returns_the_bytes_the_viewer_shows() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let png: &[u8] = b"\x89PNG\r\n\x1a\n\x00\xff";
        let image = tmp.join("shot.png");
        let video = tmp.join("demo.mp4");
        std::fs::write(&image, png).unwrap();
        std::fs::write(&video, b"\x00\x01video").unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Save artifacts".into(),
                goal: "Download".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let image_path = image.to_string_lossy().to_string();
        let video_path = video.to_string_lossy().to_string();
        let cases: Vec<(&str, Option<String>, Option<&str>, StatusCode, &[u8])> = vec![
            ("image", Some(image_path), None, StatusCode::OK, png),
            ("doc", Some(video_path), Some("A caption"), StatusCode::OK, b"\x00\x01video"),
            ("spec", Some("docs/missing.md".into()), Some("# Plan"), StatusCode::OK, b"# Plan"),
            ("image", None, Some("data:image/png;base64,aGk="), StatusCode::OK, b"hi"),
            ("url", Some("https://example.com/a".into()), None, StatusCode::OK, b"https://example.com/a"),
            ("image", None, Some("https://example.com/a.png"), StatusCode::BAD_REQUEST, b""),
            ("doc", Some("/etc/passwd".into()), None, StatusCode::FORBIDDEN, b""),
            ("diff", None, None, StatusCode::NOT_FOUND, b""),
        ];
        for (kind, path, content, status, body) in cases {
            let art = store::create_artifact(
                &state.db,
                CreateOrchArtifactParams {
                    task_id: task.id.clone(),
                    decision_id: None,
                    kind: kind.into(),
                    title: "Artifact".into(),
                    path: path.clone(),
                    content: content.map(str::to_string),
                    metadata: None,
                },
            )
            .unwrap();
            let response = client
                .get(format!("{base}/api/orchestrator/artifacts/{}/download", art.id))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{kind} {path:?}");
            if status == StatusCode::OK {
                assert_eq!(response.bytes().await.unwrap().as_ref(), body, "{kind} {path:?}");
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn routing_feedback_crud_dispatcher_injection_and_active_switch() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        state
            .db
            .patch_settings(PatchSettingsReq {
                orchestration_main_agent: Some("agy".to_string()),
                orchestration_main_model: Some("gemini-4-neon-high".to_string()),
                orchestration_sub_agent: Some("agy".to_string()),
                orchestration_sub_model: Some("gemini-4-helium-xhigh".to_string()),
                ..Default::default()
            })
            .unwrap();

        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "roger".into(),
                description: String::new(),
                path: Some(tmp.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: None,
                            auto_push_on_merge: None,
                            linear_team_keys: None,
                            linear_project_ids: None,
                            ticket_prefix: None,
                            run_commands: None,
                            default_node_id: None,
            })
            .unwrap();

        let t_paused = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Pull next Linear issue".into(),
                goal: "Pull the next highest-priority Linear issue in roger".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "agy".into(),
                model: "gemini-4-neon-high".into(),
                task_class: Some("spec".into()),
                model_tier: Some("main".into()),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &t_paused.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::NeedsDecision),
                ..Default::default()
            },
        )
        .unwrap();

        // Validation: missing target & invalid tier rejected with 400
        let bad_empty = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                t_paused.id
            ))
            .json(&json!({ "reason": "wrong" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_empty.status(), StatusCode::BAD_REQUEST);

        let bad_tier = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                t_paused.id
            ))
            .json(&json!({ "expected_tier": "ultra_mega" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_tier.status(), StatusCode::BAD_REQUEST);

        // 1. Flag with expected_tier = "sub" without switching
        let res1: Value = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                t_paused.id
            ))
            .json(&json!({
                "expected_tier": "sub",
                "reason": "Simple Linear lookup — should use fast sub tier",
                "switch_active_thread": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(res1["switched"], false);
        assert_eq!(res1["feedback"]["actual_tier"], "main");
        assert_eq!(res1["feedback"]["actual_task_class"], "spec");
        assert_eq!(res1["feedback"]["expected_tier"], "sub");
        assert_eq!(res1["feedback"]["expected_model"], "gemini-4-helium-xhigh");
        assert_eq!(res1["feedback"]["project_name"], "roger");
        let fb1_id = res1["feedback"]["id"].as_str().unwrap().to_string();
        assert!(fb1_id.starts_with("rfb_"));

        // Dispatcher context block immediately includes the correction
        let ctx_block = build_orchestrator_context_block(&state).await;
        assert!(ctx_block.contains("### User Model Routing Corrections (Prioritize These)"));
        assert!(ctx_block.contains("[project: `roger`]"));
        assert!(ctx_block.contains("Pull the next highest-priority Linear issue in roger"));
        assert!(ctx_block.contains("`model_tier: \"sub\"` (`gemini-4-helium-xhigh`)"));
        assert!(ctx_block.contains("`model_tier: \"chat\"` (`gemini-4-helium-high`)"));
        assert!(ctx_block.contains("Simple Linear lookup — should use fast sub tier"));

        // 2. Flag paused thread with explicit specific model override + switch_active_thread = true
        let res2: Value = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                t_paused.id
            ))
            .json(&json!({
                "expected_model": "gemini-4-carbon-high",
                "reason": "Needs deepest debugging model",
                "switch_active_thread": true
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(res2["switched"], true);
        assert_eq!(res2["task"]["model"], "gemini-4-carbon-high");
        assert_eq!(res2["task"]["agent_id"], "agy");
        let refreshed_paused = store::get_task(&state.db, &t_paused.id).unwrap().unwrap();
        assert_eq!(refreshed_paused.model, "gemini-4-carbon-high");

        // 3. Flag a completed thread with switch_active_thread = true -> feedback saved, thread untouched
        let t_done = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Completed check".into(),
                goal: "Check CI status".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "agy".into(),
                model: "gemini-4-neon-high".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &t_done.id,
            store::UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        let res3: Value = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                t_done.id
            ))
            .json(&json!({
                "expected_tier": "sub",
                "reason": "CI check is fast query",
                "switch_active_thread": true
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(res3["switched"], false);
        assert_eq!(res3["feedback"]["actual_tier"], "main");
        assert_eq!(
            store::get_task(&state.db, &t_done.id)
                .unwrap()
                .unwrap()
                .model,
            "gemini-4-neon-high"
        );

        // 4. Deleting the thread preserves its routing feedback
        let del_task = client
            .delete(format!("{base}/api/orchestrator/tasks/{}", t_paused.id))
            .send()
            .await
            .unwrap();
        assert_eq!(del_task.status(), StatusCode::OK);
        let listed: Value = client
            .get(format!("{base}/api/orchestrator/routing-feedback"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed["items"].as_array().unwrap().len(), 3);

        // 5. Delete a single entry
        let del_one = client
            .delete(format!("{base}/api/orchestrator/routing-feedback/{fb1_id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(del_one.status(), StatusCode::OK);
        let listed_after_one: Value = client
            .get(format!("{base}/api/orchestrator/routing-feedback"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed_after_one["items"].as_array().unwrap().len(), 2);

        // 6. Clear all entries removes section from dispatcher context
        let cleared: Value = client
            .delete(format!("{base}/api/orchestrator/routing-feedback"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cleared["cleared"], true);
        assert_eq!(cleared["deleted"], 2);

        let ctx_after_clear = build_orchestrator_context_block(&state).await;
        assert!(!ctx_after_clear.contains("### User Model Routing Corrections"));

        // 7. Dispatcher context caps injected entries at 15 most recent
        for i in 0..20 {
            store::create_routing_feedback(
                &state.db,
                store::CreateOrchRoutingFeedbackParams {
                    task_id: None,
                    task_title: format!("Sample {i}"),
                    prompt_snippet: format!("Prompt example #{i:02}"),
                    project_id: None,
                    project_name: None,
                    actual_agent_id: "agy".into(),
                    actual_model: "gemini-4-neon-high".into(),
                    actual_tier: Some("main".into()),
                    actual_task_class: None,
                    expected_agent_id: Some("agy".into()),
                    expected_model: Some("gemini-4-helium-xhigh".into()),
                    expected_tier: Some("sub".into()),
                    reason: String::new(),
                },
            )
            .unwrap();
        }
        let ctx_capped = build_orchestrator_context_block(&state).await;
        assert!(ctx_capped.contains("Prompt example #19"));
        assert!(ctx_capped.contains("Prompt example #05"));
        assert!(!ctx_capped.contains("Prompt example #00"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn decision_chat_session_id_and_context_block() {
        let root_sid = decision_chat::decision_chat_session_id("odec_abc", "");
        assert_eq!(root_sid, "dchat_odec_abc__root");
        let q1_sid = decision_chat::decision_chat_session_id("odec_abc", "auth_scope");
        assert_eq!(q1_sid, "dchat_odec_abc__auth_scope");

        let colon = decision_chat::decision_chat_session_id("odec_abc", "sec:one");
        let under = decision_chat::decision_chat_session_id("odec_abc", "sec_one");
        assert_ne!(colon, under);
        assert!(colon.starts_with("dchat_odec_abc__"));

        let task = OrchTask {
            ticket_number: 1,
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            id: "otask_1".into(),
            title: "AWS Alerts".into(),
            goal: "Add lightweight tripwires".into(),
            status: OrchTaskStatus::NeedsDecision,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            task_class: None,
            model_tier: None,
            work_key: None,
            latest_summary: "Found existing SNS topic.".into(),
            current_activity: None,
            queue_reason: None,
            compute_paused_at: None,
            error: None,
            suggested_actions: vec![],
            run_targets: vec![],
            merge_queued: false,
            merge_queued_strategy: None,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            merge_push_error: None,
            auto_resumed_at: None,
            auto_resume_count: 0,
            merge_blocker: None,
            conflict_resolution: None,
            work_stage: "building".into(),
            parent_task_id: None,
            source_task_ids: vec![],
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: vec![],
            autonomy_mode: AutonomyMode::Off,
            loop_config: None,
            loop_state: None,
            created_at: String::new(),
            updated_at: String::new(),
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
        };
        let decision = OrchDecision {
            id: "odec_1".into(),
            task_id: task.id.clone(),
            kind: "plan".into(),
            title: "Alerts Plan".into(),
            question: "Review open questions.".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![OrchDecisionQuestion {
                id: "q_alarms".into(),
                prompt: "Should we add 4 AWS alarms?".into(),
                section_heading: Some("Open questions".into()),
                options: vec![
                    OrchDecisionOption {
                        id: "keep".into(),
                        label: "Keep alarms".into(),
                        description: Some("Attach to existing topic.".into()),
                        recommended: true,
                    },
                    OrchDecisionOption {
                        id: "skip".into(),
                        label: "Skip alarms".into(),
                        description: None,
                        recommended: false,
                    },
                ],
                allow_custom: true,
            }],
            status: "pending".into(),
            answer: None,
            created_at: String::new(),
            resolved_at: None,
            outcome: None,
        };

        let ctx = decision_chat::build_decision_chat_context_block(
            &task,
            &decision,
            "q_alarms",
            Some("keep"),
            Some("Skip the 14d warning"),
            Some("Open questions"),
            Some("Details about SNS topic wiring."),
            Some("# Plan\n\n## Open questions\nAlarm thresholds."),
        );
        assert!(ctx.contains("STRICTLY read-only"));
        assert!(ctx.contains("Should we add 4 AWS alarms?"));
        assert!(ctx.contains("`keep`: Keep alarms (Recommended)"));
        assert!(ctx.contains("Current user selection: Keep alarms (`keep`)"));
        assert!(ctx.contains("Current user note/draft: Skip the 14d warning"));
        assert!(ctx.contains("Details about SNS topic wiring."));
        assert!(ctx.contains("<decision-outcome>"));
        assert!(ctx.contains("Alarm thresholds."));
    }

    #[tokio::test]
    async fn decision_chat_routes_persistence_validation_and_cascade() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Chat decision test".into(),
                goal: "Verify inline decision chat routes".into(),
                agent_id: "agy".into(),
                model: "gemini-4-neon-high".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let decision = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan card".into(),
                question: "Pick options".into(),
                summary: String::new(),
                options: vec![],
                questions: vec![
                    OrchDecisionQuestion {
                        id: "q1".into(),
                        prompt: "First question?".into(),
                        section_heading: None,
                        options: vec![],
                        allow_custom: true,
                    },
                    OrchDecisionQuestion {
                        id: "q2".into(),
                        prompt: "Second question?".into(),
                        section_heading: None,
                        options: vec![],
                        allow_custom: true,
                    },
                ],
            },
        )
        .unwrap();

        // 404 on unknown decision
        let r_missing = client
            .get(format!("{base}/api/orchestrator/decisions/odec_missing/chat"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_missing.status(), StatusCode::NOT_FOUND);

        // POST validation: missing decision, empty prompt, unknown question_id
        let r_post_missing = client
            .post(format!("{base}/api/orchestrator/decisions/odec_missing/chat"))
            .json(&json!({ "content": "hi" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_post_missing.status(), StatusCode::NOT_FOUND);

        let r_empty = client
            .post(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
            .json(&json!({ "question_id": "q1", "content": "   " }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_empty.status(), StatusCode::BAD_REQUEST);

        let r_bad_q = client
            .post(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
            .json(&json!({ "question_id": "does_not_exist", "content": "hello" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_bad_q.status(), StatusCode::BAD_REQUEST);

        // Seed messages in two question scopes + a synthetic acp_sessions row
        store::add_decision_chat_message(
            &state.db,
            &decision.id,
            "q1",
            "user",
            "Question for q1",
            vec![],
            vec![],
            vec![],
        )
        .unwrap();
        store::add_decision_chat_message(
            &state.db,
            &decision.id,
            "q1",
            "assistant",
            "Answer for q1",
            vec![],
            vec![],
            vec![],
        )
        .unwrap();
        store::add_decision_chat_message(
            &state.db,
            &decision.id,
            "q2",
            "user",
            "Question for q2",
            vec![],
            vec![],
            vec![],
        )
        .unwrap();

        let sid_q1 = decision_chat::decision_chat_session_id(&decision.id, "q1");
        state
            .db
            .upsert_acp_session(&crate::db::PersistedAcpSession {
                chat_id: sid_q1.clone(),
                agent_id: "agy".into(),
                cwd: tmp.to_string_lossy().to_string(),
                session_id: "sess-1".into(),
                sent_message_ids: vec![],
                model: "gemini-4-neon-high".into(),
                last_context_size: None,
            })
            .unwrap();

        // GET unfiltered returns all scopes; filtered returns only requested scope
        let all_res: Value = client
            .get(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(all_res["messages"].as_array().unwrap().len(), 3);

        let q1_res: Value = client
            .get(format!(
                "{base}/api/orchestrator/decisions/{}/chat?question_id=q1",
                decision.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(q1_res["messages"].as_array().unwrap().len(), 2);

        // DELETE scoped clears only q1 and evicts its ACP session
        let del_q1: Value = client
            .delete(format!(
                "{base}/api/orchestrator/decisions/{}/chat?question_id=q1",
                decision.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(del_q1["cleared"], true);
        assert_eq!(del_q1["deleted"], 2);
        assert!(state
            .db
            .get_acp_session(&sid_q1, "agy", &tmp.to_string_lossy())
            .unwrap()
            .is_none());

        let rem = store::list_decision_chat_messages(&state.db, &decision.id, None).unwrap();
        assert_eq!(rem.len(), 1);
        assert_eq!(rem[0].question_id, "q2");

        // Resolved decision rejects POST chat with 409 Conflict
        store::resolve_decision(&state.db, &decision.id, "resolved", Some("Done")).unwrap();
        let r_resolved = client
            .post(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
            .json(&json!({ "question_id": "q2", "content": "One more thing" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_resolved.status(), StatusCode::CONFLICT);

        // Deleting task cascades decision chat messages and dchat_ acp_sessions
        let sid_q2 = decision_chat::decision_chat_session_id(&decision.id, "q2");
        state
            .db
            .upsert_acp_session(&crate::db::PersistedAcpSession {
                chat_id: sid_q2.clone(),
                agent_id: "agy".into(),
                cwd: tmp.to_string_lossy().to_string(),
                session_id: "sess-2".into(),
                sent_message_ids: vec![],
                model: "gemini-4-neon-high".into(),
                last_context_size: None,
            })
            .unwrap();
        assert!(store::delete_task(&state.db, &task.id).unwrap());
        assert!(store::list_decision_chat_messages(&state.db, &decision.id, None)
            .unwrap()
            .is_empty());
        assert!(state
            .db
            .get_acp_session(&sid_q2, "agy", &tmp.to_string_lossy())
            .unwrap()
            .is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn quote(label: &str, text: &str) -> OrchPlanReplyQuote {
        OrchPlanReplyQuote {
            label: label.into(),
            text: text.into(),
            section_heading: Some("Scope".into()),
        }
    }

    fn joined(pieces: &[plan_replies::NotePiece]) -> String {
        pieces.iter().map(|p| p.text.as_str()).collect()
    }

    #[test]
    fn plan_note_pieces_reproduce_the_content() {
        let quotes = [
            quote("“Cache it”", "Cache it"),
            quote("“Cache”", "Cache"),
            quote("“Cache it”", "Cache it"),
            quote("“Missing”", "Missing"),
        ];
        let content =
            "\n  Why “Cache it”? Seems odd. “Cache” é.g. here!\n\nAlso “Cache it” again, e.g. v1.2  ";
        let pieces = plan_replies::split_note_pieces(content, &quotes);
        assert_eq!(joined(&pieces), content);
        assert_eq!(
            pieces.iter().filter_map(|p| p.quote).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(pieces.iter().all(|p| !p.text.trim().is_empty()));
    }

    #[test]
    fn plan_note_grouping_loses_no_text() {
        let quotes = [quote("“A”", "Alpha"), quote("“B”", "Beta")];
        let content =
            "“A” should be bigger. Ok. “B” is wrong. Please also add logging here. Thanks.";
        let pieces = plan_replies::split_note_pieces(content, &quotes);
        assert_eq!(pieces.len(), 7);

        // Unknown and repeated indexes are ignored, an empty group is dropped, and pieces 2,
        // 3, 4, 5 and 6 are left out by the agent.
        let raw = r#"```json
{"replies":[{"title":"Size","pieces":[0,1,99,-1]},{"title":"Empty","pieces":[1,42]}]}
```"#;
        let groups = plan_replies::parse_sorted_groups(raw, &pieces).unwrap();
        let mut covered: Vec<usize> = groups.iter().flat_map(|g| g.pieces.clone()).collect();
        covered.sort_unstable();
        assert_eq!(covered, (0..pieces.len()).collect::<Vec<_>>());
        let drafts = plan_replies::draft_replies(&pieces, &quotes, groups);
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].title, "Size");
        assert_eq!(drafts[0].quotes, vec![quotes[0].clone()]);
        assert_eq!(drafts[1].quotes, vec![quotes[1].clone()]);
        assert!(drafts[1].content.contains("Please also add logging here."));

        // Short leftovers join their neighbour.
        let raw = r#"{"replies":[{"title":"Size","pieces":[0,1]},{"title":"Wrong","pieces":[3,4]},{"title":"Logs","pieces":[5]}]}"#;
        let groups = plan_replies::parse_sorted_groups(raw, &pieces).unwrap();
        assert_eq!(
            groups.iter().map(|g| g.pieces.clone()).collect::<Vec<_>>(),
            vec![vec![0, 1, 2], vec![3, 4], vec![5, 6]]
        );

        for unusable in ["no json", "{\"replies\":[]}", "{\"replies\":[{\"pieces\":[99]}]}"] {
            assert!(plan_replies::parse_sorted_groups(unusable, &pieces).is_none());
        }
    }

    #[test]
    fn plan_note_fallback_is_one_reply_per_quote() {
        let quotes = [
            quote("“A”", "Alpha"),
            quote("“B”", "Beta"),
            quote("“Gone”", "Gone"),
        ];
        let content = "First, “A” is too small. “B” is wrong.";
        let pieces = plan_replies::split_note_pieces(content, &quotes);
        let drafts = plan_replies::draft_replies(
            &pieces,
            &quotes,
            plan_replies::fallback_groups(&pieces),
        );
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].content, "First, “A” is too small.");
        assert_eq!(drafts[0].title, "First, is too small.");
        assert_eq!(drafts[0].quotes, vec![quotes[2].clone(), quotes[0].clone()]);
        assert_eq!(drafts[1].content, "“B” is wrong.");

        let only_quote = plan_replies::split_note_pieces("“A”", &quotes[..1]);
        let drafts = plan_replies::draft_replies(
            &only_quote,
            &quotes[..1],
            plan_replies::fallback_groups(&only_quote),
        );
        assert_eq!(drafts[0].title, "Alpha");
    }

    #[test]
    fn plan_change_blocks_are_parsed_and_stripped() {
        use plan_replies::{parse_plan_change, strip_plan_change, PlanChangeOutcome};

        let block = r#"<plan-change>{"summary":"S","edits":[{"section_heading":"H","before":"a","after":"b"}]}</plan-change>"#;
        let PlanChangeOutcome::Proposed(change) = parse_plan_change(&format!("Sure.\n{block}"))
        else {
            panic!("expected a change");
        };
        assert_eq!(change.edits[0].before, "a");
        let fenced = "<plan-change>\n```json\n{\"summary\":\"S\",\"edits\":[]}\n```\n</plan-change>";
        assert!(matches!(
            parse_plan_change(fenced),
            PlanChangeOutcome::Proposed(_)
        ));
        assert_eq!(
            parse_plan_change("Fine <plan-change>none</plan-change>"),
            PlanChangeOutcome::Withdrawn
        );
        assert_eq!(
            parse_plan_change("No block here"),
            PlanChangeOutcome::Unchanged
        );
        for unreadable in [
            "<plan-change>{broken</plan-change>",
            "<plan-change>{\"summary\":\"two\nlines\",\"edits\":[]}</plan-change>",
            "<plan-change>{\"summary\":\"S\",\"edits\":[]}",
        ] {
            assert_eq!(parse_plan_change(unreadable), PlanChangeOutcome::Unreadable);
        }
        assert!(matches!(
            parse_plan_change(&format!("{block} <plan-change>{{broken</plan-change>")),
            PlanChangeOutcome::Proposed(_)
        ));

        assert_eq!(strip_plan_change(&format!("Sure.\n{block}\n")), "Sure.");
        assert_eq!(strip_plan_change(&format!("A {block} B")), "A  B");
        assert_eq!(
            strip_plan_change(&format!("Sure.\n```json\n{block}\n```")),
            "Sure."
        );
        for end in 1..block.len() {
            assert_eq!(strip_plan_change(&format!("Sure. {}", &block[..end])), "Sure.");
        }
    }

    #[tokio::test]
    async fn plan_context_uses_the_newest_spec() {
        let (_base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        for (title, content, decision_id) in [
            ("v1", "Old plan", Some(decision.id.clone())),
            ("v2", "Revised plan", Some(decision.id.clone())),
            ("other", "Unrelated later spec", None),
        ] {
            store::create_artifact(
                &state.db,
                CreateOrchArtifactParams {
                    task_id: task.id.clone(),
                    decision_id,
                    kind: "spec".into(),
                    title: title.into(),
                    path: None,
                    content: Some(content.into()),
                    metadata: None,
                },
            )
            .unwrap();
        }
        let plan = |decision_id: &str| {
            decision_chat::resolve_primary_plan_markdown(&state, &task, decision_id)
        };
        assert_eq!(plan(&decision.id).as_deref(), Some("Revised plan"));
        assert_eq!(plan("odec_other").as_deref(), Some("Unrelated later spec"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn seed_plan(state: &AppState, tmp: &std::path::Path) -> (OrchTask, OrchDecision) {
        // Without a registered mock, turns for a "mock" task fall back to the real `agy` CLI.
        assert!(
            crate::runtime::agent_registry::resolve_mock_acp_binary().is_some(),
            "run `cargo build --bin roger-mock-acp` first"
        );
        state
            .agents
            .upsert(crate::models::UpsertAgentReq {
                id: "mock".into(),
                name: "Mock ACP Agent".into(),
                description: String::new(),
                transport: "acp".into(),
                command: "roger-mock-acp".into(),
                args: vec![],
                env: Default::default(),
                default_model: "mock-default".into(),
                enabled: true,
            })
            .unwrap();
        let mut settings = state.db.get_settings().unwrap();
        settings.antigravity_working_dir = tmp.to_string_lossy().to_string();
        state.db.save_settings(&settings).unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Plan reply test".into(),
                goal: "Verify plan replies".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let decision = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan card".into(),
                question: "Review the plan".into(),
                summary: String::new(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();
        (task, decision)
    }

    /// The mock agent echoes the last line of the prompt, so this makes it draft a change.
    fn change_request(name: &str) -> String {
        format!(
            "“{name}” should change.\n<plan-change>{{\"summary\":\"Change {name}\",\"edits\":[{{\"section_heading\":\"Scope\",\"before\":\"old {name}\",\"after\":\"new {name}\"}}]}}</plan-change>"
        )
    }

    async fn post_api(base: &str, path: &str, body: Value) -> (StatusCode, Value) {
        post_json(format!("{base}/api/orchestrator/{path}"), body).await
    }

    async fn wait_for_idle_replies(state: &AppState, decision_id: &str) -> Vec<OrchPlanReply> {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let replies = store::list_plan_replies(&state.db, decision_id).unwrap();
                if replies.iter().all(|r| !r.working) {
                    return replies;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("plan reply turns did not finish")
    }

    /// Creates one reply per name, each with a drafted change, and returns their ids.
    async fn seed_replies(
        base: &str,
        state: &AppState,
        decision_id: &str,
        names: &[&str],
    ) -> Vec<String> {
        let content: Vec<String> = names.iter().map(|n| change_request(n)).collect();
        let quotes: Vec<Value> = names
            .iter()
            .map(|n| json!({ "label": format!("“{n}”"), "text": format!("old {n}") }))
            .collect();
        let (status, body) = post_api(
            base,
            &format!("decisions/{decision_id}/replies"),
            json!({ "content": content.join("\n"), "quotes": quotes }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let replies = wait_for_idle_replies(state, decision_id).await;
        for reply in &replies {
            assert_eq!(reply.error, None);
            assert!(reply.proposed_change.is_some(), "{}", reply.title);
        }
        replies.into_iter().map(|r| r.id).collect()
    }

    fn thread_prompts(state: &AppState, task_id: &str) -> Vec<String> {
        store::list_task_messages(&state.db, task_id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content)
            .collect()
    }

    fn decision_status(state: &AppState, id: &str) -> String {
        store::get_decision(&state.db, id).unwrap().unwrap().status
    }

    #[tokio::test]
    async fn titled_plan_reply_is_one_reply_kept_as_written() {
        let (base, state, tmp) = spawn_test_server().await;
        let (_, decision) = seed_plan(&state, &tmp);
        *state.orchestrator.plan_split_test_hook.lock().unwrap() =
            Some(std::sync::Arc::new(|_| panic!("a titled note must not be split")));
        let content = "From Slack:\n\n> Sam, 10:31\n> First point.\n> Second point.";
        let (status, body) = post_api(&base, &format!("decisions/{}/replies", decision.id),
            json!({ "title": "From Slack: Sam", "content": content }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let replies = body["replies"].as_array().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0]["title"], "From Slack: Sam");
        assert_eq!(replies[0]["messages"][0]["content"], content);
        wait_for_reply(&state, replies[0]["id"].as_str().unwrap()).await;
    }

    #[tokio::test]
    async fn plan_reply_routes_validate_and_run_turns() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let create = format!("decisions/{}/replies", decision.id);
        let quotes = json!([{ "label": "“A”", "text": "Alpha", "section_heading": "Scope" }]);

        let (status, _) = post_api(&base, "decisions/odec_missing/replies",
            json!({ "content": "hi", "quotes": quotes }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        for body in [
            json!({ "content": "  ", "quotes": quotes }),
            json!({ "content": "hi", "quotes": [] }),
        ] {
            let (status, body) = post_api(&base, &create, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(body["error"].is_string());
        }
        let plain = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("decision".into()),
                title: "Pick".into(),
                question: "Which?".into(),
                summary: String::new(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();
        let (status, _) = post_api(&base, &format!("decisions/{}/replies", plain.id),
            json!({ "content": "hi", "quotes": quotes }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = post_api(&base, &format!("decisions/{}/replies/note", decision.id),
            json!({ "content": "Too early" }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        for action in ["messages", "retry", "apply", "dismiss"] {
            let (status, _) = post_api(&base, &format!("plan-replies/oprep_missing/{action}"),
                json!({ "content": "hi" }),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
        }

        *state.orchestrator.plan_split_test_hook.lock().unwrap() = Some(std::sync::Arc::new(|prompt| {
            assert!(prompt.contains("never answer"));
            assert!(prompt.contains("\"Alpha\""));
            Some(r#"{"replies":[{"title":"Hold","pieces":[0,1]},{"title":"Fail","pieces":[2]},{"title":"Talk","pieces":[3]}]}"#.to_string())
        }));
        let (status, body) = post_api(&base, &create,
            json!({ "content": "“A” waitcancel. Then trigger_transient_error please. Now.", "quotes": quotes }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let replies = body["replies"].as_array().unwrap();
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[0]["title"], "Hold");
        assert_eq!(replies[0]["working"], true);
        assert_eq!(replies[0]["quotes"][0]["section_heading"], "Scope");
        assert_eq!(replies[1]["position"], 1);
        let held = replies[0]["id"].as_str().unwrap().to_string();
        let failed = replies[1]["id"].as_str().unwrap().to_string();
        let talk = replies[2]["id"].as_str().unwrap().to_string();

        for action in ["messages", "retry", "apply"] {
            let (status, body) = post_api(&base, &format!("plan-replies/{held}/{action}"),
                json!({ "content": "hi" }),
            )
            .await;
            assert_eq!(status, StatusCode::CONFLICT, "{action}: {body}");
        }

        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while store::get_plan_reply(&state.db, &failed).unwrap().unwrap().working {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let reply = store::get_plan_reply(&state.db, &failed).unwrap().unwrap();
        assert!(reply.error.is_some());
        let (status, _) = post_api(&base, &format!("plan-replies/{failed}/apply"), json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, body) =
            post_api(&base, &format!("plan-replies/{failed}/retry"), json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["reply"]["working"], true);
        assert_eq!(body["reply"]["messages"].as_array().unwrap().len(), 1);
        wait_for_reply(&state, &failed).await;
        wait_for_reply(&state, &talk).await;

        let (status, _) = post_api(&base, &format!("plan-replies/{talk}/messages"),
            json!({ "content": "  " }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, body) = post_api(&base, &format!("plan-replies/{talk}/messages"),
            json!({ "content": change_request("A") }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let reply = wait_for_reply(&state, &talk).await;
        assert_eq!(reply.error, None);
        assert_eq!(reply.proposed_change.unwrap().summary, "Change A");

        let snapshot: Value = reqwest::get(format!("{base}/api/orchestrator"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let listed = snapshot["plan_replies"].as_array().unwrap();
        assert_eq!(listed.len(), 3);
        let answer = listed[2]["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(answer["role"], "assistant");
        assert!(!answer["content"].as_str().unwrap().contains("plan-change"));
        assert!(store::list_decision_chat_messages(&state.db, &decision.id, None)
            .unwrap()
            .is_empty());

        // Dismissing a working reply cancels its turn and leaves nothing behind from it.
        let (status, body) =
            post_api(&base, &format!("plan-replies/{held}/dismiss"), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["reply"]["status"], "dismissed");
        assert_eq!(body["reply"]["working"], false);
        assert_eq!(body["update_started"], false);
        let (status, _) = post_api(&base, &format!("plan-replies/{held}/dismiss"), json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            store::list_decision_chat_messages(&state.db, &decision.id, Some(&held))
                .unwrap()
                .len(),
            1
        );

        let events = store::list_events(&state.db, 200).unwrap();
        assert!(events.iter().all(|e| !e.event_type.starts_with("plan_reply")));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    async fn wait_for_reply(state: &AppState, id: &str) -> OrchPlanReply {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let reply = store::get_plan_reply(&state.db, id).unwrap().unwrap();
                if !reply.working {
                    return reply;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("plan reply turn did not finish")
    }

    #[tokio::test]
    async fn plan_reply_unreadable_change_asks_for_a_retry() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;

        let (status, _) = post_api(
            &base,
            &format!("plan-replies/{}/messages", ids[0]),
            json!({ "content": "Make it shorter.\n<plan-change>{\"summary\":\"Cut" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let reply = wait_for_reply(&state, &ids[0]).await;
        assert_eq!(
            reply.error.as_deref(),
            Some("The proposed change couldn't be read. Try again.")
        );
        assert_eq!(reply.proposed_change.unwrap().summary, "Change A");

        let (status, body) =
            post_api(&base, &format!("plan-replies/{}/retry", ids[0]), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["reply"]["error"], Value::Null);
        let answer = body["reply"]["messages"].as_array().unwrap().last().unwrap();
        assert!(answer["content"].as_str().unwrap().contains("Mock ACP"));
        assert!(!answer["content"].as_str().unwrap().contains("<plan-change>"));
        wait_for_reply(&state, &ids[0]).await;

        let context = |resend| {
            plan_replies::build_reply_context_block(&task, &decision, &[], &[], None, resend)
        };
        assert!(context(true).contains("couldn't be read"));
        assert!(!context(false).contains("couldn't be read"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_reply_apply_then_dismiss_sends_one_revision() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;

        let (status, body) =
            post_api(&base, &format!("plan-replies/{}/apply", ids[0]), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["reply"]["status"], "applied");
        assert_eq!(body["update_started"], false);
        assert!(thread_prompts(&state, &task.id).is_empty());

        let (status, body) =
            post_api(&base, &format!("plan-replies/{}/dismiss", ids[1]), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["update_started"], true);
        let prompts = thread_prompts(&state, &task.id);
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("Plan revision requested"));
        assert!(prompts[0].contains("<before>\nold A\n</before>"));
        assert!(prompts[0].contains("<after>\nnew A\n</after>"));
        assert!(!prompts[0].contains("new B"));
        assert!(prompts[0].contains("Use the agreed wording exactly"));
        assert_eq!(decision_status(&state, &decision.id), "resolved");
        let answer = store::get_decision(&state.db, &decision.id)
            .unwrap()
            .unwrap()
            .answer
            .unwrap();
        assert!(!answer.contains("<before>"));

        let (status, _) =
            post_api(&base, &format!("plan-replies/{}/dismiss", ids[1]), json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_reply_concurrent_finishes_send_one_revision() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;

        let first = format!("plan-replies/{}/apply", ids[0]);
        let second = format!("plan-replies/{}/apply", ids[1]);
        let (a, b) = tokio::join!(
            post_api(&base, &first, json!({})),
            post_api(&base, &second, json!({}))
        );
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
        assert_ne!(a.1["update_started"], b.1["update_started"]);
        let prompts = thread_prompts(&state, &task.id);
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("new A") && prompts[0].contains("new B"));
        let answer = store::get_decision(&state.db, &decision.id)
            .unwrap()
            .unwrap()
            .answer
            .unwrap();
        let entries: Vec<&str> = answer.lines().skip(1).collect();
        assert_eq!(entries.len(), 2, "{answer}");
        assert!(entries.iter().all(|line| line.starts_with("- ")), "{answer}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_reply_dismissing_everything_leaves_the_plan_pending() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;
        for id in ids {
            let (status, body) =
                post_api(&base, &format!("plan-replies/{id}/dismiss"), json!({})).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(body["update_started"], false);
        }
        assert!(thread_prompts(&state, &task.id).is_empty());
        assert_eq!(decision_status(&state, &decision.id), "pending");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_reply_change_is_never_left_unsent() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;
        let apply = format!("plan-replies/{}/apply", ids[0]);

        let (run_id, _cancel) = state.orchestrator.register_active_task(&task.id).await;
        let (status, body) = post_api(&base, &apply, json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        let reply = store::get_plan_reply(&state.db, &ids[0]).unwrap().unwrap();
        assert_eq!(reply.status, "open");
        assert_eq!(decision_status(&state, &decision.id), "pending");
        assert!(thread_prompts(&state, &task.id).is_empty());

        state.orchestrator.finish_active_task(&task.id, &run_id).await;
        let (status, body) = post_api(&base, &apply, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["update_started"], true);
        assert_eq!(thread_prompts(&state, &task.id).len(), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_approval_includes_waiting_changes_and_closes_replies() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;
        let (status, _) =
            post_api(&base, &format!("plan-replies/{}/apply", ids[0]), json!({})).await;
        assert_eq!(status, StatusCode::OK);

        let (status, body) = post_api(&base, &format!("decisions/{}/resolve", decision.id),
            json!({ "action": "approve" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["answer"], "Approved plan.");
        let prompts = thread_prompts(&state, &task.id);
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("Plan approved for"));
        assert!(prompts[0].contains("new A"));
        assert!(!prompts[0].contains("new B"));
        assert!(prompts[0].contains("not in the published plan yet"));
        let open = store::get_plan_reply(&state.db, &ids[1]).unwrap().unwrap();
        assert_eq!(open.status, "dismissed");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_dismissal_closes_open_replies() {
        let (base, state, tmp) = spawn_test_server().await;
        let (_task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;
        let (status, _) = post_api(&base, &format!("decisions/{}/dismiss", decision.id),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let reply = store::get_plan_reply(&state.db, &ids[0]).unwrap().unwrap();
        assert_eq!(reply.status, "dismissed");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_held_note_joins_the_update() {
        let (base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;
        let (status, body) = post_api(&base, &format!("decisions/{}/replies/note", decision.id),
            json!({
                "content": "Keep the whole thing smaller.",
                "attachments": [{
                    "id": "att_1", "filename": "a.png", "original_name": "a.png",
                    "mime": "image/png", "size": 1, "url": "/a.png", "is_image": true,
                    "created_at": "2026-01-01T00:00:00Z"
                }]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["reply"]["kind"], "note");
        assert_eq!(body["reply"]["status"], "applied");
        assert_eq!(body["reply"]["title"], "Keep the whole thing smaller.");
        assert!(thread_prompts(&state, &task.id).is_empty());

        let (status, body) =
            post_api(&base, &format!("plan-replies/{}/dismiss", ids[0]), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["update_started"], true);
        let sent = store::list_task_messages(&state.db, &task.id)
            .unwrap()
            .into_iter()
            .find(|m| m.role == "user")
            .unwrap();
        assert!(sent.content.contains("(note on the whole plan)"));
        assert!(sent.content.contains("Keep the whole thing smaller."));
        assert_eq!(sent.attachments.len(), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn plan_replies_are_reset_on_startup_and_deleted_with_their_task() {
        let (_base, state, tmp) = spawn_test_server().await;
        let (task, decision) = seed_plan(&state, &tmp);
        let seed = |status: &str, working: bool| {
            store::create_plan_reply(
                &state.db,
                store::CreateOrchPlanReplyParams {
                    decision_id: &decision.id,
                    task_id: &task.id,
                    kind: "reply",
                    title: "Point",
                    quotes: &[],
                    status,
                    working,
                },
            )
            .unwrap()
        };
        let unsent = seed("applied", false);
        assert_eq!(store::reset_interrupted_plan_replies(&state.db).unwrap(), 0);
        let reply = store::get_plan_reply(&state.db, &unsent).unwrap().unwrap();
        assert_eq!(reply.status, "open");

        let running = seed("open", true);
        assert_eq!(store::reset_interrupted_plan_replies(&state.db).unwrap(), 1);
        let reply = store::get_plan_reply(&state.db, &running).unwrap().unwrap();
        assert!(!reply.working);
        assert_eq!(
            reply.error.as_deref(),
            Some("Interrupted when Roger restarted. Try again.")
        );

        store::add_decision_chat_message(
            &state.db,
            &decision.id,
            &running,
            "user",
            "Hello",
            vec![],
            vec![],
            vec![],
        )
        .unwrap();
        assert!(store::delete_task(&state.db, &task.id).unwrap());
        assert!(store::list_plan_replies(&state.db, &decision.id)
            .unwrap()
            .is_empty());
        assert!(
            store::list_decision_chat_messages(&state.db, &decision.id, Some(&running))
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn unified_artifact_editing_revisions_annotations_and_design_preview_work() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Kind normalization supports design & script (+ aliases)
        assert_eq!(super::types::normalize_artifact_kind("design").unwrap(), "design");
        assert_eq!(super::types::normalize_artifact_kind("video").unwrap(), "video");
        assert_eq!(super::types::normalize_artifact_kind("sh").unwrap(), "script");
        assert_eq!(super::types::normalize_artifact_kind("shell").unwrap(), "script");
        assert_eq!(super::types::normalize_artifact_kind("code").unwrap(), "script");
        assert_eq!(super::types::normalize_artifact_kind("mockup").unwrap(), "mockup");
        for kind in ["test_results", "test-results", "junit", "tests"] {
            assert_eq!(super::types::normalize_artifact_kind(kind).unwrap(), "test_results");
        }
        let coerce = |content| {
            super::types::coerce_markdown_mermaid_kind("mermaid".into(), Some(content))
        };
        assert_eq!(coerce("# Event Reference\n\n| a |"), "doc");
        assert_eq!(coerce("---\ntitle: x\n---\n## Notes"), "doc");
        assert_eq!(coerce("%% note\nflowchart TD\n  A -->"), "mermaid");
        assert_eq!(coerce("flowchrt TD\n  A --> B"), "mermaid");

        // 2. Create project + task pointing at tmp workspace
        let proj = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "artifacts-test".into(),
                description: String::new(),
                path: Some(tmp.to_string_lossy().to_string()),
                color: String::new(),
                default_use_worktree: Some(false),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Unified Artifacts Task".into(),
                goal: "Test editing & design canvas".into(),
                project_id: Some(proj.id.clone()),
                branch: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: Some(tmp.to_string_lossy().to_string()),
                agent_id: "agy".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        // 3. Create decision + path-backed spec artifact (auto-records v1 revision)
        let decision = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Plan Artifact Editing".into(),
                question: "Approve?".into(),
                summary: "Test plan".into(),
                options: vec![],
                questions: vec![],
            },
        )
        .unwrap();
        std::fs::write(tmp.join("plan.md"), "# Plan v1\nOriginal scope.\n").unwrap();
        let spec_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: Some(decision.id.clone()),
                kind: "spec".into(),
                title: "Editable Plan".into(),
                path: Some("plan.md".into()),
                content: Some("# Plan v1\nOriginal scope.\n".into()),
                metadata: None,
            },
        )
        .unwrap();
        assert_eq!(spec_art.version, 1);
        assert!(!spec_art.edited_by_user);

        // 4. PATCH updates artifact -> v2, edited_by_user=true, syncs file, emits ArtifactUpdated
        let mut rx = state.orchestrator.subscribe();
        let patch_resp = client
            .patch(format!("{base}/api/orchestrator/artifacts/{}", spec_art.id))
            .json(&json!({
                "content": "# Plan v2\nUpdated by user.\n",
                "summary": "Tweaked scope",
                "sync_to_file": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(patch_resp.status(), StatusCode::OK);
        let patch_json: Value = patch_resp.json().await.unwrap();
        assert_eq!(patch_json["artifact"]["version"], 2);
        assert_eq!(patch_json["artifact"]["edited_by_user"], true);
        assert_eq!(patch_json["file_synced"], true);
        assert_eq!(
            std::fs::read_to_string(tmp.join("plan.md")).unwrap(),
            "# Plan v2\nUpdated by user.\n"
        );
        let mut saw_updated_event = false;
        while let Ok(ev) = rx.try_recv() {
            if let super::types::OrchEvent::ArtifactUpdated { artifact, .. } = ev {
                if artifact.id == spec_art.id && artifact.version == 2 {
                    saw_updated_event = true;
                }
            }
        }
        assert!(saw_updated_event, "expected ArtifactUpdated event");

        // 5. Path traversal write is strictly rejected
        let traversal = super::routes::write_safe_workspace_text(&tmp, "../escape.md", "nope");
        assert!(matches!(traversal, Err(super::routes::SafeFileError::Forbidden(_))));

        // 6. Revisions list & restore v1 -> v3
        let revs_json: Value = client
            .get(format!("{base}/api/orchestrator/artifacts/{}/revisions", spec_art.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let revs = revs_json["revisions"].as_array().unwrap();
        assert_eq!(revs.len(), 2);
        assert_eq!(revs[0]["version"], 2);
        assert_eq!(revs[1]["version"], 1);

        let restored: super::types::OrchArtifact = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/revisions/1/restore",
                spec_art.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(restored.version, 3);
        assert!(restored.edited_by_user);
        assert_eq!(restored.content.as_deref(), Some("# Plan v1\nOriginal scope.\n"));

        // 7. Annotations CRUD (text + spatial pin) & mark-sent
        let text_ann: super::types::OrchArtifactAnnotation = client
            .post(format!("{base}/api/orchestrator/artifacts/{}/annotations", spec_art.id))
            .json(&json!({
                "kind": "text",
                "body": "Clarify rollback step.",
                "quote": "Original scope.",
                "heading": "Plan v1"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(text_ann.status, "open");
        assert_eq!(text_ann.kind, "text");

        let design_bundle = json!({
            "title": "Demo Design",
            "variants": [
                { "id": "opt-a", "label": "Option A", "html": "<button id='cta'>Go</button>" },
                { "id": "opt-b", "label": "Option B", "html": "<section><h2>Split</h2></section>" }
            ]
        })
        .to_string();
        let design_art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: Some(decision.id.clone()),
                kind: "design".into(),
                title: "Prototype Canvas".into(),
                path: None,
                content: Some(design_bundle),
                metadata: None,
            },
        )
        .unwrap();

        let pin_ann: super::types::OrchArtifactAnnotation = client
            .post(format!("{base}/api/orchestrator/artifacts/{}/annotations", design_art.id))
            .json(&json!({
                "kind": "pin",
                "body": "Make button amber",
                "variant_id": "opt-a",
                "selector": "#cta",
                "element_label": "Primary CTA",
                "x_pct": 42.5,
                "y_pct": 66.0,
                "viewport": "desktop"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pin_ann.kind, "pin");
        assert_eq!(pin_ann.variant_id.as_deref(), Some("opt-a"));

        let patched_pin: super::types::OrchArtifactAnnotation = client
            .patch(format!("{base}/api/orchestrator/annotations/{}", pin_ann.id))
            .json(&json!({ "body": "Make button indigo", "status": "open" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched_pin.body, "Make button indigo");

        // 8. Design preview renders JSON bundle as multi-variant templates + injects bridge + CSP
        let preview_resp = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/preview?nonce=testnonce123&variant=opt-a&mode=annotate",
                design_art.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(preview_resp.status(), StatusCode::OK);
        let csp = preview_resp
            .headers()
            .get(reqwest::header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(csp, super::routes::MOCKUP_PREVIEW_CSP);
        let preview_html = preview_resp.text().await.unwrap();
        assert!(preview_html.contains("data-roger-design-bridge"));
        assert!(preview_html.contains("data-variant=\"Option A\""));
        assert!(preview_html.contains("data-variant=\"Option B\""));
        assert!(preview_html.contains("testnonce123"));

        // 9. Plan approval context includes user-edited spec + open annotations and marks them sent
        let (approval_ctx, sent_groups, _) =
            super::routes::build_plan_approval_artifact_context(&state, &task.id, &decision.id);
        assert!(approval_ctx.contains("User-Edited Plan Spec (v3 — authoritative)"));
        assert!(approval_ctx.contains("Clarify rollback step."));
        assert!(approval_ctx.contains("Make button indigo"));
        assert!(!sent_groups.is_empty());

        let marked: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/annotations/mark-sent",
                design_art.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(marked["annotations"][0]["status"], "sent");

        // Delete annotation
        let del_resp = client
            .delete(format!("{base}/api/orchestrator/annotations/{}", text_ann.id))
            .send()
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);

        // 10. MCP task_publish_artifact updates in-place when artifact_id is provided
        let mcp_resp = client
            .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "task_publish_artifact",
                    "arguments": {
                        "task_id": task.id,
                        "artifact_id": spec_art.id,
                        "kind": "spec",
                        "title": "Editable Plan",
                        "content": "# Plan v4\nAgent updated.\n",
                        "summary": "Agent addressed comments"
                    }
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(mcp_resp.status(), StatusCode::OK);
        let after_mcp = store::get_artifact(&state.db, &spec_art.id).unwrap().unwrap();
        assert_eq!(after_mcp.version, 4);
        assert!(!after_mcp.edited_by_user);
        assert_eq!(after_mcp.content.as_deref(), Some("# Plan v4\nAgent updated.\n"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn screenshot_tool_call() -> crate::models::ToolCallRecord {
        crate::models::ToolCallRecord {
            id: "tc_shot".into(),
            title: "Take screenshot".into(),
            kind: "execute".into(),
            status: "completed".into(),
            input: Some(json!({ "path": "shot.png" })),
            output: Some(json!([
                { "type": "image", "source": { "type": "base64", "data": "iVBORw0KGgo=" } }
            ])),
            diff: Some("+added line".into()),
        }
    }

    #[tokio::test]
    async fn task_detail_omits_tool_payloads_that_the_store_keeps() {
        let (base, state, tmp) = spawn_test_server().await;
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Screens".into(),
                goal: "Capture the screens".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::add_task_message_with_attachments(
            &state.db,
            &task.id,
            "assistant",
            "Captured it",
            vec![crate::models::Attachment {
                id: "att_1".into(),
                filename: "shot.png".into(),
                original_name: "shot.png".into(),
                mime: "image/png".into(),
                size: 8,
                url: "/api/attachments/att_1".into(),
                is_image: true,
                created_at: "2026-01-01T00:00:00Z".into(),
            }],
            vec!["Looking".into()],
            vec![screenshot_tool_call()],
        )
        .unwrap();

        let detail: Value = reqwest::get(format!("{base}/api/orchestrator/tasks/{}", task.id))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let message = &detail["messages"][0];
        assert_eq!(message["content"], "Captured it");
        assert_eq!(message["thoughts"][0], "Looking");
        assert_eq!(message["attachments"][0]["id"], "att_1");
        let call = &message["tool_calls"][0];
        assert_eq!(call["id"], "tc_shot");
        assert_eq!(call["title"], "Take screenshot");
        assert_eq!(call["kind"], "execute");
        assert_eq!(call["status"], "completed");
        for field in ["input", "output", "diff"] {
            assert!(call[field].is_null(), "{field} should be omitted");
        }

        let stored = store::list_task_messages(&state.db, &task.id).unwrap();
        let kept = &stored[0].tool_calls[0];
        let original = screenshot_tool_call();
        assert_eq!(kept.input, original.input);
        assert_eq!(kept.output, original.output);
        assert_eq!(kept.diff, original.diff);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn live_task_activity_drops_tool_output_only() {
        let (base, state, tmp) = spawn_test_server().await;
        let [streaming, persisted] = ["Streaming", "Persisted"].map(|title| {
            let task = store::create_task(
                &state.db,
                CreateOrchTaskParams {
                    title: title.into(),
                    goal: "Capture the screens".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            store::update_task(
                &state.db,
                &task.id,
                store::UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::NeedsDecision),
                    ..Default::default()
                },
            )
            .unwrap();
            task
        });
        state
            .orchestrator
            .update_live_transcript(
                &streaming.id,
                "Capturing".into(),
                String::new(),
                Vec::new(),
                vec![screenshot_tool_call()],
            )
            .await;
        store::add_task_message(
            &state.db,
            &persisted.id,
            "assistant",
            "Captured it",
            Vec::new(),
            vec![screenshot_tool_call()],
        )
        .unwrap();

        let body: Value = reqwest::get(format!("{base}/api/orchestrator/repo-activity"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        for task in [streaming, persisted] {
            let call = &body["task_activity"][&task.id]["tool_calls"][0];
            assert_eq!(call["id"], "tc_shot", "{}", task.title);
            assert_eq!(call["input"]["path"], "shot.png", "{}", task.title);
            assert_eq!(call["diff"], "+added line", "{}", task.title);
            assert!(call["output"].is_null(), "{}", task.title);
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
