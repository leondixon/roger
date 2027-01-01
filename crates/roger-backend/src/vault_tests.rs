use crate::vault::{drops, validate_vault_key, VaultBroker, LOCAL_SECRET_PREFIX};
use crate::app::{AppState, AuthContext};
use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams};
use crate::coordination::orchestrator::types::{OrchTask, OrchTaskStatus};
use crate::coordination::orchestrator::vault_cards::{resolve_turn_secrets, VaultCardError};
use crate::db::Database;
use crate::mcp::secrets::SecretStore;
use crate::models::{CreateProjectReq, Project};
use crate::runtime::acp_manager::AcpTurnRequest;
use crate::runtime::acp_transport::{strip_integration_credentials, STRIPPED_CREDENTIAL_ENV_VARS};
use crate::runtime::agent_registry::AgentRegistry;
use crate::worker::protocol::WorkerNodeRecord;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use roger_protocol::{
    AppSettings as ProtoAppSettings, ProjectSecretSource, ProjectSecrets, PutProjectSecretReq,
    StateSnapshotBundle, VaultApproveCardReq, VaultCard, VaultCardKind, VaultCardStatus,
    VaultConfigUpdateReq, VaultState, VaultSubmitCardReq,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;
use uuid::Uuid;

fn unwrap_tool_json(out: crate::mcp::server::protocol::ToolOutput) -> Value {
    match out {
        crate::mcp::server::protocol::ToolOutput::Json(v) => v,
        crate::mcp::server::protocol::ToolOutput::Error(e) => panic!("unexpected tool error: {e}"),
    }
}

fn make_temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn create_mock_bws(dir: &Path, expected_token: &str) -> (PathBuf, PathBuf) {
    let store_path = dir.join("mock_bws_store.json");
    fs::write(
        &store_path,
        json!({
            "projects": [
                { "id": "bws-proj-1", "name": "Roger Dev" },
                { "id": "bws-proj-2", "name": "Prod" }
            ],
            "secrets": []
        })
        .to_string(),
    )
    .unwrap();

    let script_path = dir.join("mock-bws");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys

store_path = {store_path:?}
expected_token = {expected_token:?}
token = os.environ.get("BWS_ACCESS_TOKEN", "")
if token != expected_token:
    sys.stderr.write(f"unauthorized token={{token}} args={{sys.argv[1:]}}\n")
    sys.exit(1)

args = [a for a in sys.argv[1:] if a != "--output" and a != "json"]
data = json.load(open(store_path))

if data.get("fail_" + "_".join(args[:2])):
    sys.stderr.write(f"bws unreachable token={{token}}\n")
    sys.exit(3)

if args[:2] == ["project", "list"]:
    print(json.dumps(data["projects"]))
    sys.exit(0)

if args[:2] == ["secret", "list"]:
    proj = args[2] if len(args) > 2 else None
    out = [s for s in data["secrets"] if proj is None or s.get("projectId") == proj]
    print(json.dumps(out))
    sys.exit(0)

if args[:2] == ["secret", "create"]:
    key, value, project_id = args[2], args[3], args[4]
    if data.get("echo_secret_create"):
        sys.stderr.write(f"rejected token={{token}} args={{sys.argv[1:]}}\n")
        sys.exit(4)
    if value == "TRIGGER_STDERR_LEAK":
        sys.stderr.write(f"fatal bws error token={{token}} value={{value}}\n")
        sys.exit(2)
    rec = {{
        "id": f"sec-{{len(data['secrets']) + 1}}",
        "key": key,
        "value": value,
        "projectId": project_id,
    }}
    data["secrets"].append(rec)
    json.dump(data, open(store_path, "w"))
    print(json.dumps(rec))
    sys.exit(0)

if args[:2] == ["secret", "edit"]:
    sec_id = args[2]
    val_idx = args.index("--value") + 1
    new_val = args[val_idx]
    for rec in data["secrets"]:
        if rec["id"] == sec_id:
            rec["value"] = new_val
            json.dump(data, open(store_path, "w"))
            print(json.dumps(rec))
            sys.exit(0)
    sys.stderr.write(f"secret {{sec_id}} not found\n")
    sys.exit(1)

sys.stderr.write(f"unknown args: {{args}}\n")
sys.exit(1)
"#
    );
    fs::write(&script_path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    (script_path, store_path)
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn vault_broker_bws_roundtrip_and_redaction() {
    let tmp = make_temp_dir("roger-vault-broker");
    let token = "0.bws-machine-token-secret-xyz";
    let raw_secret = "AIzaSySuperSecretGeminiKey987654";
    let (mock_bws, store_path) = create_mock_bws(&tmp, token);

    let secrets = SecretStore::open(&tmp);
    let broker = VaultBroker::open_with_bws(&tmp, secrets, Some(mock_bws));

    assert!(!broker.status().configured);
    assert!(broker.status().bws_available);

    let status = broker
        .save_config(VaultConfigUpdateReq {
            bws_access_token: Some(token.to_string()),
            default_project_id: Some("bws-proj-1".to_string()),
        })
        .unwrap();
    assert!(status.configured);
    assert_eq!(status.default_project_id.as_deref(), Some("bws-proj-1"));

    let test_res = broker.test_connection().await;
    assert!(test_res.ok, "{test_res:?}");
    assert_eq!(test_res.project_count, 2);

    let stored = broker
        .store_secret("GEMINI_API_KEY", raw_secret, None, Some("Gemini dev key"))
        .await
        .unwrap();
    assert_eq!(stored.backend, "bitwarden");
    assert_eq!(stored.project_id.as_deref(), Some("bws-proj-1"));

    let listed = broker.list_secrets(None).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].key, "GEMINI_API_KEY");
    let listed_json = serde_json::to_string(&listed).unwrap();
    assert!(!listed_json.contains(raw_secret));
    assert!(!listed_json.contains(token));

    let env = broker
        .resolve_env_for_keys(&["GEMINI_API_KEY".to_string()], None)
        .await
        .env;
    assert_eq!(
        env.get("GEMINI_API_KEY").map(String::as_str),
        Some(raw_secret)
    );

    let updated_secret = "AIzaSyRotatedGeminiKey111222";
    broker
        .store_secret("GEMINI_API_KEY", updated_secret, None, None)
        .await
        .unwrap();
    let env2 = broker
        .resolve_env_for_keys(&["GEMINI_API_KEY".to_string()], None)
        .await
        .env;
    assert_eq!(
        env2.get("GEMINI_API_KEY").map(String::as_str),
        Some(updated_secret)
    );

    let leak_err = broker
        .store_secret("LEAK_TEST_KEY", "TRIGGER_STDERR_LEAK", None, None)
        .await
        .unwrap_err();
    assert!(!leak_err.contains(token), "token leaked in err: {leak_err}");
    assert!(
        !leak_err.contains("TRIGGER_STDERR_LEAK"),
        "secret leaked in err: {leak_err}"
    );

    let turn_req = AcpTurnRequest {
        chat_id: "otask_debug".to_string(),
        agent_id: "claude".to_string(),
        model: None,
        project: None,
        workspace_override: None,
        extra_dirs: Vec::new(),
        branch: None,
        history: Vec::new(),
        context_block: String::new(),
        settings: Default::default(),
        attachments_dir: tmp.clone(),
        env_overrides: env2,
    };
    let debug_str = format!("{turn_req:?}");
    assert!(debug_str.contains("GEMINI_API_KEY"));
    assert!(!debug_str.contains(updated_secret));

    let proto_settings = ProtoAppSettings::default();
    let redacted_json = serde_json::to_string(&proto_settings.redacted()).unwrap();
    assert!(!redacted_json.contains(token));
    assert!(!redacted_json.contains(updated_secret));
    let snapshot_json = serde_json::to_string(&StateSnapshotBundle::default().sanitized()).unwrap();
    assert!(!snapshot_json.contains(token));
    assert!(!snapshot_json.contains(updated_secret));

    let mock_store_raw = fs::read_to_string(&store_path).unwrap();
    assert!(mock_store_raw.contains(updated_secret));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn env_stripping_and_key_denylist_protect_vault_credentials() {
    assert!(STRIPPED_CREDENTIAL_ENV_VARS.contains(&"BWS_ACCESS_TOKEN"));
    assert!(STRIPPED_CREDENTIAL_ENV_VARS.contains(&"BW_SESSION"));

    let mut cmd = std::process::Command::new("env");
    cmd.env("BWS_ACCESS_TOKEN", "should-not-inherit")
        .env("BW_SESSION", "should-not-inherit")
        .env("SAFE_VAR", "ok");
    strip_integration_credentials(&mut cmd);
    let envs: BTreeMap<String, Option<String>> = cmd
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().to_string(),
                v.map(|val| val.to_string_lossy().to_string()),
            )
        })
        .collect();
    assert_eq!(envs.get("BWS_ACCESS_TOKEN"), Some(&None));
    assert_eq!(envs.get("BW_SESSION"), Some(&None));
    assert_eq!(envs.get("SAFE_VAR"), Some(&Some("ok".to_string())));

    assert_eq!(validate_vault_key("GEMINI_API_KEY").unwrap(), "GEMINI_API_KEY");
    for forbidden in [
        "BWS_ACCESS_TOKEN",
        "BW_SESSION",
        "ROGER_AUTH_TOKEN",
        "ROGER_SESSION_TOKEN",
        "PATH",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "NODE_OPTIONS",
        "BASH_ENV",
        "lowercase_key",
        "BAD-KEY",
    ] {
        assert!(
            validate_vault_key(forbidden).is_err(),
            "expected {forbidden} to be rejected"
        );
    }
}

#[tokio::test]
async fn blind_secret_card_e2e_bypasses_acp_and_sqlite() {
    let tmp = make_temp_dir("roger-vault-blind-e2e");
    let token = "0.bws-blind-token-444";
    let raw_secret = "sk-super-blind-secret-99999";
    let (mock_bws, store_path) = create_mock_bws(&tmp, token);

    let db = Database::open(&tmp).unwrap();
    let agents = AgentRegistry::open(&tmp).unwrap();
    let mut state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
    state.vault = Arc::new(VaultBroker::open_with_bws(
        &tmp,
        state.mcp.secrets().clone(),
        Some(mock_bws),
    ));
    state
        .vault
        .save_config(VaultConfigUpdateReq {
            bws_access_token: Some(token.to_string()),
            default_project_id: Some("bws-proj-1".to_string()),
        })
        .unwrap();

    let repo_dir = tmp.join("repo");
    fs::create_dir_all(&repo_dir).unwrap();
    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "VaultProj".into(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            ..Default::default()
        })
        .unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Use Gemini API".into(),
            goal: "Call Gemini".into(),
            project_id: Some(project.id.clone()),
            agent_id: "claude".into(),
            model: "sonnet-medium".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let token_info = state
        .session_tokens
        .mint(&task.id, "claude", &tmp.to_string_lossy());
    let agent_token = token_info.token.clone();
    let auth = AuthContext::AgentSession(token_info);

    let out = state
        .vault_cards
        .tool_request_secret(
            &state,
            &auth,
            &json!({
                "key": "GEMINI_API_KEY",
                "reason": "Needed for Gemini smoke test",
                "grant_to_project": true
            }),
        )
        .await;
    let out_val = unwrap_tool_json(out);
    let card_id = out_val["card_id"].as_str().unwrap().to_string();

    let paused_task = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(paused_task.status, OrchTaskStatus::NeedsDecision);

    let app = crate::build_app(state.clone(), Arc::new(String::new()));

    let agent_req = Request::builder()
        .method("POST")
        .uri(format!("/api/vault/cards/{card_id}/submit"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {agent_token}"))
        .body(Body::from(
            serde_json::to_string(&VaultSubmitCardReq {
                value: raw_secret.to_string(),
                target_project_id: None,
                grant_to_project: Some(true),
            })
            .unwrap(),
        ))
        .unwrap();
    let agent_resp = app.clone().oneshot(agent_req).await.unwrap();
    assert_eq!(agent_resp.status(), StatusCode::FORBIDDEN);

    let ui_req = Request::builder()
        .method("POST")
        .uri(format!("/api/vault/cards/{card_id}/submit"))
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_string(&VaultSubmitCardReq {
                value: raw_secret.to_string(),
                target_project_id: None,
                grant_to_project: Some(true),
            })
            .unwrap(),
        ))
        .unwrap();
    let ui_resp = app.clone().oneshot(ui_req).await.unwrap();
    assert_eq!(ui_resp.status(), StatusCode::OK);
    let card: VaultCard = serde_json::from_value(body_json(ui_resp).await).unwrap();
    assert_eq!(card.status, VaultCardStatus::Stored);
    assert_eq!(card.kind, VaultCardKind::RequestSecret);
    assert_eq!(card.backend.as_deref(), Some("bitwarden"));

    let updated_task = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert!(updated_task
        .vault_secret_keys
        .contains(&"GEMINI_API_KEY".to_string()));
    let updated_proj = state.db.get_project(&project.id).unwrap().unwrap();
    assert!(updated_proj
        .vault_secret_keys
        .contains(&"GEMINI_API_KEY".to_string()));

    let mock_store_raw = fs::read_to_string(&store_path).unwrap();
    assert!(mock_store_raw.contains(raw_secret));

    let cards_file = fs::read_to_string(tmp.join("vault_cards.json")).unwrap_or_default();
    assert!(!cards_file.contains(raw_secret));
    assert!(!cards_file.contains(token));

    let msgs = store::list_task_messages(&state.db, &task.id).unwrap();
    let msgs_json = serde_json::to_string(&msgs).unwrap();
    assert!(msgs_json.contains("GEMINI_API_KEY"));
    assert!(!msgs_json.contains(raw_secret));
    assert!(!msgs_json.contains(token));

    let settings_json = serde_json::to_string(&state.db.get_settings().unwrap()).unwrap();
    assert!(!settings_json.contains(raw_secret));
    assert!(!settings_json.contains(token));

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn drop_file_capture_approve_dismiss_and_security_guards() {
    let tmp = make_temp_dir("roger-vault-drops-e2e");
    let worktree_dir = tmp.join("worktree-repo");
    fs::create_dir_all(&worktree_dir).unwrap();
    let token = "0.bws-drop-token-555";
    let drop_secret = "sk-cli-generated-drop-secret-77777";
    let (mock_bws, store_path) = create_mock_bws(&tmp, token);

    let db = Database::open(&tmp).unwrap();
    let agents = AgentRegistry::open(&tmp).unwrap();
    let mut state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
    state.vault = Arc::new(VaultBroker::open_with_bws(
        &tmp,
        state.mcp.secrets().clone(),
        Some(mock_bws),
    ));
    state
        .vault
        .save_config(VaultConfigUpdateReq {
            bws_access_token: Some(token.to_string()),
            default_project_id: Some("bws-proj-1".to_string()),
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Generate CLI key".into(),
            goal: "Provision API key".into(),
            worktree_path: Some(worktree_dir.to_string_lossy().to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let token_info = state
        .session_tokens
        .mint(&task.id, "claude", &worktree_dir.to_string_lossy());
    let auth = AuthContext::AgentSession(token_info);

    let prep_out = state
        .vault_cards
        .tool_prepare_drop(&state, &auth, &json!({}))
        .await;
    let prep_val = unwrap_tool_json(prep_out);
    let drop_id = prep_val["drop_id"].as_str().unwrap().to_string();
    let drop_path = PathBuf::from(prep_val["path"].as_str().unwrap());

    assert!(!drop_path.starts_with(&worktree_dir));
    assert!(drop_path.starts_with(tmp.join("vault-drops").join(&task.id)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&drop_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    fs::write(&drop_path, format!("GEMINI_API_KEY={drop_secret}\n")).unwrap();

    let cap_out = state
        .vault_cards
        .tool_capture_drop(
            &state,
            &auth,
            &json!({
                "drop_id": drop_id,
                "note": "Generated by gcloud CLI"
            }),
        )
        .await;
    let cap_val = unwrap_tool_json(cap_out);
    assert!(!cap_val.to_string().contains(drop_secret));
    let card_id = cap_val["card_id"].as_str().unwrap().to_string();
    assert_eq!(cap_val["key"].as_str(), Some("GEMINI_API_KEY"));
    assert_eq!(cap_val["byte_len"].as_u64(), Some(drop_secret.len() as u64));

    let app = crate::build_app(state.clone(), Arc::new(String::new()));
    let approve_req = Request::builder()
        .method("POST")
        .uri(format!("/api/vault/cards/{card_id}/approve"))
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_string(&VaultApproveCardReq {
                target_project_id: None,
                grant_to_project: None,
            })
            .unwrap(),
        ))
        .unwrap();
    let approve_resp = app.clone().oneshot(approve_req).await.unwrap();
    assert_eq!(approve_resp.status(), StatusCode::OK);
    assert!(!drop_path.exists());

    let mock_store_raw = fs::read_to_string(&store_path).unwrap();
    assert!(mock_store_raw.contains(drop_secret));
    let msgs_json = serde_json::to_string(&store::list_task_messages(&state.db, &task.id).unwrap()).unwrap();
    assert!(!msgs_json.contains(drop_secret));

    let prep2 = state
        .vault_cards
        .tool_prepare_drop(&state, &auth, &json!({}))
        .await;
    let prep2_val = unwrap_tool_json(prep2);
    let drop_id_2 = prep2_val["drop_id"].as_str().unwrap().to_string();
    let drop_path_2 = PathBuf::from(prep2_val["path"].as_str().unwrap());
    fs::write(
        &drop_path_2,
        json!({ "key": "OPENAI_API_KEY", "value": "sk-dismissed-secret-888" }).to_string(),
    )
    .unwrap();
    let cap2 = state
        .vault_cards
        .tool_capture_drop(&state, &auth, &json!({ "drop_id": drop_id_2 }))
        .await;
    let card_id_2 = unwrap_tool_json(cap2)["card_id"]
        .as_str()
        .unwrap()
        .to_string();
    let dismiss_req = Request::builder()
        .method("POST")
        .uri(format!("/api/vault/cards/{card_id_2}/dismiss"))
        .body(Body::empty())
        .unwrap();
    let dismiss_resp = app.oneshot(dismiss_req).await.unwrap();
    assert_eq!(dismiss_resp.status(), StatusCode::OK);
    assert!(!drop_path_2.exists());
    let mock_store_after_dismiss = fs::read_to_string(&store_path).unwrap();
    assert!(!mock_store_after_dismiss.contains("sk-dismissed-secret-888"));

    let bad_drop = state.vault.drops().prepare_drop(&task.id, None).unwrap();
    let bad_path = PathBuf::from(&bad_drop.path);
    fs::write(&bad_path, "raw-secret-value").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bad_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(state
            .vault
            .drops()
            .inspect_drop(&task.id, &bad_drop.drop_id, Some("RAW_KEY"))
            .is_err());
        fs::set_permissions(&bad_path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let inspected_raw = state
        .vault
        .drops()
        .inspect_drop(&task.id, &bad_drop.drop_id, Some("RAW_KEY"))
        .unwrap();
    assert_eq!(inspected_raw.key, "RAW_KEY");
    assert_eq!(inspected_raw.byte_len, "raw-secret-value".len());

    #[cfg(unix)]
    {
        let sym_drop = state.vault.drops().prepare_drop(&task.id, None).unwrap();
        let sym_path = PathBuf::from(&sym_drop.path);
        fs::remove_file(&sym_path).unwrap();
        let outside = tmp.join("outside.txt");
        fs::write(&outside, "SECRET=stolen").unwrap();
        std::os::unix::fs::symlink(&outside, &sym_path).unwrap();
        assert!(state
            .vault
            .drops()
            .inspect_drop(&task.id, &sym_drop.drop_id, None)
            .is_err());
    }

    let cleaned = state.vault.drops().shred_task_drops(&task.id);
    assert!(cleaned >= 1);
    assert!(!bad_path.exists());

    let _ = fs::remove_dir_all(&tmp);
}

const FAKE_TOKEN: &str = "0.fake-bws-token";

fn vault_state(tmp: &Path) -> (AppState, PathBuf) {
    let (mock_bws, store_path) = create_mock_bws(tmp, FAKE_TOKEN);
    let db = Database::open(tmp).unwrap();
    let agents = AgentRegistry::open(tmp).unwrap();
    let mut state = AppState::new_with_data_dir(db, agents, tmp.to_path_buf(), 0);
    state.vault = Arc::new(VaultBroker::open_with_bws(
        tmp,
        state.mcp.secrets().clone(),
        Some(mock_bws),
    ));
    state
        .vault
        .save_config(VaultConfigUpdateReq {
            bws_access_token: Some(FAKE_TOKEN.to_string()),
            default_project_id: Some("bws-proj-1".to_string()),
        })
        .unwrap();
    (state, store_path)
}

fn set_mock_flag(store_path: &Path, flag: &str, on: bool) {
    let mut data: Value = serde_json::from_str(&fs::read_to_string(store_path).unwrap()).unwrap();
    data[flag] = json!(on);
    fs::write(store_path, data.to_string()).unwrap();
}

fn mock_secret_count(store_path: &Path) -> usize {
    let data: Value = serde_json::from_str(&fs::read_to_string(store_path).unwrap()).unwrap();
    data["secrets"].as_array().unwrap().len()
}

async fn capture_fake_drop(state: &AppState, task_id: &str, key: &str) -> (String, PathBuf) {
    let auth = AuthContext::AgentSession(state.session_tokens.mint(task_id, "claude", "/tmp"));
    let prepared = unwrap_tool_json(
        state
            .vault_cards
            .tool_prepare_drop(state, &auth, &json!({}))
            .await,
    );
    let path = PathBuf::from(prepared["path"].as_str().unwrap());
    fs::write(&path, format!("{key}=fake-drop-value\n")).unwrap();
    let captured = unwrap_tool_json(
        state
            .vault_cards
            .tool_capture_drop(state, &auth, &json!({ "drop_id": prepared["drop_id"] }))
            .await,
    );
    (captured["card_id"].as_str().unwrap().to_string(), path)
}

fn task_with_keys(state: &AppState, keys: &[&str]) -> OrchTask {
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Use keys".into(),
            goal: "Use keys".into(),
            ..Default::default()
        },
    )
    .unwrap();
    for key in keys {
        store::add_task_vault_secret_key(&state.db, &task.id, key).unwrap();
    }
    store::get_task(&state.db, &task.id).unwrap().unwrap()
}

fn approve_req() -> VaultApproveCardReq {
    VaultApproveCardReq {
        target_project_id: None,
        grant_to_project: None,
    }
}

#[tokio::test]
async fn failed_store_keeps_drop_file_until_a_retry_succeeds() {
    let tmp = make_temp_dir("roger-vault-retry");
    let (state, store_path) = vault_state(&tmp);
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Provision key".into(),
            goal: "Provision key".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let (card_id, drop_path) = capture_fake_drop(&state, &task.id, "DEMO_API_KEY").await;

    set_mock_flag(&store_path, "fail_secret_create", true);
    let err = state
        .vault_cards
        .approve_card(&state, &card_id, approve_req())
        .await
        .unwrap_err();
    assert!(!err.message().contains("fake-drop-value"));
    assert!(!err.message().contains(FAKE_TOKEN));
    assert!(drop_path.exists());
    assert_eq!(state.vault_cards.list_pending().len(), 1);

    set_mock_flag(&store_path, "fail_secret_create", false);
    let (first, second) = tokio::join!(
        state
            .vault_cards
            .approve_card(&state, &card_id, approve_req()),
        state
            .vault_cards
            .approve_card(&state, &card_id, approve_req()),
    );
    assert_eq!(first.unwrap().status, VaultCardStatus::Stored);
    assert!(matches!(second, Err(VaultCardError::Conflict(_))));
    assert_eq!(mock_secret_count(&store_path), 1);
    assert!(!drop_path.exists());

    assert!(matches!(
        state.vault_cards.dismiss_card(&state, &card_id).await,
        Err(VaultCardError::Conflict(_))
    ));

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn card_counts_as_stored_when_the_drop_file_cannot_be_removed() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = make_temp_dir("roger-vault-shred-fail");
    let (state, _) = vault_state(&tmp);
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Provision key".into(),
            goal: "Provision key".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let (card_id, drop_path) = capture_fake_drop(&state, &task.id, "DEMO_API_KEY").await;
    let drop_dir = drop_path.parent().unwrap();

    fs::set_permissions(drop_dir, fs::Permissions::from_mode(0o500)).unwrap();
    let card = state
        .vault_cards
        .approve_card(&state, &card_id, approve_req())
        .await;
    fs::set_permissions(drop_dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(card.unwrap().status, VaultCardStatus::Stored);

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn unreadable_bitwarden_names_missing_keys_in_the_turn_note() {
    let tmp = make_temp_dir("roger-vault-missing");
    let (state, store_path) = vault_state(&tmp);
    state
        .vault
        .store_secret("DEMO_API_KEY", "fake-stored-value", None, None)
        .await
        .unwrap();
    let task = task_with_keys(&state, &["DEMO_API_KEY", "ABSENT_API_KEY"]);

    let (env, note) = resolve_turn_secrets(&state, &task, None).await;
    assert_eq!(env.len(), 1);
    let note = note.unwrap();
    assert!(note.contains("ABSENT_API_KEY"));
    assert!(!note.contains("DEMO_API_KEY"));

    set_mock_flag(&store_path, "fail_secret_list", true);
    let resolved = state
        .vault
        .resolve_env_for_keys(&task.vault_secret_keys, None)
        .await;
    assert!(resolved.env.is_empty());
    assert_eq!(resolved.missing, task.vault_secret_keys);
    assert!(resolved.reason.unwrap().contains("bws unreachable"));

    let (env, note) = resolve_turn_secrets(&state, &task, None).await;
    assert!(env.is_empty());
    let note = note.unwrap();
    assert!(note.contains("DEMO_API_KEY, ABSENT_API_KEY"));
    assert!(note.contains("NOT set"));
    assert!(!note.contains(FAKE_TOKEN));
    assert!(!note.contains("fake-stored-value"));

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn failed_lookup_does_not_create_a_duplicate_secret() {
    let tmp = make_temp_dir("roger-vault-lookup");
    let (state, store_path) = vault_state(&tmp);
    state
        .vault
        .store_secret("DEMO_API_KEY", "fake-first-value", None, None)
        .await
        .unwrap();

    set_mock_flag(&store_path, "fail_secret_list", true);
    let err = state
        .vault
        .store_secret("DEMO_API_KEY", "fake-second-value", None, None)
        .await
        .unwrap_err();
    assert!(err.contains("bws unreachable"), "{err}");
    assert!(!err.contains("fake-second-value"));
    assert_eq!(mock_secret_count(&store_path), 1);

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn hanging_bws_times_out() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = make_temp_dir("roger-vault-hang");
    let script = tmp.join("hanging-bws");
    fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let mut broker = VaultBroker::open_with_bws(&tmp, SecretStore::open(&tmp), Some(script));
    broker.set_bws_timeout(Duration::from_millis(200));
    broker
        .save_config(VaultConfigUpdateReq {
            bws_access_token: Some(FAKE_TOKEN.to_string()),
            default_project_id: None,
        })
        .unwrap();

    let started = Instant::now();
    let tested = broker.test_connection().await;
    assert!(!tested.ok);
    assert!(tested.error.unwrap().contains("timed out"));
    let resolved = broker
        .resolve_env_for_keys(&["DEMO_API_KEY".to_string()], None)
        .await;
    assert_eq!(resolved.missing, ["DEMO_API_KEY"]);
    assert!(started.elapsed() < Duration::from_secs(5));

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn unencrypted_worker_gets_no_secrets_and_no_drop_read() {
    let tmp = make_temp_dir("roger-vault-plaintext-worker");
    let (state, store_path) = vault_state(&tmp);
    state
        .vault
        .store_secret("DEMO_API_KEY", "fake-stored-value", None, None)
        .await
        .unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    state
        .db
        .insert_worker_node(&WorkerNodeRecord {
            id: "node_plain".into(),
            worker_id: None,
            moved_to_hub: None,
            name: "Plain Box".into(),
            tailscale_url: "http://192.168.1.50:47822".into(),
            token_secret_key: "worker/node_plain".into(),
            enabled: true,
            auto_sync_configs: false,
            no_project_work: false,
            routing_priority: 0,
            max_slots_override: None,
            status: Default::default(),
            capabilities: Default::default(),
            telemetry: Default::default(),
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: None,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        })
        .unwrap();
    let task = task_with_keys(&state, &["DEMO_API_KEY"]);

    let (acp_tx, _acp_rx) = tokio::sync::mpsc::channel(4);
    let (_cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let err = state
        .workers
        .execute_remote_turn(
            state.clone(),
            task.clone(),
            "run_1".into(),
            "node_plain".into(),
            "go".into(),
            String::new(),
            acp_tx,
            cancel_rx,
        )
        .await
        .unwrap_err();
    assert!(err.contains("Plain Box") && err.contains("unencrypted"), "{err}");
    assert!(!err.contains("fake-stored-value"));

    let (card_id, _) = capture_fake_drop(&state, &task.id, "OTHER_API_KEY").await;
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            node_id: Some(Some("node_plain".into())),
            ..Default::default()
        },
    )
    .unwrap();
    let err = state
        .vault_cards
        .approve_card(&state, &card_id, approve_req())
        .await
        .unwrap_err();
    assert!(err.message().contains("Plain Box"), "{}", err.message());
    assert!(err.message().contains("unencrypted"));
    assert_eq!(mock_secret_count(&store_path), 1);

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn a_stored_key_is_reused_or_allowed_instead_of_pasted_again() {
    let tmp = make_temp_dir("roger-vault-reuse");
    let (state, store_path) = vault_state(&tmp);
    state
        .vault
        .store_secret("DEMO_API_KEY", "fake-stored-value", None, None)
        .await
        .unwrap();
    let task = task_with_keys(&state, &[]);
    let auth = AuthContext::AgentSession(state.session_tokens.mint(&task.id, "claude", "/tmp"));
    let ask = |args: Value| {
        let (state, auth) = (&state, &auth);
        async move {
            unwrap_tool_json(state.vault_cards.tool_request_secret(state, auth, &args).await)
        }
    };

    let asked = ask(json!({ "key": "DEMO_API_KEY" })).await;
    let card = state.vault_cards.list_pending().remove(0);
    assert_eq!(card.id, asked["card_id"]);
    assert_eq!(card.kind, VaultCardKind::AllowStored);
    let (env, _) = resolve_turn_secrets(&state, &task, None).await;
    assert!(env.is_empty(), "nothing is given before Allow");

    let allowed = state
        .vault_cards
        .approve_card(&state, &card.id, approve_req())
        .await
        .unwrap();
    assert_eq!(allowed.status, VaultCardStatus::Stored);
    let task = store::get_task(&state.db, &task.id).unwrap().unwrap();
    let (env, note) = resolve_turn_secrets(&state, &task, None).await;
    assert!(env.contains_key("DEMO_API_KEY") && note.is_none());
    assert_eq!(mock_secret_count(&store_path), 1);

    let again = ask(json!({ "key": "DEMO_API_KEY" })).await;
    assert_eq!(again["status"], "available");
    assert!(!again.to_string().contains("fake-stored-value"));
    assert!(state.vault_cards.list_pending().is_empty());

    ask(json!({ "key": "DEMO_API_KEY", "replace": true })).await;
    ask(json!({ "key": "OTHER_API_KEY" })).await;
    set_mock_flag(&store_path, "fail_secret_list", true);
    ask(json!({ "key": "THIRD_API_KEY" })).await;
    let pending = state.vault_cards.list_pending();
    assert_eq!(pending.len(), 3);
    assert!(pending.iter().all(|c| c.kind == VaultCardKind::RequestSecret));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_named_key_file_may_hold_any_text() {
    for (raw, value) in [
        ("QUJDREVG=\n", "QUJDREVG="),
        ("BW_SESSION=abc==\n", "abc=="),
        ("export BW_SESSION='abc'", "abc"),
        ("{\"BW_SESSION\":\"abc\"}", "abc"),
        ("{\"key\":\"OTHER\",\"value\":\"x\"}", "{\"key\":\"OTHER\",\"value\":\"x\"}"),
    ] {
        let (key, read) = drops::parse_drop_payload(raw, Some("BW_SESSION")).unwrap();
        assert_eq!((key.as_str(), read.as_str()), ("BW_SESSION", value));
    }
    assert!(drops::parse_drop_payload("BW_SESSION=", Some("BW_SESSION")).is_err());
    assert!(drops::parse_drop_payload("BW_SESSION=abc", None).is_err());
}

struct Api {
    app: axum::Router,
    seen: std::sync::Mutex<String>,
}

impl Api {
    fn new(state: &AppState) -> Self {
        Self {
            app: crate::build_app(state.clone(), Arc::new(String::new())),
            seen: Default::default(),
        }
    }

    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let json = body_json(response).await;
        self.seen.lock().unwrap().push_str(&json.to_string());
        (status, json)
    }

    async fn list(&self, project: &str) -> ProjectSecrets {
        let uri = format!("/api/projects/{project}/secrets");
        let (status, json) = self.call("GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        serde_json::from_value(json).unwrap()
    }

    async fn put(&self, project: &str, key: &str, body: Value) -> (StatusCode, Value) {
        let uri = format!("/api/projects/{project}/secrets/{key}");
        self.call("PUT", &uri, Some(body)).await
    }

    async fn delete(&self, project: &str, key: &str) -> StatusCode {
        let uri = format!("/api/projects/{project}/secrets/{key}");
        self.call("DELETE", &uri, None).await.0
    }

    fn assert_never_showed(&self, values: &[&str]) {
        let seen = self.seen.lock().unwrap();
        for value in values {
            assert!(!seen.contains(value), "a response showed {value}");
        }
    }
}

fn new_project(state: &AppState, name: &str, bitwarden: Option<&str>) -> String {
    state
        .db
        .create_project(CreateProjectReq {
            name: name.into(),
            vault_project_id: bitwarden.map(str::to_string),
            ..Default::default()
        })
        .unwrap()
        .id
}

fn project(state: &AppState, id: &str) -> Project {
    state.db.get_project(id).unwrap().unwrap()
}

fn project_task(state: &AppState, project_id: &str) -> OrchTask {
    store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Use keys".into(),
            goal: "Use keys".into(),
            project_id: Some(project_id.to_string()),
            ..Default::default()
        },
    )
    .unwrap()
}

async fn turn_env(state: &AppState, project_id: &str) -> BTreeMap<String, String> {
    let task = project_task(state, project_id);
    resolve_turn_secrets(state, &task, Some(&project(state, project_id)))
        .await
        .0
}

fn set_local(state: &AppState, key: &str, value: &str) {
    state
        .mcp
        .secrets()
        .set(&format!("{LOCAL_SECRET_PREFIX}{key}"), value)
        .unwrap();
}

fn local(state: &AppState, key: &str) -> Option<String> {
    state
        .mcp
        .secrets()
        .get(&format!("{LOCAL_SECRET_PREFIX}{key}"))
        .unwrap()
}

fn add_mock_secret(store_path: &Path, key: &str, value: &str, bitwarden_project: &str) {
    let mut data: Value = serde_json::from_str(&fs::read_to_string(store_path).unwrap()).unwrap();
    let secrets = data["secrets"].as_array_mut().unwrap();
    let id = format!("added-{}", secrets.len());
    secrets.push(json!({ "id": id, "key": key, "value": value, "projectId": bitwarden_project }));
    fs::write(store_path, data.to_string()).unwrap();
}

async fn ask_for_secret(state: &AppState, task_id: &str, args: Value) -> String {
    let auth = AuthContext::AgentSession(state.session_tokens.mint(task_id, "claude", "/tmp"));
    let asked = unwrap_tool_json(
        state
            .vault_cards
            .tool_request_secret(state, &auth, &args)
            .await,
    );
    asked["card_id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn two_projects_get_their_own_bitwarden_value_for_one_name() {
    let tmp = make_temp_dir("roger-vault-two-projects");
    let (state, _) = vault_state(&tmp);
    let api = Api::new(&state);
    let dev = new_project(&state, "Dev app", None);
    let prod = new_project(&state, "Prod app", Some("bws-proj-2"));

    let (status, saved) = api
        .put(
            &dev,
            "DEMO_API_KEY",
            json!({ "value": "  fake-dev-value\n", "bitwarden_project_id": "bws-proj-1" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        saved,
        json!({ "key": "DEMO_API_KEY", "source": "bitwarden" })
    );
    let (status, saved) = api
        .put(&prod, "DEMO_API_KEY", json!({ "value": "fake-prod-value" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    assert_eq!(
        project(&state, &dev).vault_project_id.as_deref(),
        Some("bws-proj-1")
    );
    assert_eq!(
        turn_env(&state, &dev).await["DEMO_API_KEY"],
        "fake-dev-value"
    );
    assert_eq!(
        turn_env(&state, &prod).await["DEMO_API_KEY"],
        "fake-prod-value"
    );
    api.assert_never_showed(&["fake-dev-value", "fake-prod-value", FAKE_TOKEN]);

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn without_bitwarden_no_route_or_card_saves_a_value() {
    let tmp = make_temp_dir("roger-vault-no-bitwarden");
    let (state, store_path) = vault_state(&tmp);
    state.vault.clear_config().unwrap();
    let api = Api::new(&state);
    let app_project = new_project(&state, "App", None);

    let (status, refused) = api
        .put(
            &app_project,
            "DEMO_API_KEY",
            json!({ "value": "fake-route-value", "bitwarden_project_id": "bws-proj-1" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("Connect Bitwarden in Settings → Integrations"));
    let listed = api.list(&app_project).await;
    assert_eq!(listed.vault, VaultState::NotConnected);
    assert!(project(&state, &app_project).vault_project_id.is_none());
    assert!(project(&state, &app_project).vault_secret_keys.is_empty());

    let task = project_task(&state, &app_project);
    let card_id = ask_for_secret(
        &state,
        &task.id,
        json!({ "key": "DEMO_API_KEY", "grant_to_project": true }),
    )
    .await;
    let (status, refused) = api
        .call(
            "POST",
            &format!("/api/vault/cards/{card_id}/submit"),
            Some(json!({ "value": "fake-card-value" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("Connect Bitwarden"));
    let card = state.vault_cards.list_pending().remove(0);
    assert!(card.error.unwrap().contains("Connect Bitwarden"));

    let (drop_card, drop_path) = capture_fake_drop(&state, &task.id, "OTHER_API_KEY").await;
    let err = state
        .vault_cards
        .approve_card(&state, &drop_card, approve_req())
        .await
        .unwrap_err();
    assert!(err.message().contains("Connect Bitwarden"));
    assert!(drop_path.exists());
    assert_eq!(state.vault_cards.list_pending().len(), 2);

    assert_eq!(state.vault.status().local_fallback_count, 0);
    assert_eq!(mock_secret_count(&store_path), 0);
    assert!(project(&state, &app_project).vault_secret_keys.is_empty());

    set_local(&state, "OLD_API_KEY", "fake-old-value");
    let task = task_with_keys(&state, &["OLD_API_KEY"]);
    let (env, _) = resolve_turn_secrets(&state, &task, None).await;
    assert_eq!(env["OLD_API_KEY"], "fake-old-value");
    api.assert_never_showed(&["fake-route-value", "fake-card-value", "fake-old-value"]);

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn a_project_key_is_added_allowed_replaced_and_removed() {
    let tmp = make_temp_dir("roger-vault-project-keys");
    let (state, store_path) = vault_state(&tmp);
    let api = Api::new(&state);
    let first = new_project(&state, "First", Some("bws-proj-1"));
    let second = new_project(&state, "Second", None);
    add_mock_secret(
        &store_path,
        "SPARE_API_KEY",
        "fake-spare-value",
        "bws-proj-1",
    );
    add_mock_secret(
        &store_path,
        "LINEAR_API_KEY",
        "fake-linear-value",
        "bws-proj-1",
    );

    let body = json!({ "value": "fake-first-value" });
    assert_eq!(
        api.put(&first, "DEMO_API_KEY", body).await.0,
        StatusCode::OK
    );
    let (status, refused) = api
        .put(
            &first,
            "DEMO_API_KEY",
            json!({ "value": "fake-second-value" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["error"], "DEMO_API_KEY is already in Bitwarden.");
    assert_eq!(
        turn_env(&state, &first).await["DEMO_API_KEY"],
        "fake-first-value"
    );

    let body = json!({ "value": "fake-second-value", "replace": true });
    assert_eq!(
        api.put(&first, "DEMO_API_KEY", body).await.0,
        StatusCode::OK
    );
    assert_eq!(
        turn_env(&state, &first).await["DEMO_API_KEY"],
        "fake-second-value"
    );
    assert_eq!(mock_secret_count(&store_path), 3);

    let (status, refused) = api.put(&second, "DEMO_API_KEY", json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "Choose a Bitwarden project first.");
    let link = json!({ "bitwarden_project_id": "bws-proj-1" });
    let (status, refused) = api.put(&second, "ABSENT_API_KEY", link.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(project(&state, &second).vault_project_id.is_none());

    let unlinked = api.list(&second).await;
    assert_eq!(unlinked.vault, VaultState::NotLinked);
    assert!(unlinked.available.is_empty());

    assert_eq!(
        api.put(&second, "DEMO_API_KEY", link).await.0,
        StatusCode::OK
    );
    assert_eq!(
        turn_env(&state, &second).await["DEMO_API_KEY"],
        "fake-second-value"
    );

    let empty = json!({ "value": "  \n" });
    assert_eq!(
        api.put(&first, "BLANK_API_KEY", empty).await.0,
        StatusCode::BAD_REQUEST
    );
    for (key, hint) in [
        ("LINEAR_API_KEY", "Settings → Integrations"),
        ("SLACK_BOT_TOKEN", "Settings → Integrations"),
        ("ANTHROPIC_API_KEY", "paid API billing"),
        ("ANTHROPIC_AUTH_TOKEN", "paid API billing"),
        ("PATH", "reserved"),
    ] {
        let (status, refused) = api
            .put(&first, key, json!({ "value": "fake-x-value" }))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            refused["error"].as_str().unwrap().contains(hint),
            "{refused}"
        );
    }
    let missing = api.put(
        "proj-none",
        "DEMO_API_KEY",
        json!({ "value": "fake-x-value" }),
    );
    assert_eq!(missing.await.0, StatusCode::NOT_FOUND);
    let (status, _) = api
        .call("GET", "/api/projects/proj-none/secrets", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    state
        .db
        .add_project_vault_key(&first, "GONE_API_KEY", None)
        .unwrap();
    set_local(&state, "OLD_API_KEY", "fake-old-value");
    assert_eq!(
        api.put(&first, "OLD_API_KEY", json!({})).await.1["source"],
        "this_machine"
    );
    let listed = api.list(&first).await;
    assert_eq!(listed.vault, VaultState::Ready);
    assert_eq!(
        listed
            .secrets
            .iter()
            .map(|s| (s.key.as_str(), s.source))
            .collect::<Vec<_>>(),
        [
            ("DEMO_API_KEY", ProjectSecretSource::Bitwarden),
            ("GONE_API_KEY", ProjectSecretSource::Missing),
            ("OLD_API_KEY", ProjectSecretSource::ThisMachine),
        ]
    );
    assert_eq!(listed.available, ["SPARE_API_KEY"]);

    let thread = project_task(&state, &first);
    let elsewhere = project_task(&state, &second);
    for task in [&thread, &elsewhere] {
        store::add_task_vault_secret_key(&state.db, &task.id, "DEMO_API_KEY").unwrap();
    }
    assert_eq!(api.delete(&first, "DEMO_API_KEY").await, StatusCode::OK);
    assert_eq!(api.delete(&first, "DEMO_API_KEY").await, StatusCode::OK);
    assert!(!project(&state, &first)
        .vault_secret_keys
        .contains(&"DEMO_API_KEY".to_string()));
    let keys_of = |id: &str| {
        store::get_task(&state.db, id)
            .unwrap()
            .unwrap()
            .vault_secret_keys
    };
    assert!(keys_of(&thread.id).is_empty());
    assert_eq!(keys_of(&elsewhere.id), ["DEMO_API_KEY"]);
    assert_eq!(project(&state, &second).vault_secret_keys, ["DEMO_API_KEY"]);
    assert_eq!(mock_secret_count(&store_path), 3);

    api.assert_never_showed(&[
        "fake-first-value",
        "fake-second-value",
        "fake-spare-value",
        "fake-old-value",
        FAKE_TOKEN,
    ]);

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn a_name_bitwarden_holds_twice_is_neither_saved_nor_allowed() {
    let tmp = make_temp_dir("roger-vault-duplicate");
    let (state, store_path) = vault_state(&tmp);
    let api = Api::new(&state);
    let app_project = new_project(&state, "App", Some("bws-proj-1"));
    add_mock_secret(&store_path, "DEMO_API_KEY", "fake-one-value", "bws-proj-1");
    let task = project_task(&state, &app_project);
    let allow_card = ask_for_secret(&state, &task.id, json!({ "key": "DEMO_API_KEY" })).await;
    add_mock_secret(&store_path, "DEMO_API_KEY", "fake-two-value", "bws-proj-1");

    for body in [
        json!({ "value": "fake-new-value", "replace": true }),
        json!({ "value": "fake-new-value" }),
        json!({}),
    ] {
        let (status, refused) = api.put(&app_project, "DEMO_API_KEY", body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(refused["error"].as_str().unwrap().contains("in Bitwarden"));
    }
    let err = state
        .vault_cards
        .approve_card(&state, &allow_card, approve_req())
        .await
        .unwrap_err();
    assert!(err.message().contains("more than one"), "{}", err.message());
    assert_eq!(state.vault_cards.list_pending().len(), 1);
    let task = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert!(task.vault_secret_keys.is_empty());
    assert!(project(&state, &app_project).vault_secret_keys.is_empty());
    assert_eq!(mock_secret_count(&store_path), 2);
    api.assert_never_showed(&["fake-one-value", "fake-two-value", "fake-new-value"]);

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn a_local_value_goes_only_after_bitwarden_confirms_and_nobody_else_uses_it() {
    let tmp = make_temp_dir("roger-vault-local-cleanup");
    let (state, store_path) = vault_state(&tmp);
    let api = Api::new(&state);
    let mine = new_project(&state, "Mine", None);
    let other = new_project(&state, "Other", None);
    set_local(&state, "DEMO_API_KEY", "fake-local-value");
    state
        .db
        .add_project_vault_key(&other, "DEMO_API_KEY", None)
        .unwrap();
    let body = json!({ "value": "fake-new-value", "bitwarden_project_id": "bws-proj-2" });

    set_mock_flag(&store_path, "echo_secret_create", true);
    let mut events = state.events.subscribe();
    let (status, failed) = api.put(&mine, "DEMO_API_KEY", body.clone()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{failed}");
    assert!(failed["error"].as_str().unwrap().contains("[REDACTED]"));
    assert_eq!(
        local(&state, "DEMO_API_KEY").as_deref(),
        Some("fake-local-value")
    );
    assert!(project(&state, &mine).vault_project_id.is_none());
    assert!(project(&state, &mine).vault_secret_keys.is_empty());
    set_mock_flag(&store_path, "echo_secret_create", false);

    assert_eq!(api.put(&mine, "DEMO_API_KEY", body).await.0, StatusCode::OK);
    assert_eq!(
        local(&state, "DEMO_API_KEY").as_deref(),
        Some("fake-local-value")
    );

    assert_eq!(api.delete(&other, "DEMO_API_KEY").await, StatusCode::OK);
    let body = json!({ "value": "fake-newer-value", "replace": true });
    assert_eq!(api.put(&mine, "DEMO_API_KEY", body).await.0, StatusCode::OK);
    assert_eq!(local(&state, "DEMO_API_KEY"), None);

    set_local(&state, "CARD_API_KEY", "fake-card-local-value");
    let task = project_task(&state, &mine);
    let card_id = ask_for_secret(
        &state,
        &task.id,
        json!({ "key": "CARD_API_KEY", "replace": true, "grant_to_project": true }),
    )
    .await;
    let (status, stored) = api
        .call(
            "POST",
            &format!("/api/vault/cards/{card_id}/submit"),
            Some(json!({ "value": "fake-card-value" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(local(&state, "CARD_API_KEY"), None);
    assert_eq!(
        turn_env(&state, &mine).await["CARD_API_KEY"],
        "fake-card-value"
    );

    set_mock_flag(&store_path, "fail_secret_list", true);
    let listed = api.list(&mine).await;
    assert_eq!(listed.vault, VaultState::Unreachable);
    assert!(listed.error.unwrap().contains("bws unreachable"));
    assert!(listed
        .secrets
        .iter()
        .all(|s| s.source == ProjectSecretSource::Unknown));

    let secrets = [
        "fake-local-value",
        "fake-new-value",
        "fake-newer-value",
        "fake-card-value",
        "fake-card-local-value",
        FAKE_TOKEN,
    ];
    api.assert_never_showed(&secrets);
    let mut recorded = serde_json::to_string(
        &crate::coordination::orchestrator::store::list_events(&state.db, 500).unwrap(),
    )
    .unwrap();
    while let Ok(event) = events.try_recv() {
        recorded.push_str(&serde_json::to_string(&event).unwrap());
    }
    recorded.push_str(&fs::read_to_string(tmp.join("vault_cards.json")).unwrap());
    recorded.push_str(&format!(
        "{:?}",
        PutProjectSecretReq {
            value: Some("fake-new-value".into()),
            ..Default::default()
        }
    ));
    for secret in secrets {
        assert!(!recorded.contains(secret), "recorded {secret}");
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn a_local_value_stays_while_a_thread_elsewhere_still_reads_it() {
    let tmp = make_temp_dir("roger-vault-local-held");
    let (state, _) = vault_state(&tmp);
    let api = Api::new(&state);
    let mine = new_project(&state, "Mine", Some("bws-proj-1"));
    let other = new_project(&state, "Other", None);

    set_local(&state, "DEMO_API_KEY", "fake-local-value");
    let elsewhere = project_task(&state, &other);
    store::add_task_vault_secret_key(&state.db, &elsewhere.id, "DEMO_API_KEY").unwrap();
    let body = json!({ "value": "fake-new-value" });
    assert_eq!(api.put(&mine, "DEMO_API_KEY", body).await.0, StatusCode::OK);
    assert_eq!(
        local(&state, "DEMO_API_KEY").as_deref(),
        Some("fake-local-value")
    );

    set_local(&state, "CARD_API_KEY", "fake-card-local-value");
    let task = project_task(&state, &mine);
    let card_id = ask_for_secret(
        &state,
        &task.id,
        json!({ "key": "CARD_API_KEY", "replace": true, "target_project_id": "bws-proj-2" }),
    )
    .await;
    let (status, stored) = api
        .call(
            "POST",
            &format!("/api/vault/cards/{card_id}/submit"),
            Some(json!({ "value": "fake-card-value" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(
        local(&state, "CARD_API_KEY").as_deref(),
        Some("fake-card-local-value")
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn agents_are_refused_on_every_project_secret_route() {
    let tmp = make_temp_dir("roger-vault-agent-routes");
    let (state, store_path) = vault_state(&tmp);
    let app_project = new_project(&state, "App", Some("bws-proj-1"));
    state
        .db
        .add_project_vault_key(&app_project, "DEMO_API_KEY", None)
        .unwrap();
    let task = project_task(&state, &app_project);
    let token = state.session_tokens.mint(&task.id, "claude", "/tmp").token;
    let app = crate::build_app(state.clone(), Arc::new(String::new()));
    let list = format!("/api/projects/{app_project}/secrets");
    for (method, uri) in [
        ("GET", list.clone()),
        ("PUT", format!("{list}/OTHER_API_KEY")),
        ("DELETE", format!("{list}/DEMO_API_KEY")),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(r#"{"value":"fake-agent-value"}"#))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method}");
    }
    assert_eq!(mock_secret_count(&store_path), 0);
    assert_eq!(
        project(&state, &app_project).vault_secret_keys,
        ["DEMO_API_KEY"]
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn editing_a_project_keeps_the_keys_added_to_it() {
    let tmp = make_temp_dir("roger-vault-patch-project");
    let (state, _) = vault_state(&tmp);
    let api = Api::new(&state);
    let app_project = new_project(&state, "App", None);
    let body = json!({ "value": "fake-stored-value", "bitwarden_project_id": "bws-proj-2" });
    assert_eq!(
        api.put(&app_project, "DEMO_API_KEY", body).await.0,
        StatusCode::OK
    );

    let (status, patched) = api
        .call(
            "PATCH",
            &format!("/api/projects/{app_project}"),
            Some(json!({ "description": "Edited" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["vault_secret_keys"], json!(["DEMO_API_KEY"]));
    assert_eq!(patched["vault_project_id"], "bws-proj-2");

    let _ = fs::remove_dir_all(&tmp);
}
