use super::super::Database;
use roger_backend_models::models::{ModelPreset, NodeRoutingMode, PatchSettingsReq, TierModelChoice};
use rusqlite::params;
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
fn test_patch_settings_round_trips_orchestration_build_writers() {
    let db = Database::open_in_memory().unwrap();
    assert!(db.get_settings().unwrap().orchestration_build_writers.is_empty());

    let mut writers = std::collections::BTreeMap::new();
    writers.insert(" Claude:Opus ".to_string(), " haiku-low ".to_string());
    writers.insert("agy:neon".to_string(), "sonnet-high".to_string());
    writers.insert("   ".to_string(), "ignored".to_string());
    writers.insert("agy:carbon".to_string(), "  ".to_string());

    db.patch_settings(PatchSettingsReq {
        orchestration_build_writers: Some(writers),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();

    let saved = db.get_settings().unwrap().orchestration_build_writers;
    assert_eq!(saved.len(), 2);
    assert_eq!(saved.get("claude:opus").map(String::as_str), Some("haiku-low"));
    assert_eq!(saved.get("agy:neon").map(String::as_str), Some("sonnet-high"));
}

#[test]
fn chat_tier_settings_default_save_and_reload() {
    let dir = std::env::temp_dir().join(format!("roger-chat-tier-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.db");
    let chat = |db: &Database| {
        let s = db.get_settings().unwrap();
        (s.orchestration_chat_agent, s.orchestration_chat_model)
    };
    let default = ("agy".to_string(), "gemini-4-helium-high".to_string());
    let db = Database::open(&path).unwrap();
    assert_eq!(chat(&db), default);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', '{\"user_name\":\"Sam\"}')",
            [],
        )
        .map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(chat(&db), default);

    db.patch_settings(PatchSettingsReq {
        orchestration_chat_agent: Some(" claude ".into()),
        orchestration_chat_model: Some(" sonnet-high ".into()),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        orchestration_chat_model: Some("  ".into()),
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let reopened = Database::open(&path).unwrap();
    assert_eq!(
        chat(&reopened),
        ("claude".to_string(), "sonnet-high".to_string())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn modeling_3d_tier_settings_default_save_and_reload() {
    let dir = std::env::temp_dir().join(format!("roger-3d-tier-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.db");
    let modeling = |db: &Database| {
        let s = db.get_settings().unwrap();
        (
            s.orchestration_modeling_3d_agent,
            s.orchestration_modeling_3d_model,
        )
    };
    let default = ("claude".to_string(), "opus-medium".to_string());
    let db = Database::open(&path).unwrap();
    assert_eq!(modeling(&db), default);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', '{\"user_name\":\"Sam\"}')",
            [],
        )
        .map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(modeling(&db), default);

    db.patch_settings(PatchSettingsReq {
        orchestration_modeling_3d_agent: Some(" agy ".into()),
        orchestration_modeling_3d_model: Some(" neon-high ".into()),
        ..Default::default()
    })
    .unwrap();
    db.patch_settings(PatchSettingsReq {
        orchestration_modeling_3d_model: Some("  ".into()),
        theme: Some("dark".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let reopened = Database::open(&path).unwrap();
    assert_eq!(
        modeling(&reopened),
        ("agy".to_string(), "neon-high".to_string())
    );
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
            dispatcher: choice(" antigravity ", " flash "),
            main: choice("claude", " sonnet "),
            build: choice(" antigravity ", "flash-lite"),
            sub: choice("claude", " haiku "),
            chat: Some(choice(" agy ", " helium ")),
            modeling_3d: Some(choice(" claude ", " opus-medium ")),
        },
        ModelPreset {
            id: "   ".to_string(),
            name: "Empty ID".to_string(),
            dispatcher: choice("claude", "opus"),
            main: choice("claude", "opus"),
            build: choice("claude", "opus"),
            sub: choice("claude", "opus"),
            chat: None,
            modeling_3d: None,
        },
        ModelPreset {
            id: "empty-name".to_string(),
            name: "  ".to_string(),
            dispatcher: choice("claude", "opus"),
            main: choice("claude", "opus"),
            build: choice("claude", "opus"),
            sub: choice("claude", "opus"),
            chat: None,
            modeling_3d: None,
        },
        ModelPreset {
            id: "empty-agent".to_string(),
            name: "Bad Agent".to_string(),
            dispatcher: choice("  ", "opus"),
            main: choice("claude", "opus"),
            build: choice("claude", "opus"),
            sub: choice("claude", "opus"),
            chat: None,
            modeling_3d: None,
        },
        ModelPreset {
            id: "empty-model".to_string(),
            name: "Bad Model".to_string(),
            dispatcher: choice("claude", "opus"),
            main: choice("claude", "  "),
            build: choice("claude", "opus"),
            sub: choice("claude", "opus"),
            chat: None,
            modeling_3d: None,
        },
        ModelPreset {
            id: "preset-a".to_string(),
            name: "Duplicate Should Be Dropped".to_string(),
            dispatcher: choice("claude", "opus"),
            main: choice("claude", "opus"),
            build: choice("claude", "opus"),
            sub: choice("claude", "opus"),
            chat: None,
            modeling_3d: None,
        },
        ModelPreset {
            id: "preset-b".to_string(),
            name: "Deep".to_string(),
            dispatcher: choice("claude", "sonnet"),
            main: choice("claude", "opus"),
            build: choice("antigravity", "pro"),
            sub: choice("claude", "sonnet"),
            chat: None,
            modeling_3d: None,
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
                dispatcher: choice("antigravity", "flash"),
                main: choice("claude", "sonnet"),
                build: choice("antigravity", "flash-lite"),
                sub: choice("claude", "haiku"),
                chat: Some(choice("agy", "helium")),
                modeling_3d: Some(choice("claude", "opus-medium")),
            },
            ModelPreset {
                id: "preset-b".to_string(),
                name: "Deep".to_string(),
                dispatcher: choice("claude", "sonnet"),
                main: choice("claude", "opus"),
                build: choice("antigravity", "pro"),
                sub: choice("claude", "sonnet"),
                chat: None,
                modeling_3d: None,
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
