use super::fixtures::spawn_test_server;
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchTaskParams};
use super::super::types::*;
use super::super::*;
use crate::coordination::state::AppState;
use crate::db::Database;
use crate::models::PatchSettingsReq;
use crate::runtime::agent_registry::AgentRegistry;
use axum::http::StatusCode;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use uuid::Uuid;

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
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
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
async fn dispatcher_model_defaults_to_seven_slot_claude_and_syncs_live_on_settings_patch() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let s0 = state.db.get_settings().unwrap();
    assert_eq!(s0.orchestration_dispatch_agent, "claude");
    assert_eq!(s0.orchestration_dispatch_model, "haiku");
    assert_eq!(s0.orchestration_easy_agent, "claude");
    assert_eq!(s0.orchestration_easy_model, "sonnet-low");
    assert_eq!(s0.orchestration_medium_agent, "claude");
    assert_eq!(s0.orchestration_medium_model, "sonnet-medium");
    assert_eq!(s0.orchestration_hard_agent, "claude");
    assert_eq!(s0.orchestration_hard_model, "opus-medium");
    assert_eq!(s0.orchestration_hardest_agent, "claude");
    assert_eq!(s0.orchestration_hardest_model, "opus-high");
    assert_eq!(s0.orchestration_3d_build_agent, "claude");
    assert_eq!(s0.orchestration_3d_build_model, "opus-medium");
    assert_eq!(s0.orchestration_3d_design_agent, "claude");
    assert_eq!(s0.orchestration_3d_design_model, "opus-high");

    assert_eq!(
        super::super::bus::resolve_model_for_slot(&state.db, RoutingSlot::Medium),
        ("claude".to_string(), "sonnet-medium".to_string())
    );
    assert_eq!(
        super::super::bus::infer_slot_for_task(&state.db, "opus-high", None),
        Some(RoutingSlot::Hardest)
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "opus-orchestrator-high"),
        "claude"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("claude", None, "gemini-pro-orchestrator-neon"),
        "agy"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("claude", None, "gemini-4-neon-high"),
        "agy"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "opus-medium"),
        "claude"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "sonnet-high"),
        "claude"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "claude-sonnet-5-6-high"),
        "claude"
    );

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
    assert_eq!(r1["chat"]["model"], "haiku");

    let patched: Value = client
        .patch(format!("{base}/api/settings"))
        .json(&json!({
            "orchestration_dispatch_agent": "agy",
            "orchestration_dispatch_model": "gemini-helium-low"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["orchestration_dispatch_model"], "gemini-helium-low");

    let synced = state.db.get_chat(&orch_id).unwrap().unwrap();
    assert_eq!(synced.model, "gemini-helium-low");

    let reset: Value = client
        .post(format!("{base}/api/orchestrator/reset"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reset["chat"]["model"], "gemini-helium-low");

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
    let app = crate::test_app::build_app(state.clone(), std::sync::Arc::new(auth_secret.to_string()));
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
    let inline_pt = crate::coordination::access::compute_artifact_preview_token(auth_secret, &inline_art.id);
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
    let file_pt = crate::coordination::access::compute_artifact_preview_token(auth_secret, &file_art.id);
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
    let doc_pt = crate::coordination::access::compute_artifact_preview_token(auth_secret, &doc_art.id);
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
    let missing_pt = crate::coordination::access::compute_artifact_preview_token(auth_secret, "oart_missing");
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
async fn publishing_an_artifact_again_by_id_replaces_the_users_edit() {
    let (base, state, tmp) = spawn_test_server().await;
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Plan".into(),
            goal: "Plan".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let spec_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: None,
            kind: "spec".into(),
            title: "Editable Plan".into(),
            path: None,
            content: Some("# Plan v1\n".into()),
            metadata: None,
        },
    )
    .unwrap();
    let edited = reqwest::Client::new()
        .patch(format!("{base}/api/orchestrator/artifacts/{}", spec_art.id))
        .json(&json!({ "content": "# Plan v2\nUser edited.\n" }))
        .send()
        .await
        .unwrap();
    assert_eq!(edited.status(), StatusCode::OK);
    assert!(store::get_artifact(&state.db, &spec_art.id).unwrap().unwrap().edited_by_user);

    let mcp_resp = reqwest::Client::new()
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
                    "content": "# Plan v3\nAgent updated.\n",
                    "summary": "Agent addressed comments"
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_resp.status(), StatusCode::OK);
    let after_mcp = store::get_artifact(&state.db, &spec_art.id).unwrap().unwrap();
    assert_eq!(after_mcp.version, 3);
    assert!(!after_mcp.edited_by_user);
    assert_eq!(after_mcp.content.as_deref(), Some("# Plan v3\nAgent updated.\n"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(feature = "desktop")]
#[tokio::test]
async fn ui_only_rejects_agent_session_on_terminal_card_and_terminal_routes() {
    let (base, state, tmp) = spawn_test_server().await;
    let tok = state.session_tokens.mint("otask_agent", "claude", "/tmp").token;
    let client = reqwest::Client::new();

    for (method, path) in [
        (reqwest::Method::GET, "/api/terminal-cards".to_string()),
        (reqwest::Method::POST, "/api/terminal-cards".to_string()),
        (
            reqwest::Method::POST,
            "/api/terminal-cards/tcard_any/start".to_string(),
        ),
        (
            reqwest::Method::POST,
            "/api/terminal-cards/tcard_any/end".to_string(),
        ),
        (
            reqwest::Method::POST,
            "/api/terminal-cards/tcard_any/close".to_string(),
        ),
        (
            reqwest::Method::POST,
            "/api/terminal-cards/tcard_any/handover-env".to_string(),
        ),
        (
            reqwest::Method::POST,
            "/api/terminal-cards/tcard_any/rename".to_string(),
        ),
        (reqwest::Method::GET, "/api/terminals".to_string()),
        (reqwest::Method::POST, "/api/terminals".to_string()),
    ] {
        let resp = client
            .request(method, format!("{}{path}", base))
            .header("Authorization", format!("Bearer {tok}"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "expected 403 on {path}");
    }
    assert!(state.terminal_cards.list().is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}
