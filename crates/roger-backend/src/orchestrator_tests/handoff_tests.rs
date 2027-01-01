use super::lifecycle_fixture::{commit_file, git};
use super::routes::resolve_task_primary_repo_dir;
use super::runner::{ensure_task_worktree, resolve_task_workspace};
use super::store::{
    self, CreateOrchArtifactParams, CreateOrchTaskParams, UpdateOrchTaskParams,
};
use super::subthreads::{self, SubthreadSpec};
use super::types::{OrchSuggestedAction, OrchTask, OrchTaskStatus, RoutingSlot};
use crate::db::Database;
use crate::coordination::state::AppState;
use crate::models::CreateProjectReq;
use crate::runtime::agent_registry::AgentRegistry;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tokio::net::TcpListener;
use uuid::Uuid;

struct HandoffFixture {
    base: String,
    client: reqwest::Client,
    state: AppState,
    tmp: PathBuf,
    fallback_repo: PathBuf,
    target_repo: PathBuf,
    target_project_id: String,
}

impl Drop for HandoffFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

fn init_git_repo(dir: &Path, marker: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.email", "test@roger.local"]);
    git(dir, &["config", "user.name", "Roger Test"]);
    commit_file(dir, marker, "initial\n");
}

async fn setup_fixture() -> HandoffFixture {
    let tmp = std::env::temp_dir().join(format!("roger-handoff-{}", Uuid::new_v4()));
    let fallback_repo = tmp.join("fallback-repo");
    let target_repo = tmp.join("target-repo");
    let data = tmp.join("data");
    std::fs::create_dir_all(&data).unwrap();
    init_git_repo(&fallback_repo, "fallback.txt");
    init_git_repo(&target_repo, "target.txt");

    let db = Database::open(&data).unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let state = AppState::new_with_data_dir(db, agents, data, 0);
    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    settings.antigravity_working_dir = fallback_repo.to_string_lossy().to_string();
    state.db.save_settings(&settings).unwrap();

    let target_project_id = state
        .db
        .create_project(CreateProjectReq {
            name: "TargetRepo".into(),
            description: String::new(),
            path: Some(target_repo.to_string_lossy().to_string()),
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
        .unwrap()
        .id;

    let app = crate::test_app::build_app(state.clone(), std::sync::Arc::new(String::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    HandoffFixture {
        base: format!("http://{addr}"),
        client: reqwest::Client::new(),
        state,
        tmp,
        fallback_repo,
        target_repo,
        target_project_id,
    }
}

async fn call_mcp_tool(
    fx: &HandoffFixture,
    role: &str,
    bearer: Option<&str>,
    name: &str,
    arguments: Value,
) -> (bool, Value) {
    let url = format!("{}/mcp/orchestrator?role={role}", fx.base);
    let mut req = fx.client.post(url).json(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    }));
    if let Some(tok) = bearer {
        req = req.header("Authorization", format!("Bearer {tok}"));
    }
    let body: Value = req.send().await.unwrap().json().await.unwrap();
    assert!(body.get("error").is_none(), "unexpected rpc error: {body}");
    let is_error = body["result"]["isError"].as_bool().unwrap_or(false);
    let text = body["result"]["content"][0]["text"].as_str().unwrap_or("");
    let parsed = if is_error {
        Value::String(text.to_string())
    } else {
        serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
    };
    (is_error, parsed)
}

fn seed_research_parent_with_four_subthreads(
    fx: &HandoffFixture,
) -> (OrchTask, String, Vec<(OrchTask, String, String)>) {
    let parent = store::create_task(
        &fx.state.db,
        CreateOrchTaskParams {
            title: "Cross-repo auth research".into(),
            goal: "Investigate auth tokens across services".into(),
            project_id: None,
            branch: Some("stale-branch".into()),
            base_branch: Some("stale-base".into()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            work_type: Some("codebase_research".into()),
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
            ..Default::default()
        },
    )
    .unwrap();

    let parent_art = store::create_artifact(
        &fx.state.db,
        CreateOrchArtifactParams {
            task_id: parent.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "Parent Overview".into(),
            path: None,
            content: Some("Parent doc confirms token skew across edge proxies.".into()),
            metadata: None,
        },
    )
    .unwrap();

    let parent = store::update_task(
        &fx.state.db,
        &parent.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            latest_summary: Some("Parent summary: consolidate JWT verification.".into()),
            suggested_actions: Some(vec![
                OrchSuggestedAction {
                    id: "act_target".into(),
                    label: "Implement JWT verifier".into(),
                    description: Some("Build verifier in target repo".into()),
                    prompt: "Implement the JWT verifier in TargetRepo.".into(),
                    kind: "plan".into(),
                    work_key: None,
                    project_id: Some(fx.target_project_id.clone()),
                },
                OrchSuggestedAction {
                    id: "act_repoless".into(),
                    label: "Follow-up research".into(),
                    description: None,
                    prompt: "Compare key rotation strategies.".into(),
                    kind: "research".into(),
                    work_key: None,
                    project_id: Some(fx.target_project_id.clone()),
                },
                OrchSuggestedAction {
                    id: "act_omitted".into(),
                    label: "Audit rotation defaults".into(),
                    description: None,
                    prompt: "Inspect default rotation intervals in TargetRepo.".into(),
                    kind: "research".into(),
                    work_key: None,
                    project_id: Some(fx.target_project_id.clone()),
                },
            ]),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    let settings = fx.state.db.get_settings().unwrap();
    let mut subs = Vec::new();
    for idx in 1..=4 {
        let sub = store::create_task(
            &fx.state.db,
            CreateOrchTaskParams {
                title: format!("Research lane {idx}"),
                goal: format!("Audit lane {idx}"),
                project_id: None,
                parent_task_id: Some(parent.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                work_type: Some("codebase_research".into()),
                routing_slot: Some(RoutingSlot::Medium),
                base_routing_slot: Some(RoutingSlot::Medium),
                ..Default::default()
            },
        )
        .unwrap();
        let summary = format!("Sub-thread {idx} summary: finding-{idx}-verified.");
        let expected_content = format!("Lane {idx} full artifact body #{idx}.");
        let art = if idx == 4 {
            let ws = resolve_task_workspace(&fx.state, &sub, &settings);
            let rel = "lane4-notes.md";
            std::fs::write(ws.join(rel), &expected_content).unwrap();
            store::create_artifact(
                &fx.state.db,
                CreateOrchArtifactParams {
                    task_id: sub.id.clone(),
                    decision_id: None,
                    kind: "doc".into(),
                    title: format!("Lane {idx} Report"),
                    path: Some(rel.into()),
                    content: None,
                    metadata: None,
                },
            )
            .unwrap()
        } else {
            store::create_artifact(
                &fx.state.db,
                CreateOrchArtifactParams {
                    task_id: sub.id.clone(),
                    decision_id: None,
                    kind: "doc".into(),
                    title: format!("Lane {idx} Report"),
                    path: None,
                    content: Some(expected_content.clone()),
                    metadata: None,
                },
            )
            .unwrap()
        };
        store::add_task_message(
            &fx.state.db,
            &sub.id,
            "assistant",
            &format!("Final reply from lane {idx}"),
            vec![],
            vec![],
        )
        .unwrap();
        let sub = store::update_task(
            &fx.state.db,
            &sub.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                latest_summary: Some(summary),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        subs.push((sub, art.id, expected_content));
    }

    (parent, parent_art.id, subs)
}

#[tokio::test]
async fn repoless_task_and_subthreads_skip_worktree_and_use_scratch_workspace() {
    let fx = setup_fixture().await;
    let settings = fx.state.db.get_settings().unwrap();
    let fallback_canon = std::fs::canonicalize(&fx.fallback_repo).unwrap();

    let parent = store::create_task(
        &fx.state.db,
        CreateOrchTaskParams {
            title: "Repo-less research parent".into(),
            goal: "Research without a repository".into(),
            project_id: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            work_type: Some("codebase_research".into()),
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
            ..Default::default()
        },
    )
    .unwrap();

    assert!(ensure_task_worktree(&fx.state, &parent).await.unwrap().is_none());
    assert!(resolve_task_primary_repo_dir(&fx.state, &parent).is_none());

    let parent_ws = resolve_task_workspace(&fx.state, &parent, &settings);
    let parent_ws_canon = std::fs::canonicalize(&parent_ws).unwrap();
    assert!(!parent_ws_canon.starts_with(&fallback_canon));
    assert!(parent_ws_canon.starts_with(std::fs::canonicalize(&fx.state.data_dir).unwrap()));

    let specs = vec![
        SubthreadSpec {
            title: "Lane A".into(),
            goal: "Check A".into(),
            prompt: "Check A".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            work_type: Some("codebase_research".into()),
            routing_slot: Some(RoutingSlot::Easy),
            base_routing_slot: Some(RoutingSlot::Easy),
            slot_escalation_reason: None,
            is_writer: false,
        },
        SubthreadSpec {
            title: "Lane B".into(),
            goal: "Check B".into(),
            prompt: "Check B".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            work_type: Some("codebase_research".into()),
            routing_slot: Some(RoutingSlot::Easy),
            base_routing_slot: Some(RoutingSlot::Easy),
            slot_escalation_reason: None,
            is_writer: false,
        },
    ];
    let subs = subthreads::spawn_subthreads(&fx.state, &parent.id, specs)
        .await
        .unwrap();
    assert_eq!(subs.len(), 2);
    for sub in &subs {
        assert!(sub.project_id.is_none());
        assert!(sub.worktree_path.is_none());
        assert!(ensure_task_worktree(&fx.state, sub).await.unwrap().is_none());
        assert!(resolve_task_primary_repo_dir(&fx.state, sub).is_none());
        let ws = resolve_task_workspace(&fx.state, sub, &settings);
        let ws_canon = std::fs::canonicalize(&ws).unwrap();
        assert!(!ws_canon.starts_with(&fallback_canon));
        fx.state.orchestrator.stop_active_task(&sub.id).await;
    }
    fx.state.orchestrator.stop_active_task(&parent.id).await;
}

#[tokio::test]
async fn spawn_followup_from_repoless_parent_with_four_subthreads_into_target_repo() {
    let fx = setup_fixture().await;
    let (parent, _parent_art_id, subs) = seed_research_parent_with_four_subthreads(&fx);

    let resp = fx
        .client
        .post(format!(
            "{}/api/orchestrator/tasks/{}/spawn-followup",
            fx.base, parent.id
        ))
        .json(&json!({
            "action_id": "act_target",
            "project_id": fx.target_project_id
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let spawned: OrchTask = resp.json().await.unwrap();
    assert_eq!(spawned.project_id.as_deref(), Some(fx.target_project_id.as_str()));
    assert_eq!(spawned.source_task_ids, vec![parent.id.clone()]);
    assert_ne!(spawned.branch.as_deref(), Some("stale-branch"));
    assert_ne!(spawned.base_branch.as_deref(), Some("stale-base"));

    let wt_path = PathBuf::from(spawned.worktree_path.as_deref().unwrap());
    assert!(wt_path.is_dir());
    let common_dir = git(&wt_path, &["rev-parse", "--git-common-dir"]);
    let resolved_common = std::fs::canonicalize(wt_path.join(common_dir)).unwrap();
    let target_git = std::fs::canonicalize(fx.target_repo.join(".git")).unwrap();
    assert_eq!(resolved_common, target_git);

    let msgs = store::list_task_messages(&fx.state.db, &spawned.id).unwrap();
    assert!(!msgs.is_empty());
    let first = &msgs[0].content;
    assert!(first.contains("Parent summary: consolidate JWT verification."));
    assert!(first.contains("task_get_source"));
    for (idx, (sub, art_id, _)) in subs.iter().enumerate() {
        assert!(first.contains(&format!("Sub-thread {} summary: finding-{}-verified.", idx + 1, idx + 1)));
        assert!(first.contains(&sub.id));
        assert!(first.contains(art_id));
    }
    fx.state.orchestrator.stop_active_task(&spawned.id).await;

    let explicit_null_resp = fx
        .client
        .post(format!(
            "{}/api/orchestrator/tasks/{}/spawn-followup",
            fx.base, parent.id
        ))
        .json(&json!({
            "action_id": "act_repoless",
            "project_id": null
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(explicit_null_resp.status(), StatusCode::OK);
    let repoless_followup: OrchTask = explicit_null_resp.json().await.unwrap();
    assert!(repoless_followup.project_id.is_none());
    assert!(repoless_followup.worktree_path.is_none());
    assert_eq!(repoless_followup.source_task_ids, vec![parent.id.clone()]);
    fx.state.orchestrator.stop_active_task(&repoless_followup.id).await;

    let omitted_resp = fx
        .client
        .post(format!(
            "{}/api/orchestrator/tasks/{}/spawn-followup",
            fx.base, parent.id
        ))
        .json(&json!({
            "action_id": "act_omitted"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(omitted_resp.status(), StatusCode::OK);
    let defaulted_followup: OrchTask = omitted_resp.json().await.unwrap();
    assert_eq!(
        defaulted_followup.project_id.as_deref(),
        Some(fx.target_project_id.as_str())
    );
    assert!(defaulted_followup.worktree_path.is_some());
    fx.state.orchestrator.stop_active_task(&defaulted_followup.id).await;
}

#[tokio::test]
async fn task_get_source_and_task_get_subthread_authorize_linked_sources_and_reject_unrelated() {
    let fx = setup_fixture().await;
    let (parent, _parent_art_id, subs) = seed_research_parent_with_four_subthreads(&fx);

    let unrelated = store::create_task(
        &fx.state.db,
        CreateOrchTaskParams {
            title: "Unrelated private thread".into(),
            goal: "Secret".into(),
            project_id: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::create_artifact(
        &fx.state.db,
        CreateOrchArtifactParams {
            task_id: unrelated.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "Unrelated Doc".into(),
            path: None,
            content: Some("Should never leak".into()),
            metadata: None,
        },
    )
    .unwrap();

    let followup = store::create_task(
        &fx.state.db,
        CreateOrchTaskParams {
            title: "Linked implementation thread".into(),
            goal: "Implement findings".into(),
            project_id: Some(fx.target_project_id.clone()),
            source_task_ids: vec![parent.id.clone()],
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let worker_tok = fx
        .state
        .session_tokens
        .mint(&followup.id, "mock", "/tmp")
        .token;

    let (is_err, parent_payload) = call_mcp_tool(
        &fx,
        "task-worker",
        Some(&worker_tok),
        "task_get_source",
        json!({ "source_task_id": parent.id }),
    )
    .await;
    assert!(!is_err, "expected ok: {parent_payload}");
    assert_eq!(
        parent_payload["task"]["latest_summary"],
        "Parent summary: consolidate JWT verification."
    );
    assert_eq!(parent_payload["subthreads"].as_array().unwrap().len(), 4);

    for (sub, art_id, expected_content) in &subs {
        let (is_err, sub_payload) = call_mcp_tool(
            &fx,
            "task-worker",
            Some(&worker_tok),
            "task_get_source",
            json!({ "source_task_id": sub.id }),
        )
        .await;
        assert!(!is_err, "expected ok for sub {}: {sub_payload}", sub.id);
        assert_eq!(sub_payload["task"]["id"], sub.id);
        assert_eq!(sub_payload["artifacts"][0]["content"], *expected_content);

        let (is_err, art_payload) = call_mcp_tool(
            &fx,
            "task-worker",
            Some(&worker_tok),
            "task_get_source",
            json!({ "source_task_id": parent.id, "artifact_id": art_id }),
        )
        .await;
        assert!(!is_err, "expected ok for art {art_id}: {art_payload}");
        assert_eq!(art_payload["artifact"]["id"], *art_id);
        assert_eq!(art_payload["artifact"]["content"], *expected_content);

        let (is_err, subthread_payload) = call_mcp_tool(
            &fx,
            "task-worker",
            Some(&worker_tok),
            "task_get_subthread",
            json!({ "subthread_id": sub.id }),
        )
        .await;
        assert!(
            !is_err,
            "expected ok for task_get_subthread {}: {subthread_payload}",
            sub.id
        );
        assert_eq!(subthread_payload["subthread"]["id"], sub.id);
        assert_eq!(subthread_payload["artifacts"][0]["content"], *expected_content);
    }

    let (is_err, denied_source) = call_mcp_tool(
        &fx,
        "task-worker",
        Some(&worker_tok),
        "task_get_source",
        json!({ "source_task_id": unrelated.id }),
    )
    .await;
    assert!(is_err, "expected error for unrelated source: {denied_source}");

    let (is_err, denied_subthread) = call_mcp_tool(
        &fx,
        "task-worker",
        Some(&worker_tok),
        "task_get_subthread",
        json!({ "subthread_id": unrelated.id }),
    )
    .await;
    assert!(is_err, "expected error for unrelated subthread: {denied_subthread}");
    assert!(denied_subthread.as_str().unwrap().contains("not a sub-thread"));
}

#[tokio::test]
async fn task_spawn_with_source_task_ids_persists_and_seeds_context() {
    let fx = setup_fixture().await;
    let (parent, _parent_art_id, subs) = seed_research_parent_with_four_subthreads(&fx);
    let prefixes = store::project_prefix_map(&fx.state.db);
    let ticket_id = store::format_internal_ticket_id(&parent, &prefixes).unwrap();

    let (is_err, payload) = call_mcp_tool(
        &fx,
        "orchestrator",
        None,
        "task_spawn",
        json!({
            "title": "Implement from linked research",
            "prompt": "Build the verifier using the linked findings.",
            "project_id": fx.target_project_id,
            "source_task_ids": [ticket_id],
            "agent_id": "mock",
            "model": "mock-default"
        }),
    )
    .await;
    assert!(!is_err, "expected ok: {payload}");
    let spawned_id = payload["task"]["id"].as_str().unwrap().to_string();
    assert_eq!(payload["task"]["source_task_ids"], json!([parent.id]));

    let persisted = store::get_task(&fx.state.db, &spawned_id).unwrap().unwrap();
    assert_eq!(persisted.source_task_ids, vec![parent.id.clone()]);

    let msgs = store::list_task_messages(&fx.state.db, &spawned_id).unwrap();
    assert!(!msgs.is_empty());
    let first = &msgs[0].content;
    assert!(first.contains("Build the verifier using the linked findings."));
    assert!(first.contains("Parent summary: consolidate JWT verification."));
    assert!(first.contains("Parent doc confirms token skew across edge proxies."));
    for (idx, (sub, _, _)) in subs.iter().enumerate() {
        assert!(first.contains(&format!("Sub-thread {} summary: finding-{}-verified.", idx + 1, idx + 1)));
        assert!(first.contains(&sub.id));
    }

    fx.state.orchestrator.stop_active_task(&spawned_id).await;
}
