use super::*;
use crate::app::{AppState, AuthContext};
use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams};
use crate::coordination::orchestrator::types::OrchTaskStatus;
use crate::db::Database;
use crate::mcp::secrets::SecretStore;
use crate::models::CreateProjectReq;
use crate::runtime::acp_manager::AcpTurnRequest;
use crate::runtime::acp_transport::{strip_integration_credentials, STRIPPED_CREDENTIAL_ENV_VARS};
use crate::runtime::agent_registry::AgentRegistry;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use roger_protocol::{
    AppSettings as ProtoAppSettings, StateSnapshotBundle, VaultApproveCardReq, VaultCard,
    VaultCardKind, VaultCardStatus, VaultConfigUpdateReq, VaultSubmitCardReq,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
        .await;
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
        .await;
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
        branch: None,
        history: Vec::new(),
        context_block: String::new(),
        settings: Default::default(),
        attachments_dir: tmp.clone(),
        env_overrides: env2,
        extra_dirs: Vec::new(),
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
