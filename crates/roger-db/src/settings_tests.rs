use super::super::Database;
use roger_backend_models::models::{
    ModelPreset, NodeRoutingMode, PatchSettingsReq, RoutingSlot, TierModelChoice, WorkTypeEntry,
    WorkTypeIndexOverrides,
};
use rusqlite::params;
use std::collections::BTreeMap;
use uuid::Uuid;

#[test]
fn test_settings_ignores_legacy_fields() {
    let db = Database::open_in_memory().unwrap();
    {
        let conn = db.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
            params![r#"{"theme":"Dark","accent":"Blue","cloud_gcp_zone":"us-central1-a","claude_permission_mode":"accept-edits","antigravity_model":"hydrogen"}"#],
        )
        .unwrap();
    }
    let s = db.get_settings().unwrap();
    assert_eq!(s.theme, "Dark");
    assert_eq!(s.accent, "Blue");
    assert_eq!(s.claude_permission_mode, "acceptEdits");
    assert_eq!(s.antigravity_model, "hydrogen");
}

#[test]
fn test_settings_auto_generate_plan_explainer_default_and_patch() {
    let db = Database::open_in_memory().unwrap();
    {
        let conn = db.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
            params![r#"{"theme":"Dark"}"#],
        )
        .unwrap();
    }
    assert!(db.get_settings().unwrap().auto_generate_plan_explainer_video);

    let off = db
        .patch_settings(PatchSettingsReq {
            auto_generate_plan_explainer_video: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert!(!off.auto_generate_plan_explainer_video);
    assert!(!db.get_settings().unwrap().auto_generate_plan_explainer_video);

    let on = db
        .patch_settings(PatchSettingsReq {
            auto_generate_plan_explainer_video: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert!(on.auto_generate_plan_explainer_video);
    assert!(db.get_settings().unwrap().auto_generate_plan_explainer_video);
}

#[test]
fn test_patch_settings_normalizes_turbo_and_acp_permission_modes() {
    let db = Database::open_in_memory().unwrap();
    let patched = db
        .patch_settings(PatchSettingsReq {
            antigravity_permission_mode: Some("turbo".into()),
            claude_permission_mode: Some("turbo".into()),
            acp_permission_mode: Some("turbo".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(patched.antigravity_permission_mode, "bypass");
    assert_eq!(patched.claude_permission_mode, "bypassPermissions");
    assert_eq!(patched.acp_permission_mode, "bypass");

    let reloaded = db.get_settings().unwrap();
    assert_eq!(reloaded.antigravity_permission_mode, "bypass");
    assert_eq!(reloaded.claude_permission_mode, "bypassPermissions");
    assert_eq!(reloaded.acp_permission_mode, "bypass");

    let reset = db
        .patch_settings(PatchSettingsReq {
            acp_permission_mode: Some("unknown".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(reset.acp_permission_mode, "default");
}

#[test]
fn test_patch_settings_round_trips_onboarding_completed_at() {
    let db = Database::open_in_memory().unwrap();
    assert_eq!(db.get_settings().unwrap().onboarding_completed_at, "");

    db.patch_settings(PatchSettingsReq {
        onboarding_completed_at: Some(" 2026-12-22T13:00:00Z ".into()),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        db.get_settings().unwrap().onboarding_completed_at,
        "2026-12-22T13:00:00Z"
    );
}

#[test]
fn test_patch_settings_round_trips_work_type_index_overrides() {
    let db = Database::open_in_memory().unwrap();
    assert_eq!(
        db.get_settings().unwrap().work_type_index_overrides,
        WorkTypeIndexOverrides::default()
    );

    let mut description_overrides = BTreeMap::new();
    description_overrides.insert(" Lookup ".to_string(), " Updated lookup desc ".to_string());
    description_overrides.insert("   ".to_string(), "ignored".to_string());
    description_overrides.insert("ops_status".to_string(), "  ".to_string());

    let mut dismissed_slugs = BTreeMap::new();
    dismissed_slugs.insert(" Old Slug! ".to_string(), " 2026-12-27T00:00:00Z ".to_string());
    dismissed_slugs.insert("  ".to_string(), "2026-12-27T00:00:00Z".to_string());
    dismissed_slugs.insert("empty_ts".to_string(), "  ".to_string());

    let mut slot_overrides = BTreeMap::new();
    slot_overrides.insert(" Small-Fix ".to_string(), RoutingSlot::Medium);
    slot_overrides.insert("dispatch_bad".to_string(), RoutingSlot::Dispatch);
    slot_overrides.insert("  ".to_string(), RoutingSlot::Hard);

    let mut allowed_overrides = BTreeMap::new();
    allowed_overrides.insert(
        " Feature-Spec ".to_string(),
        vec![RoutingSlot::Easy, RoutingSlot::Dispatch, RoutingSlot::Hardest],
    );
    allowed_overrides.insert("only_dispatch".to_string(), vec![RoutingSlot::Dispatch]);

    let overrides = WorkTypeIndexOverrides {
        added: vec![
            WorkTypeEntry {
                slug: " My Custom-Type! ".to_string(),
                default_slot: RoutingSlot::Hard,
                allowed_slots: vec![],
                description: " Custom work description ".to_string(),
                builtin: true,
            },
            WorkTypeEntry {
                slug: "my_custom_type".to_string(),
                default_slot: RoutingSlot::Easy,
                allowed_slots: vec![],
                description: "Duplicate ignored".to_string(),
                builtin: false,
            },
            WorkTypeEntry {
                slug: "dispatch_not_allowed".to_string(),
                default_slot: RoutingSlot::Dispatch,
                allowed_slots: vec![],
                description: "Must be dropped".to_string(),
                builtin: false,
            },
            WorkTypeEntry {
                slug: "   ".to_string(),
                default_slot: RoutingSlot::Easy,
                allowed_slots: vec![],
                description: "Empty slug".to_string(),
                builtin: false,
            },
        ],
        description_overrides,
        slot_overrides,
        allowed_overrides,
        dismissed_slugs,
    };

    db.patch_settings(PatchSettingsReq {
        work_type_index_overrides: Some(overrides),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();

    let saved = db.get_settings().unwrap().work_type_index_overrides;
    assert_eq!(
        saved.added,
        vec![WorkTypeEntry {
            slug: "my_custom_type".to_string(),
            default_slot: RoutingSlot::Hard,
            allowed_slots: vec![RoutingSlot::Medium, RoutingSlot::Hard, RoutingSlot::Hardest],
            description: "Custom work description".to_string(),
            builtin: false,
        }]
    );
    assert_eq!(saved.description_overrides.len(), 1);
    assert_eq!(
        saved.description_overrides.get("lookup").map(String::as_str),
        Some("Updated lookup desc")
    );
    assert_eq!(saved.slot_overrides.len(), 1);
    assert_eq!(saved.slot_overrides.get("small_fix"), Some(&RoutingSlot::Medium));
    assert_eq!(saved.allowed_overrides.len(), 1);
    assert_eq!(
        saved.allowed_overrides.get("feature_spec"),
        Some(&vec![RoutingSlot::Easy, RoutingSlot::Hardest])
    );
    assert_eq!(saved.dismissed_slugs.len(), 1);
    assert_eq!(
        saved.dismissed_slugs.get("old_slug").map(String::as_str),
        Some("2026-12-27T00:00:00Z")
    );
}

#[test]
fn routing_slot_settings_default_save_and_reload() {
    let dir = std::env::temp_dir().join(format!("roger-slot-settings-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.db");
    let db = Database::open(&path).unwrap();
    let defaults = db.get_settings().unwrap();
    assert_eq!(defaults.orchestration_dispatch_agent, "claude");
    assert_eq!(defaults.orchestration_dispatch_model, "haiku");
    assert_eq!(defaults.orchestration_easy_agent, "claude");
    assert_eq!(defaults.orchestration_easy_model, "sonnet-low");
    assert_eq!(defaults.orchestration_medium_agent, "claude");
    assert_eq!(defaults.orchestration_medium_model, "sonnet-medium");
    assert_eq!(defaults.orchestration_hard_agent, "claude");
    assert_eq!(defaults.orchestration_hard_model, "opus-medium");
    assert_eq!(defaults.orchestration_hardest_agent, "claude");
    assert_eq!(defaults.orchestration_hardest_model, "opus-high");
    assert_eq!(defaults.orchestration_3d_build_agent, "claude");
    assert_eq!(defaults.orchestration_3d_build_model, "opus-medium");
    assert_eq!(defaults.orchestration_3d_design_agent, "claude");
    assert_eq!(defaults.orchestration_3d_design_model, "opus-high");
    assert_eq!(defaults.orchestration_chat_agent, "claude");
    assert_eq!(defaults.orchestration_chat_model, "sonnet-medium");
    assert_eq!(defaults.orchestration_chat_fast_agent, "claude");
    assert_eq!(defaults.orchestration_chat_fast_model, "sonnet-low");
    assert_eq!(defaults.orchestration_define_agent, "claude");
    assert_eq!(defaults.orchestration_define_model, "sonnet-medium");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', '{\"user_name\":\"Sam\"}')",
            [],
        )
        .map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(db.get_settings().unwrap().orchestration_hardest_model, "opus-high");
    assert_eq!(db.get_settings().unwrap().orchestration_3d_design_model, "opus-high");

    db.patch_settings(PatchSettingsReq {
        orchestration_dispatch_agent: Some(" agy ".into()),
        orchestration_dispatch_model: Some(" gemini-helium-low ".into()),
        orchestration_easy_agent: Some(" agy ".into()),
        orchestration_easy_model: Some(" gemini-helium-medium ".into()),
        orchestration_medium_agent: Some(" agy ".into()),
        orchestration_medium_model: Some(" gemini-4-neon-medium ".into()),
        orchestration_hard_agent: Some(" agy ".into()),
        orchestration_hard_model: Some(" gemini-4-neon-high ".into()),
        orchestration_hardest_agent: Some(" claude ".into()),
        orchestration_hardest_model: Some(" opus-high ".into()),
        orchestration_3d_build_agent: Some(" agy ".into()),
        orchestration_3d_build_model: Some(" neon-medium ".into()),
        orchestration_3d_design_agent: Some(" agy ".into()),
        orchestration_3d_design_model: Some(" neon-high ".into()),
        orchestration_chat_agent: Some(" agy ".into()),
        orchestration_chat_model: Some(" gemini-4-neon-medium ".into()),
        orchestration_chat_fast_agent: Some(" agy ".into()),
        orchestration_chat_fast_model: Some(" gemini-helium-medium ".into()),
        orchestration_define_agent: Some(" agy ".into()),
        orchestration_define_model: Some(" gemini-helium-high ".into()),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        orchestration_3d_build_model: Some("  ".into()),
        orchestration_3d_design_model: Some("  ".into()),
        orchestration_chat_model: Some("  ".into()),
        orchestration_chat_fast_model: Some("  ".into()),
        orchestration_define_agent: Some("  ".into()),
        orchestration_define_model: Some("  ".into()),
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let reopened = Database::open(&path).unwrap().get_settings().unwrap();
    assert_eq!(reopened.orchestration_dispatch_agent, "agy");
    assert_eq!(reopened.orchestration_dispatch_model, "gemini-helium-low");
    assert_eq!(reopened.orchestration_easy_agent, "agy");
    assert_eq!(reopened.orchestration_easy_model, "gemini-helium-medium");
    assert_eq!(reopened.orchestration_medium_agent, "agy");
    assert_eq!(reopened.orchestration_medium_model, "gemini-4-neon-medium");
    assert_eq!(reopened.orchestration_hard_agent, "agy");
    assert_eq!(reopened.orchestration_hard_model, "gemini-4-neon-high");
    assert_eq!(reopened.orchestration_hardest_agent, "claude");
    assert_eq!(reopened.orchestration_hardest_model, "opus-high");
    assert_eq!(reopened.orchestration_3d_build_agent, "agy");
    assert_eq!(reopened.orchestration_3d_build_model, "neon-medium");
    assert_eq!(reopened.orchestration_3d_design_agent, "agy");
    assert_eq!(reopened.orchestration_3d_design_model, "neon-high");
    assert_eq!(reopened.orchestration_chat_agent, "agy");
    assert_eq!(reopened.orchestration_chat_model, "gemini-4-neon-medium");
    assert_eq!(reopened.orchestration_chat_fast_agent, "agy");
    assert_eq!(reopened.orchestration_chat_fast_model, "gemini-helium-medium");
    assert_eq!(reopened.orchestration_define_agent, "agy");
    assert_eq!(reopened.orchestration_define_model, "gemini-helium-high");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_patch_settings_round_trips_model_presets() {
    let db = Database::open_in_memory().unwrap();
    assert!(db.get_settings().unwrap().model_presets.is_empty());

    let choice = |agent: &str, model: &str| TierModelChoice {
        agent: agent.to_string(),
        model: model.to_string(),
    };
    let presets = vec![
        ModelPreset {
            id: " preset-a ".to_string(),
            name: " Fast ".to_string(),
            dispatch: choice(" antigravity ", " flash "),
            easy: choice("claude", " haiku "),
            medium: choice(" antigravity ", "flash-lite"),
            hard: choice("claude", " sonnet "),
            hardest: choice("claude", " opus-high "),
            build_3d: choice(" claude ", " opus-medium "),
            design_3d: choice(" claude ", " opus-high "),
            chat: choice(" claude ", " sonnet-medium "),
            chat_fast: choice(" claude ", " sonnet-low "),
            define: choice(" claude ", " sonnet-medium "),
        },
        ModelPreset {
            id: "   ".to_string(),
            name: "Empty ID".to_string(),
            dispatch: choice("claude", "opus"),
            easy: choice("claude", "opus"),
            medium: choice("claude", "opus"),
            hard: choice("claude", "opus"),
            hardest: choice("claude", "opus"),
            build_3d: choice("claude", "opus"),
            design_3d: choice("claude", "opus"),
            chat: choice("claude", "opus"),
            chat_fast: choice("claude", "opus"),
            define: choice("claude", "opus"),
        },
        ModelPreset {
            id: "empty-name".to_string(),
            name: "  ".to_string(),
            dispatch: choice("claude", "opus"),
            easy: choice("claude", "opus"),
            medium: choice("claude", "opus"),
            hard: choice("claude", "opus"),
            hardest: choice("claude", "opus"),
            build_3d: choice("claude", "opus"),
            design_3d: choice("claude", "opus"),
            chat: choice("claude", "opus"),
            chat_fast: choice("claude", "opus"),
            define: choice("claude", "opus"),
        },
        ModelPreset {
            id: "empty-agent".to_string(),
            name: "Bad Agent".to_string(),
            dispatch: choice("  ", "opus"),
            easy: choice("claude", "opus"),
            medium: choice("claude", "opus"),
            hard: choice("claude", "opus"),
            hardest: choice("claude", "opus"),
            build_3d: choice("claude", "opus"),
            design_3d: choice("claude", "opus"),
            chat: choice("claude", "opus"),
            chat_fast: choice("claude", "opus"),
            define: choice("claude", "opus"),
        },
        ModelPreset {
            id: "empty-model".to_string(),
            name: "Bad Model".to_string(),
            dispatch: choice("claude", "opus"),
            easy: choice("claude", "opus"),
            medium: choice("claude", "opus"),
            hard: choice("claude", "  "),
            hardest: choice("claude", "opus"),
            build_3d: choice("claude", "opus"),
            design_3d: choice("claude", "opus"),
            chat: choice("claude", "opus"),
            chat_fast: choice("claude", "opus"),
            define: choice("claude", "opus"),
        },
        ModelPreset {
            id: "preset-a".to_string(),
            name: "Duplicate Should Be Dropped".to_string(),
            dispatch: choice("claude", "opus"),
            easy: choice("claude", "opus"),
            medium: choice("claude", "opus"),
            hard: choice("claude", "opus"),
            hardest: choice("claude", "opus"),
            build_3d: choice("claude", "opus"),
            design_3d: choice("claude", "opus"),
            chat: choice("claude", "opus"),
            chat_fast: choice("claude", "opus"),
            define: choice("claude", "opus"),
        },
        ModelPreset {
            id: "preset-b".to_string(),
            name: "Deep".to_string(),
            dispatch: choice("claude", "sonnet"),
            easy: choice("claude", "sonnet"),
            medium: choice("antigravity", "pro"),
            hard: choice("claude", "opus"),
            hardest: choice("claude", "opus-high"),
            build_3d: choice("claude", "opus-medium"),
            design_3d: choice("claude", "opus-high"),
            chat: choice("antigravity", "gemini-4-neon-medium"),
            chat_fast: choice("antigravity", "gemini-helium-medium"),
            define: choice("agy", "gemini-helium-high"),
        },
    ];

    db.patch_settings(PatchSettingsReq {
        model_presets: Some(presets),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();

    let saved = db.get_settings().unwrap().model_presets;
    assert_eq!(
        saved,
        vec![
            ModelPreset {
                id: "preset-a".to_string(),
                name: "Fast".to_string(),
                dispatch: choice("antigravity", "flash"),
                easy: choice("claude", "haiku"),
                medium: choice("antigravity", "flash-lite"),
                hard: choice("claude", "sonnet"),
                hardest: choice("claude", "opus-high"),
                build_3d: choice("claude", "opus-medium"),
                design_3d: choice("claude", "opus-high"),
                chat: choice("claude", "sonnet-medium"),
                chat_fast: choice("claude", "sonnet-low"),
                define: choice("claude", "sonnet-medium"),
            },
            ModelPreset {
                id: "preset-b".to_string(),
                name: "Deep".to_string(),
                dispatch: choice("claude", "sonnet"),
                easy: choice("claude", "sonnet"),
                medium: choice("antigravity", "pro"),
                hard: choice("claude", "opus"),
                hardest: choice("claude", "opus-high"),
                build_3d: choice("claude", "opus-medium"),
                design_3d: choice("claude", "opus-high"),
                chat: choice("antigravity", "gemini-4-neon-medium"),
                chat_fast: choice("antigravity", "gemini-helium-medium"),
                define: choice("agy", "gemini-helium-high"),
            },
        ]
    );
}

#[test]
fn node_routing_mode_defaults_to_balanced_and_patches() {
    let db = Database::open_in_memory().unwrap();
    assert_eq!(db.get_settings().unwrap().node_routing_mode, NodeRoutingMode::Balanced);

    let prefer_workers = db
        .patch_settings(PatchSettingsReq {
            node_routing_mode: Some(NodeRoutingMode::PreferWorkers),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(prefer_workers.node_routing_mode, NodeRoutingMode::PreferWorkers);
    assert_eq!(
        db.get_settings().unwrap().node_routing_mode,
        NodeRoutingMode::PreferWorkers
    );

    let local_first = db
        .patch_settings(PatchSettingsReq {
            node_routing_mode: Some(NodeRoutingMode::LocalFirst),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(local_first.node_routing_mode, NodeRoutingMode::LocalFirst);
    assert_eq!(
        db.get_settings().unwrap().node_routing_mode,
        NodeRoutingMode::LocalFirst
    );

    let balanced = db
        .patch_settings(PatchSettingsReq {
            node_routing_mode: Some(NodeRoutingMode::Balanced),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(balanced.node_routing_mode, NodeRoutingMode::Balanced);
}

#[test]
fn node_routing_excluded_nodes_defaults_empty_normalizes_and_persists() {
    let db = Database::open_in_memory().unwrap();
    assert!(db.get_settings().unwrap().node_routing_excluded_nodes.is_empty());

    let patched = db
        .patch_settings(PatchSettingsReq {
            node_routing_excluded_nodes: Some(vec![
                " LOCAL ".to_string(),
                "auto".to_string(),
                String::new(),
                "node_mini".to_string(),
                "local".to_string(),
                "NODE_MINI".to_string(),
            ]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        patched.node_routing_excluded_nodes,
        vec!["local".to_string(), "node_mini".to_string()]
    );
    assert_eq!(
        db.get_settings().unwrap().node_routing_excluded_nodes,
        vec!["local".to_string(), "node_mini".to_string()]
    );

    let cleared = db
        .patch_settings(PatchSettingsReq {
            node_routing_excluded_nodes: Some(Vec::new()),
            ..Default::default()
        })
        .unwrap();
    assert!(cleared.node_routing_excluded_nodes.is_empty());
    assert!(db.get_settings().unwrap().node_routing_excluded_nodes.is_empty());
}
