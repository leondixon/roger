mod artifacts;
mod chats;
pub mod commands;
mod common;
mod decisions;
mod events;
mod files;
mod hub;
mod integrations;
mod mcp;
mod merge;
mod projects;
mod providers;
mod review;
mod runs;
mod settings;
mod snapshot;
mod standalone_chats;
mod tasks;
mod workers;

pub use artifacts::*;
pub use chats::*;
pub use commands::*;
pub use common::*;
pub use decisions::*;
pub use events::*;
pub use files::*;
pub use hub::*;
pub use integrations::*;
pub use mcp::*;
pub use merge::*;
pub use projects::*;
pub use providers::*;
pub use review::*;
pub use runs::*;
pub use settings::*;
pub use snapshot::*;
pub use standalone_chats::*;
pub use tasks::*;
pub use workers::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn parses_real_orchestrator_ws_envelope() {
        let raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_created",
                "task": {
                    "id": "otask_1",
                    "ticket_number": 42,
                    "title": "Build native renderer",
                    "goal": "Ship wgpu UI",
                    "status": "running",
                    "autonomy_mode": "full",
                    "node_id": "node_m3",
                    "node_name": "Mac Studio"
                }
            }
        }"#;
        let ev: ServerEvent = serde_json::from_str(raw).unwrap();
        match ev {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated { task }) => {
                assert_eq!(task.id, "otask_1");
                assert_eq!(task.ticket_number, 42);
                assert_eq!(task.status, OrchTaskStatus::Running);
                assert_eq!(task.autonomy_mode, AutonomyMode::Full);
                assert_eq!(task.node_name.as_deref(), Some("Mac Studio"));
            }
            other => panic!("unexpected event: {:?}", other),
        }
    }

    #[test]
    fn parses_compute_permission_settings_and_workers_ws_events() {
        let compute_raw = r#"{
            "type": "system:compute_updated",
            "payload": {
                "cpu_pct": 24.5,
                "gpu_pct": 12.0,
                "ram_pct": 58.2,
                "ram_used_gb": 27.9,
                "ram_total_gb": 48.0,
                "active_tasks": 2,
                "queued_tasks": 1,
                "max_cpu_pct": 90,
                "max_gpu_pct": 85,
                "max_ram_pct": 85,
                "max_concurrent_tasks": 4,
                "caps_enabled": true,
                "queue_paused": false,
                "throttled": false,
                "sampled_at": "2026-12-26T10:00:00Z"
            }
        }"#;
        let ev: ServerEvent = serde_json::from_str(compute_raw).unwrap();
        match ev {
            ServerEvent::SystemComputeUpdated(snap) => {
                assert_eq!(snap.active_tasks, 2);
                assert_eq!(snap.max_concurrent_tasks, 4);
                assert_eq!(snap.gpu_pct, Some(12.0));
            }
            other => panic!("unexpected: {:?}", other),
        }

        let perm_raw = r#"{
            "type": "permission:requested",
            "payload": {
                "id": "perm_1",
                "chat_id": "chat_1",
                "agent_id": "claude",
                "tool_call_id": "tc_1",
                "title": "Run cargo test",
                "kind": "bash",
                "options": [
                    {"option_id": "allow_once", "name": "Allow once", "kind": "allow_once"},
                    {"option_id": "reject_once", "name": "Deny", "kind": "reject_once"}
                ],
                "created_at": "2026-12-26T10:00:00Z"
            }
        }"#;
        let pev: ServerEvent = serde_json::from_str(perm_raw).unwrap();
        match pev {
            ServerEvent::PermissionRequested(req) => {
                assert_eq!(req.id, "perm_1");
                assert_eq!(req.options.len(), 2);
            }
            other => panic!("unexpected: {:?}", other),
        }

        let workers_raw = r#"{
            "type": "workers:updated",
            "payload": {
                "workers": [{"id": "w1", "name": "Mac Mini", "enabled": true, "config_in_sync": true}]
            }
        }"#;
        let wev: ServerEvent = serde_json::from_str(workers_raw).unwrap();
        match wev {
            ServerEvent::WorkersUpdated(workers) => {
                assert_eq!(workers.len(), 1);
                assert_eq!(workers[0].name, "Mac Mini");
            }
            other => panic!("unexpected: {:?}", other),
        }
    }

    #[test]
    fn sanitizes_snapshot_bundle_secrets() {
        let bundle = StateSnapshotBundle {
            schema_version: SNAPSHOT_BUNDLE_SCHEMA_VERSION,
            captured_at: "2026-12-26T11:00:00Z".to_string(),
            settings: Some(AppSettings {
                linear_api_key: "lin_api_secret".to_string(),
                slack_bot_token: "xoxb-secret".to_string(),
                slack_user_token: String::new(),
                theme: "dark".to_string(),
                ..AppSettings::default()
            }),
            ..StateSnapshotBundle::default()
        };
        let sanitized = bundle.sanitized();
        let s = sanitized.settings.unwrap();
        assert_eq!(s.linear_api_key, "[REDACTED]");
        assert_eq!(s.slack_bot_token, "[REDACTED]");
        assert!(s.slack_user_token.is_empty());
        assert_eq!(s.theme, "dark");
    }

    #[test]
    fn tolerates_unknown_server_and_orch_events() {
        let unknown_server = r#"{"type":"future:event","payload":{"x":1}}"#;
        let ev: ServerEvent = serde_json::from_str(unknown_server).unwrap();
        assert!(matches!(ev, ServerEvent::Unknown { .. }));

        let unknown_orch =
            r#"{"type":"orchestrator:event","payload":{"kind":"future_orch_kind","foo":true}}"#;
        let ev2: ServerEvent = serde_json::from_str(unknown_orch).unwrap();
        assert!(matches!(
            ev2,
            ServerEvent::OrchestratorEvent(OrchEvent::Unknown)
        ));
    }

    #[test]
    fn parses_plan_decision_with_anchored_questions() {
        let raw = r#"{
            "id": "odec_1",
            "task_id": "otask_1",
            "kind": "plan",
            "title": "Architecture Plan",
            "summary": "Split workspace",
            "questions": [
                {
                    "id": "q1",
                    "prompt": "Workspace mode?",
                    "section_heading": "Scope",
                    "options": [
                        {"id": "sep", "label": "Separate", "recommended": true}
                    ]
                }
            ]
        }"#;
        let dec: OrchDecision = serde_json::from_str(raw).unwrap();
        assert_eq!(dec.kind, "plan");
        assert_eq!(dec.status, "pending");
        assert_eq!(dec.questions.len(), 1);
        assert!(dec.questions[0].allow_custom);
        assert!(dec.questions[0].options[0].recommended);
    }

    #[test]
    fn standalone_chat_status_and_patch_body_round_trip() {
        let raw = r#"{
            "id": "sc_1",
            "scope": "standalone",
            "title": "Quick question",
            "status": "archived",
            "model_override": "claude::sonnet-high",
            "position": 0
        }"#;
        let chat: OrchStandaloneChat = serde_json::from_str(raw).unwrap();
        assert_eq!(chat.status, OrchStandaloneChatStatus::Archived);
        assert_eq!(chat.model_override.as_deref(), Some("claude::sonnet-high"));

        let clear_model = PatchStandaloneChatBody {
            model_override: Some(None),
            status: Some(OrchStandaloneChatStatus::Open),
            ..PatchStandaloneChatBody::default()
        };
        let encoded = serde_json::to_value(&clear_model).unwrap();
        assert_eq!(encoded.get("model_override"), Some(&Value::Null));
        assert_eq!(encoded.get("status").and_then(Value::as_str), Some("open"));
        assert!(encoded.get("title").is_none());
        assert!(encoded.get("project_id").is_none());

        let decoded: PatchStandaloneChatBody = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, clear_model);
    }

    #[test]
    fn task_status_is_live_and_is_blocked_match_roger() {
        assert!(OrchTaskStatus::Running.is_live());
        assert!(OrchTaskStatus::Testing.is_live());
        assert!(OrchTaskStatus::Shipping.is_live());
        assert!(!OrchTaskStatus::Queued.is_live());
        assert!(!OrchTaskStatus::NeedsDecision.is_live());
        assert!(!OrchTaskStatus::ReadyToShip.is_live());

        let mut task = OrchTask::default();
        assert!(!task.is_blocked());
        task.blocked_by.push(OrchTaskBlocker {
            task_id: "b1".to_string(),
            resolved_at: Some("2026-12-26T10:00:00Z".to_string()),
            ..OrchTaskBlocker::default()
        });
        assert!(!task.is_blocked());
        task.blocked_by.push(OrchTaskBlocker {
            task_id: "b2".to_string(),
            resolved_at: None,
            ..OrchTaskBlocker::default()
        });
        assert!(task.is_blocked());
    }

    #[test]
    fn repoless_helpers_and_spawn_followup_tri_state_round_trip() {
        let mut task = OrchTask::default();
        assert!(task.is_repoless());
        assert!(!task.has_git_context());

        task.project_id = Some("  ".to_string());
        assert!(task.is_repoless());

        task.project_id = Some("proj_1".to_string());
        assert!(!task.is_repoless());
        assert!(task.has_git_context());

        task.project_id = None;
        task.worktree_path = Some("/tmp/wt".to_string());
        assert!(task.has_git_context());

        let repoless_body = SpawnFollowupTaskBody {
            title: Some("Cross-repo research".to_string()),
            prompt: "Compare approaches".to_string(),
            project_id: Some(None),
            source_task_ids: vec!["otask_src_1".to_string()],
            start_in_plan_mode: false,
            ..SpawnFollowupTaskBody::default()
        };
        let repoless_json = serde_json::to_value(&repoless_body).unwrap();
        assert_eq!(repoless_json.get("project_id"), Some(&Value::Null));
        assert_eq!(
            repoless_json["source_task_ids"],
            serde_json::json!(["otask_src_1"])
        );
        let decoded: SpawnFollowupTaskBody = serde_json::from_value(repoless_json).unwrap();
        assert_eq!(decoded.project_id, Some(None));
        assert_eq!(decoded.source_task_ids, vec!["otask_src_1"]);

        let inherit_body = SpawnFollowupTaskBody {
            prompt: "Inherit repo".to_string(),
            ..SpawnFollowupTaskBody::default()
        };
        let inherit_json = serde_json::to_value(&inherit_body).unwrap();
        assert!(inherit_json.get("project_id").is_none());
        let decoded_inherit: SpawnFollowupTaskBody = serde_json::from_value(inherit_json).unwrap();
        assert_eq!(decoded_inherit.project_id, None);

        let target_body = SpawnFollowupTaskBody {
            prompt: "Act in repo".to_string(),
            project_id: Some(Some("proj_abc".to_string())),
            start_in_plan_mode: true,
            ..SpawnFollowupTaskBody::default()
        };
        let target_json = serde_json::to_value(&target_body).unwrap();
        assert_eq!(
            target_json.get("project_id").and_then(Value::as_str),
            Some("proj_abc")
        );
        let decoded_target: SpawnFollowupTaskBody = serde_json::from_value(target_json).unwrap();
        assert_eq!(
            decoded_target.project_id,
            Some(Some("proj_abc".to_string()))
        );

        let action: OrchSuggestedAction = serde_json::from_str(
            r#"{"id":"a1","label":"Fix it","prompt":"Fix","kind":"plan","project_id":"proj_web"}"#,
        )
        .unwrap();
        assert_eq!(action.project_id.as_deref(), Some("proj_web"));

        let parsed_task: OrchTask = serde_json::from_str(
            r#"{"id":"otask_new","source_task_ids":["otask_src_1","otask_src_2"]}"#,
        )
        .unwrap();
        assert_eq!(
            parsed_task.source_task_ids,
            vec!["otask_src_1", "otask_src_2"]
        );
        assert!(parsed_task.is_repoless());
    }

    #[test]
    fn parses_live_roger_orch_event_wire_payloads() {
        // StandaloneChatUpdated uses `side_chat` on the wire (and keeps `chat` alias).
        let sc_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "standalone_chat_updated",
                "side_chat": {
                    "id": "sc_live_1",
                    "scope": "standalone",
                    "title": "Parity check",
                    "status": "archived",
                    "model_override": "claude::sonnet-high",
                    "context_items": [{"id": "ctx_1", "kind": "thread", "ref_id": "otask_1", "title": "Port"}],
                    "position": 1
                }
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(sc_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::StandaloneChatUpdated { side_chat }) => {
                assert_eq!(side_chat.id, "sc_live_1");
                assert_eq!(side_chat.status, OrchStandaloneChatStatus::Archived);
                assert_eq!(side_chat.context_items.len(), 1);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // TaskActivitySummaryUpdated wraps OrchActivitySummary under `summary`.
        let summary_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_activity_summary_updated",
                "summary": {
                    "task_id": "otask_99",
                    "headline": "Porting protocol types",
                    "current_focus": "Fixing WS serde parity",
                    "steps": [{"phase": "Protocol", "summary": "Updated enum", "status": "done"}],
                    "source": "helium",
                    "model": "gemini-helium-medium",
                    "cached": false,
                    "fingerprint": "fp_1",
                    "message_count": 4,
                    "tool_call_count": 7,
                    "updated_at": "2026-12-26T15:00:00Z"
                }
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(summary_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskActivitySummaryUpdated { summary }) => {
                assert_eq!(summary.task_id, "otask_99");
                assert_eq!(summary.headline, "Porting protocol types");
                assert_eq!(
                    summary.current_focus.as_deref(),
                    Some("Fixing WS serde parity")
                );
                assert_eq!(summary.steps.len(), 1);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // PermissionResolved uses `permission_id` + `task_id` + `outcome`.
        let perm_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "permission_resolved",
                "task_id": "otask_99",
                "permission_id": "perm_77",
                "outcome": "allow_once"
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(perm_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::PermissionResolved {
                task_id,
                permission_id,
                outcome,
            }) => {
                assert_eq!(task_id, "otask_99");
                assert_eq!(permission_id, "perm_77");
                assert_eq!(outcome, "allow_once");
            }
            other => panic!("unexpected: {:?}", other),
        }

        // ApprovalResolved wraps `approval: ApprovalRequestRecord`.
        let appr_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "approval_resolved",
                "task_id": "otask_99",
                "approval": {
                    "id": "appr_88",
                    "status": "approved",
                    "summary": "Push branch"
                }
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(appr_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::ApprovalResolved {
                task_id,
                approval,
                ..
            }) => {
                assert_eq!(task_id, "otask_99");
                assert_eq!(approval.id, "appr_88");
            }
            other => panic!("unexpected: {:?}", other),
        }

        // TaskMergeBlocked sends `error` + `blocker`.
        let merge_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_merge_blocked",
                "task_id": "otask_99",
                "title": "Port changes",
                "error": "Uncommitted changes on main",
                "blocker": {"code": "dirty_primary", "summary": "Working tree dirty"}
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(merge_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskMergeBlocked {
                task_id,
                title,
                error,
                blocker,
            }) => {
                assert_eq!(task_id, "otask_99");
                assert_eq!(title, "Port changes");
                assert_eq!(error, "Uncommitted changes on main");
                assert!(blocker.is_some());
            }
            other => panic!("unexpected: {:?}", other),
        }

        // New OrchEvent variants parse without falling back to Unknown.
        for raw in [
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_reply_updated","reply":{"id":"r1"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_reply_progress","task_id":"t1","decision_id":"d1","reply_id":"r1","activity":"Thinking","preview":"..."}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_side_chat_updated","side_chat":{"id":"psc1"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"artifact_side_chat_updated","side_chat":{"id":"asc1"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_explainer_status","task_id":"t1","decision_id":"d1","scope":"review","status":"ready","artifact_id":"a1"}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"mcp_setup_updated","setup_id":"ms1","status":"ready"}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"task_test_run_updated","task_id":"t1","run":{"id":"run1","status":"running"}}}"#,
        ] {
            let ev: ServerEvent = serde_json::from_str(raw).unwrap();
            assert!(
                !matches!(ev, ServerEvent::OrchestratorEvent(OrchEvent::Unknown)),
                "event fell back to Unknown: {raw}"
            );
        }
    }
}
