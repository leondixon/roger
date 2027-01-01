use super::super::Database;
use roger_backend_models::models::{
    builtin_preset_binding, CreateChatReq, CreateProjectReq, PatchSettingsReq, RoutingSlot,
    TierModelChoice, UpdateChatReq, UpdateProjectReq,
};
use rusqlite::Connection;
use std::fs;
use uuid::Uuid;

#[test]
fn normal_chats_are_deleted_once_and_everything_else_is_kept() {
    let tmp = std::env::temp_dir().join(format!("roger-delete-chats-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let count = |db: &Database, table: &str, filter: &str| -> i64 {
        db.with_conn(|conn| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE {filter}"), [], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())
        })
        .unwrap()
    };
    let per_chat_tables = ["acp_sessions", "screenshots", "approval_requests"];

    let launcher_id = {
        let db = Database::open(&tmp).unwrap();
        let launcher = db.create_orchestrator_chat("mock", "mock-default").unwrap();
        let old_launcher = db.create_orchestrator_chat("mock", "mock-default").unwrap();
        db.update_chat(
            &old_launcher.id,
            UpdateChatReq { archived: Some(true), ..Default::default() },
        )
        .unwrap();
        let open = db.create_chat(CreateChatReq::default()).unwrap();
        let archived = db.create_chat(CreateChatReq::default()).unwrap();
        db.update_chat(
            &archived.id,
            UpdateChatReq { archived: Some(true), ..Default::default() },
        )
        .unwrap();
        db.create_project(CreateProjectReq {
            name: "Kept".into(),
            description: String::new(),
            path: None,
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
        for id in [&launcher.id, &old_launcher.id, &open.id, &archived.id] {
            db.create_message(id, "user", "Hello", None, vec![]).unwrap();
        }
        db.with_conn(|conn| {
            for id in [&launcher.id, &open.id, &archived.id, "otask_1", "dchat_1"] {
                conn.execute_batch(&format!(
                    "INSERT INTO acp_sessions (chat_id, agent_id, cwd, session_id, updated_at) VALUES ('{id}', 'mock', '/tmp', 's', '');
                     INSERT INTO screenshots (id, chat_id, page_url, filename, path, url, created_at) VALUES ('shot-{id}', '{id}', '', '', '', '', '');
                     INSERT INTO approval_requests (id, chat_id, source, action, summary, payload_json, status, created_at) VALUES ('appr-{id}', '{id}', '', '', '', '{{}}', 'approved', '');"
                ))
                .map_err(|e| e.to_string())?;
            }
            conn.execute_batch(&format!(
                "INSERT INTO review_rankings VALUES ('chat:{open}', 'k', '{{}}', ''), ('task:otask_1', 'k', '{{}}', '');
                 INSERT INTO work_items (id, title, chat_id, created_at, updated_at) VALUES ('w', 'Work', '{open}', '', '');
                 DELETE FROM settings WHERE key = 'migration_delete_normal_chats_v1';",
                open = open.id
            ))
            .map_err(|e| e.to_string())
        })
        .unwrap();
        launcher.id
    };

    let db = Database::open(&tmp).unwrap();
    assert_eq!(count(&db, "chats", "is_orchestrator = 0"), 0);
    assert_eq!(count(&db, "chats", "is_orchestrator = 1"), 2);
    assert_eq!(count(&db, "chat_messages", "1"), 2);
    for table in per_chat_tables {
        assert_eq!(count(&db, table, "1"), 3, "{table}");
        assert_eq!(
            count(&db, table, &format!("chat_id IN ('{launcher_id}', 'otask_1', 'dchat_1')")),
            3,
            "{table}"
        );
    }
    assert_eq!(count(&db, "review_rankings", "subject = 'task:otask_1'"), 1);
    assert_eq!(count(&db, "review_rankings", "1"), 1);
    assert_eq!(count(&db, "projects", "1"), 1);
    assert_eq!(count(&db, "work_items", "status = 'in_flight'"), 1);

    db.create_chat(CreateChatReq::default()).unwrap();
    drop(db);
    let reopened = Database::open(&tmp).unwrap();
    assert_eq!(count(&reopened, "chats", "is_orchestrator = 0"), 1);
    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn legacy_projects_default_use_worktree_migration_runs_once_and_respects_opt_out() {
    let tmp = std::env::temp_dir().join(format!("roger-wt-mig-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");

    // Simulate a legacy DB created when projects.default_use_worktree defaulted to 0.
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL,
                color TEXT NOT NULL DEFAULT '#1884fc',
                default_branch TEXT,
                default_use_worktree INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO projects (id, name, path, default_use_worktree, created_at, updated_at)
            VALUES
                ('proj-legacy', 'roger', '/tmp/roger', 0, '2026-12-13T00:00:00Z', '2026-12-13T00:00:00Z'),
                ('proj-wt', 'aoe-stats', '/tmp/aoe-stats', 1, '2026-12-18T00:00:00Z', '2026-12-18T00:00:00Z');",
        )
        .unwrap();
    }

    // First open runs the one-time backfill so legacy repos default to worktrees.
    let db = Database::open(&tmp).unwrap();
    assert!(db.get_project("proj-legacy").unwrap().unwrap().default_use_worktree);
    assert!(db.get_project("proj-wt").unwrap().unwrap().default_use_worktree);

    // User explicitly opts a repo out of worktrees.
    let opted_out = db
        .update_project(
            "proj-legacy",
            UpdateProjectReq {
                default_use_worktree: Some(false),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    assert!(!opted_out.default_use_worktree);

    // New projects default to true when omitted, and honor explicit false on creation.
    let new_default = db
        .create_project(CreateProjectReq {
            name: "default-wt".into(),
            description: String::new(),
            path: Some("/tmp/default-wt".into()),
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
    assert!(new_default.default_use_worktree);
    assert!(new_default.auto_push_on_merge);
    assert!(new_default.auto_merge_base);

    let new_in_place = db
        .create_project(CreateProjectReq {
            name: "in-place".into(),
            description: String::new(),
            path: Some("/tmp/in-place".into()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(false),
            auto_push_on_merge: Some(false),
            auto_merge_base: Some(false),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    assert!(!new_in_place.default_use_worktree);
    assert!(!new_in_place.auto_push_on_merge);
    assert!(!new_in_place.auto_merge_base);

    // Re-opening the DB must NOT overwrite explicit opt-outs.
    drop(db);
    let db2 = Database::open(&tmp).unwrap();
    assert!(!db2.get_project("proj-legacy").unwrap().unwrap().default_use_worktree);
    assert!(db2.get_project("proj-legacy").unwrap().unwrap().auto_push_on_merge);
    assert!(db2.get_project("proj-legacy").unwrap().unwrap().auto_merge_base);
    assert!(!db2.get_project(&new_in_place.id).unwrap().unwrap().default_use_worktree);
    assert!(!db2.get_project(&new_in_place.id).unwrap().unwrap().auto_push_on_merge);
    assert!(!db2.get_project(&new_in_place.id).unwrap().unwrap().auto_merge_base);
    assert!(db2.get_project(&new_default.id).unwrap().unwrap().default_use_worktree);
    assert!(db2.get_project(&new_default.id).unwrap().unwrap().auto_push_on_merge);
    assert!(db2.get_project(&new_default.id).unwrap().unwrap().auto_merge_base);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn claude_56_defaults_migration_upgrades_unchanged_defaults_and_preserves_overrides() {
    let tmp = std::env::temp_dir().join(format!("roger-migrate-c56-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"user_name\":\"Leon\",\"claude_model\":\"\",\"orchestration_dispatcher_agent\":\"agy\",\"orchestration_dispatcher_model\":\"gemini-4-helium-medium\",\"orchestration_main_agent\":\"agy\",\"orchestration_main_model\":\"gemini-4-neon-high\",\"orchestration_sub_agent\":\"agy\",\"orchestration_sub_model\":\"gemini-4-carbon-high\"}'
             );",
        )
        .unwrap();
    }

    // First open migrates unchanged old Gemini factory defaults, adds build default,
    // and leaves the user's custom sub model override (`gemini-4-carbon-high`) intact.
    let db = Database::open(&tmp).unwrap();
    let s = db.get_settings().unwrap();
    assert_eq!(s.user_name, "Leon");
    assert_eq!(s.claude_model, "sonnet-high");
    assert_eq!(s.orchestration_dispatch_agent, "claude");
    assert_eq!(s.orchestration_dispatch_model, "sonnet-low");
    assert_eq!(s.orchestration_hard_agent, "claude");
    assert_eq!(s.orchestration_hard_model, "opus-high");
    assert_eq!(s.orchestration_medium_agent, "claude");
    assert_eq!(s.orchestration_medium_model, "opus-high");
    assert_eq!(s.orchestration_easy_agent, "agy");
    assert_eq!(s.orchestration_easy_model, "gemini-4-carbon-high");

    db.patch_settings(PatchSettingsReq {
        orchestration_hard_agent: Some("agy".into()),
        orchestration_hard_model: Some("gemini-4-neon-high".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);

    let db2 = Database::open(&tmp).unwrap();
    let s2 = db2.get_settings().unwrap();
    assert_eq!(s2.orchestration_hard_agent, "agy");
    assert_eq!(s2.orchestration_hard_model, "gemini-4-neon-high");
    assert_eq!(s2.orchestration_medium_model, "opus-high");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn claude_56_build_default_migration_upgrades_opus_medium_and_preserves_custom_build() {
    let tmp = std::env::temp_dir().join(format!("roger-migrate-c56-build-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES ('migration_claude_56_defaults_v1', 'true');
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"orchestration_build_agent\":\"claude\",\"orchestration_build_model\":\"opus-medium\",\"orchestration_sub_agent\":\"agy\",\"orchestration_sub_model\":\"gemini-4-carbon-high\"}'
             );",
        )
        .unwrap();
    }
    let db = Database::open(&tmp).unwrap();
    let s = db.get_settings().unwrap();
    assert_eq!(s.orchestration_medium_agent, "claude");
    assert_eq!(s.orchestration_medium_model, "opus-high");
    assert_eq!(s.orchestration_easy_agent, "agy");
    assert_eq!(s.orchestration_easy_model, "gemini-4-carbon-high");

    db.patch_settings(PatchSettingsReq {
        orchestration_medium_agent: Some("claude".into()),
        orchestration_medium_model: Some("opus-medium".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let db2 = Database::open(&tmp).unwrap();
    let s2 = db2.get_settings().unwrap();
    assert_eq!(s2.orchestration_medium_agent, "claude");
    assert_eq!(s2.orchestration_medium_model, "opus-medium");

    db2.patch_settings(PatchSettingsReq {
        orchestration_medium_model: Some("sonnet-high".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db2);
    let s3 = Database::open(&tmp).unwrap().get_settings().unwrap();
    assert_eq!(s3.orchestration_medium_model, "sonnet-high");
    let _ = fs::remove_dir_all(&tmp);

    let tmp_agy =
        std::env::temp_dir().join(format!("roger-migrate-c56-build-agy-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp_agy).unwrap();
    {
        let conn = Connection::open(tmp_agy.join("clankers.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES ('migration_claude_56_defaults_v1', 'true');
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"orchestration_build_agent\":\"agy\",\"orchestration_build_model\":\"gemini-pro-orchestrator-neon\"}'
             );",
        )
        .unwrap();
    }
    let db_agy = Database::open(&tmp_agy).unwrap();
    let s_agy = db_agy.get_settings().unwrap();
    assert_eq!(s_agy.orchestration_medium_agent, "agy");
    assert_eq!(s_agy.orchestration_medium_model, "gemini-4-neon-medium");
    let _ = fs::remove_dir_all(&tmp_agy);

    let tmp_custom =
        std::env::temp_dir().join(format!("roger-migrate-c56-build-opus-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp_custom).unwrap();
    {
        let conn = Connection::open(tmp_custom.join("clankers.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES ('migration_claude_56_defaults_v1', 'true');
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"orchestration_build_agent\":\"claude\",\"orchestration_build_model\":\"opus-high\"}'
             );",
        )
        .unwrap();
    }
    let db_custom = Database::open(&tmp_custom).unwrap();
    let s_custom = db_custom.get_settings().unwrap();
    assert_eq!(s_custom.orchestration_medium_agent, "claude");
    assert_eq!(s_custom.orchestration_medium_model, "opus-high");
    let _ = fs::remove_dir_all(&tmp_custom);
}

#[test]
fn claude_56_dispatcher_default_migration_upgrades_haiku_medium_and_preserves_custom_dispatcher() {
    let tmp = std::env::temp_dir().join(format!(
        "roger-migrate-c56-disp-{}",
        Uuid::new_v4()
    ));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES ('migration_claude_56_defaults_v1', 'true');
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"orchestration_dispatcher_agent\":\"claude\",\"orchestration_dispatcher_model\":\"haiku-medium\",\"orchestration_sub_agent\":\"agy\",\"orchestration_sub_model\":\"gemini-4-carbon-high\"}'
             );",
        )
        .unwrap();
    }
    let db = Database::open(&tmp).unwrap();
    let s = db.get_settings().unwrap();
    assert_eq!(s.orchestration_dispatch_agent, "claude");
    assert_eq!(s.orchestration_dispatch_model, "sonnet-low");
    assert_eq!(s.orchestration_easy_agent, "agy");
    assert_eq!(s.orchestration_easy_model, "gemini-4-carbon-high");

    db.patch_settings(PatchSettingsReq {
        orchestration_dispatch_agent: Some("claude".into()),
        orchestration_dispatch_model: Some("haiku-medium".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let db2 = Database::open(&tmp).unwrap();
    let s2 = db2.get_settings().unwrap();
    assert_eq!(s2.orchestration_dispatch_agent, "claude");
    assert_eq!(s2.orchestration_dispatch_model, "haiku-medium");
    let _ = fs::remove_dir_all(&tmp);

    let tmp_agy = std::env::temp_dir().join(format!(
        "roger-migrate-c56-disp-agy-{}",
        Uuid::new_v4()
    ));
    fs::create_dir_all(&tmp_agy).unwrap();
    {
        let conn = Connection::open(tmp_agy.join("clankers.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES ('migration_claude_56_defaults_v1', 'true');
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"orchestration_dispatcher_agent\":\"agy\",\"orchestration_dispatcher_model\":\"gemini-4-helium-low\"}'
             );",
        )
        .unwrap();
    }
    let db_agy = Database::open(&tmp_agy).unwrap();
    let s_agy = db_agy.get_settings().unwrap();
    assert_eq!(s_agy.orchestration_dispatch_agent, "agy");
    assert_eq!(s_agy.orchestration_dispatch_model, "gemini-4-helium-low");
    let _ = fs::remove_dir_all(&tmp_agy);

    let tmp_custom =
        std::env::temp_dir().join(format!("roger-migrate-c56-disp-haiku-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp_custom).unwrap();
    {
        let conn = Connection::open(tmp_custom.join("clankers.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES ('migration_claude_56_defaults_v1', 'true');
             INSERT INTO settings (key, value_json) VALUES (
                'app',
                '{\"orchestration_dispatcher_agent\":\"claude\",\"orchestration_dispatcher_model\":\"haiku-high\"}'
             );",
        )
        .unwrap();
    }
    let db_custom = Database::open(&tmp_custom).unwrap();
    let s_custom = db_custom.get_settings().unwrap();
    assert_eq!(s_custom.orchestration_dispatch_agent, "claude");
    assert_eq!(s_custom.orchestration_dispatch_model, "haiku-high");
    let _ = fs::remove_dir_all(&tmp_custom);
}

#[test]
fn retired_tables_are_dropped_on_open() {
    let tmp = std::env::temp_dir().join(format!("roger-drop-retired-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE doc_comments (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL,
                file_path TEXT NOT NULL,
                body TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO doc_comments (id, chat_id, file_path, body, created_at, updated_at)
            VALUES ('dc1', 'c1', 'a.md', 'note', '', '');
            CREATE INDEX idx_doc_comments_chat_file
                ON doc_comments(chat_id, file_path, created_at);

            CREATE TABLE change_guide_reviewed (
                chat_id TEXT NOT NULL,
                diff_fingerprint TEXT NOT NULL,
                reviewed_files_json TEXT NOT NULL DEFAULT '[]',
                updated_at TEXT NOT NULL,
                PRIMARY KEY (chat_id, diff_fingerprint)
            );
            INSERT INTO change_guide_reviewed (chat_id, diff_fingerprint, updated_at)
            VALUES ('c1', 'fp1', '');

            CREATE TABLE claude_desktop_handoffs (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                prompt TEXT NOT NULL DEFAULT '',
                archived INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO claude_desktop_handoffs (id, title, created_at, updated_at)
            VALUES ('h1', 'handoff', '', '');",
        )
        .unwrap();
    }

    let db = Database::open(&tmp).unwrap();
    let remaining: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('doc_comments', 'change_guide_reviewed', 'claude_desktop_handoffs')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    assert_eq!(remaining, 0);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn ticket_prefix_migration_backfills_unique_prefixes_and_enforces_index() {
    let tmp = std::env::temp_dir().join(format!("roger-ticket-prefix-mig-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL,
                color TEXT NOT NULL DEFAULT '#1884fc',
                default_branch TEXT,
                default_use_worktree INTEGER NOT NULL DEFAULT 1,
                auto_push_on_merge INTEGER NOT NULL DEFAULT 1,
                linear_team_keys_json TEXT NOT NULL DEFAULT '[]',
                linear_project_ids_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO projects (id, name, path, linear_team_keys_json, created_at, updated_at)
            VALUES
                ('p1', 'aoe', '/tmp/aoe', '[\"AOE\"]', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                ('p2', 'aoe-stats', '/tmp/aoe-stats-1', '[]', '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z'),
                ('p3', 'aoe-stats', '/tmp/aoe-stats-2', '[]', '2026-01-03T00:00:00Z', '2026-01-03T00:00:00Z');",
        )
        .unwrap();
    }

    let db = Database::open(&tmp).unwrap();
    assert_eq!(db.get_project("p1").unwrap().unwrap().ticket_prefix, "RAOE");
    assert_eq!(db.get_project("p2").unwrap().unwrap().ticket_prefix, "AOES");
    assert_eq!(db.get_project("p3").unwrap().unwrap().ticket_prefix, "AOS");

    let dup_err = db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, name, path, ticket_prefix, created_at, updated_at)
             VALUES ('p4', 'other', '/tmp/other', 'AOES', '2026-01-04T00:00:00Z', '2026-01-04T00:00:00Z')",
            [],
        )
        .map_err(|e| e.to_string())
    });
    assert!(dup_err.is_err());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn two_layer_routing_migration_maps_builtin_presets() {
    let cases = [
        (
            "builtin:gemini",
            r#"{"orchestration_dispatcher_agent":"agy","orchestration_dispatcher_model":"gemini-4-helium-medium","orchestration_main_agent":"agy","orchestration_main_model":"gemini-4-neon-high","orchestration_build_agent":"agy","orchestration_build_model":"gemini-pro-orchestrator-neon","orchestration_sub_agent":"agy","orchestration_sub_model":"gemini-4-helium-high","orchestration_build_writers":{"agy:neon":"gemini-4-carbon-medium"}}"#,
        ),
        (
            "builtin:hybrid",
            r#"{"orchestration_dispatcher_agent":"agy","orchestration_dispatcher_model":"gemini-4-helium-medium","orchestration_main_agent":"claude","orchestration_main_model":"opus-high","orchestration_build_agent":"agy","orchestration_build_model":"gemini-4-neon-medium","orchestration_sub_agent":"agy","orchestration_sub_model":"gemini-4-helium-medium"}"#,
        ),
        (
            "builtin:claude",
            r#"{"orchestration_dispatcher_agent":"claude","orchestration_dispatcher_model":"sonnet-low","orchestration_main_agent":"claude","orchestration_main_model":"opus-high","orchestration_build_agent":"claude","orchestration_build_model":"opus-orchestrator-high","orchestration_sub_agent":"claude","orchestration_sub_model":"sonnet-medium"}"#,
        ),
    ];

    for (preset_id, app_json) in cases {
        let tmp = std::env::temp_dir().join(format!("roger-2l-preset-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        {
            let conn = Connection::open(tmp.join("clankers.db")).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
                 INSERT INTO settings (key, value_json) VALUES
                    ('migration_claude_56_defaults_v1', 'true'),
                    ('migration_claude_56_build_sonnet_v1', 'true'),
                    ('migration_opus_orchestrator_build_v1', 'true'),
                    ('migration_claude_56_dispatcher_sonnet_v1', 'true'),
                    ('app', '{app_json}');"
            ))
            .unwrap();
        }
        let db = Database::open(&tmp).unwrap();
        let s = db.get_settings().unwrap();
        for slot in RoutingSlot::ALL {
            let expected = builtin_preset_binding(preset_id, slot);
            let actual = match slot {
                RoutingSlot::Dispatch => (&s.orchestration_dispatch_agent, &s.orchestration_dispatch_model),
                RoutingSlot::Easy => (&s.orchestration_easy_agent, &s.orchestration_easy_model),
                RoutingSlot::Medium => (&s.orchestration_medium_agent, &s.orchestration_medium_model),
                RoutingSlot::Hard => (&s.orchestration_hard_agent, &s.orchestration_hard_model),
                RoutingSlot::Hardest => (&s.orchestration_hardest_agent, &s.orchestration_hardest_model),
                RoutingSlot::Build3d => (&s.orchestration_3d_build_agent, &s.orchestration_3d_build_model),
                RoutingSlot::Design3d => (&s.orchestration_3d_design_agent, &s.orchestration_3d_design_model),
                RoutingSlot::Chat => (&s.orchestration_chat_agent, &s.orchestration_chat_model),
                RoutingSlot::ChatFast => (
                    &s.orchestration_chat_fast_agent,
                    &s.orchestration_chat_fast_model,
                ),
                RoutingSlot::Define => (
                    &s.orchestration_define_agent,
                    &s.orchestration_define_model,
                ),
            };
            assert_eq!(actual.0.as_str(), expected.agent, "{preset_id} {:?}", slot);
            assert_eq!(actual.1.as_str(), expected.model, "{preset_id} {:?}", slot);
        }
        let raw: String = db
            .with_conn(|conn| {
                conn.query_row("SELECT value_json FROM settings WHERE key = 'app'", [], |r| r.get(0))
                    .map_err(|e| e.to_string())
            })
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        for removed in [
            "orchestration_dispatcher_agent",
            "orchestration_dispatcher_model",
            "orchestration_main_agent",
            "orchestration_main_model",
            "orchestration_build_agent",
            "orchestration_build_model",
            "orchestration_build_writers",
            "orchestration_sub_agent",
            "orchestration_sub_model",
            "orchestration_modeling_3d_agent",
            "orchestration_modeling_3d_model",
        ] {
            assert!(parsed.get(removed).is_none(), "{preset_id} still has {removed}");
        }
        let _ = fs::remove_dir_all(&tmp);
    }
}

#[test]
fn two_layer_routing_migration_preserves_custom_settings_presets_and_fallbacks() {
    let tmp = std::env::temp_dir().join(format!("roger-2l-custom-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let app_json = serde_json::json!({
        "orchestration_dispatcher_agent": "agy",
        "orchestration_dispatcher_model": "gemini-4-helium-low",
        "orchestration_sub_agent": "claude",
        "orchestration_sub_model": "haiku",
        "orchestration_build_agent": "claude",
        "orchestration_build_model": "orchestrator:sonnet-high+haiku-low",
        "orchestration_build_writers": { "claude:opus": "haiku-low" },
        "orchestration_main_agent": "claude",
        "orchestration_main_model": "opus-medium",
        "orchestration_chat_agent": "agy",
        "orchestration_chat_model": "gemini-4-helium-high",
        "orchestration_modeling_3d_agent": "agy",
        "orchestration_modeling_3d_model": "gemini-4-neon-medium",
        "fallback_on_claude_limit": {
            "dispatcher": { "agent": "agy", "model": "gemini-4-helium-low" },
            "sub": { "agent": "agy", "model": "gemini-4-helium-medium" },
            "build": { "agent": "claude", "model": "orchestrator:sonnet-high+haiku-low" },
            "main": { "agent": "agy", "model": "gemini-4-neon-high" },
            "modeling_3d": { "agent": "agy", "model": "gemini-4-neon-medium" }
        },
        "model_presets": [
            {
                "id": "custom-1",
                "name": "Custom",
                "dispatcher": { "agent": "claude", "model": "haiku" },
                "sub": { "agent": "claude", "model": "sonnet-low" },
                "build": { "agent": "claude", "model": "orchestrator:opus-medium+sonnet-low" },
                "main": { "agent": "claude", "model": "opus-medium" },
                "modeling_3d": { "agent": "claude", "model": "opus-medium" }
            }
        ]
    });
    {
        let conn = Connection::open(tmp.join("clankers.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
             INSERT INTO settings (key, value_json) VALUES
                ('migration_claude_56_defaults_v1', 'true'),
                ('migration_claude_56_build_sonnet_v1', 'true'),
                ('migration_opus_orchestrator_build_v1', 'true'),
                ('migration_claude_56_dispatcher_sonnet_v1', 'true');",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value_json) VALUES ('app', ?1)",
            [app_json.to_string()],
        )
        .unwrap();
    }

    let choice = |agent: &str, model: &str| TierModelChoice {
        agent: agent.to_string(),
        model: model.to_string(),
    };

    let db = Database::open(&tmp).unwrap();
    let s = db.get_settings().unwrap();
    assert_eq!(s.orchestration_dispatch_agent, "agy");
    assert_eq!(s.orchestration_dispatch_model, "gemini-4-helium-low");
    assert_eq!(s.orchestration_easy_agent, "claude");
    assert_eq!(s.orchestration_easy_model, "haiku");
    assert_eq!(s.orchestration_medium_agent, "claude");
    assert_eq!(s.orchestration_medium_model, "sonnet-high");
    assert_eq!(s.orchestration_hard_agent, "claude");
    assert_eq!(s.orchestration_hard_model, "opus-medium");
    assert_eq!(s.orchestration_hardest_agent, "claude");
    assert_eq!(s.orchestration_hardest_model, "opus-high");
    assert_eq!(s.orchestration_3d_build_agent, "agy");
    assert_eq!(s.orchestration_3d_build_model, "gemini-4-neon-medium");
    assert_eq!(s.orchestration_3d_design_agent, "agy");
    assert_eq!(s.orchestration_3d_design_model, "gemini-4-neon-high");

    assert_eq!(s.fallback_on_claude_limit.dispatch, Some(choice("agy", "gemini-4-helium-low")));
    assert_eq!(s.fallback_on_claude_limit.easy, Some(choice("agy", "gemini-4-helium-medium")));
    assert_eq!(s.fallback_on_claude_limit.medium, Some(choice("claude", "sonnet-high")));
    assert_eq!(s.fallback_on_claude_limit.hard, Some(choice("agy", "gemini-4-neon-high")));
    assert_eq!(s.fallback_on_claude_limit.hardest, Some(choice("agy", "gemini-4-neon-xhigh")));
    assert_eq!(s.fallback_on_claude_limit.build_3d, Some(choice("agy", "gemini-4-neon-medium")));
    assert_eq!(s.fallback_on_claude_limit.design_3d, Some(choice("agy", "gemini-4-neon-medium")));

    assert_eq!(s.model_presets.len(), 1);
    let p = &s.model_presets[0];
    assert_eq!(p.id, "custom-1");
    assert_eq!(p.name, "Custom");
    assert_eq!(p.dispatch, choice("claude", "haiku"));
    assert_eq!(p.easy, choice("claude", "sonnet-low"));
    assert_eq!(p.medium, choice("claude", "opus-medium"));
    assert_eq!(p.hard, choice("claude", "opus-medium"));
    assert_eq!(p.hardest, choice("claude", "opus-high"));
    assert_eq!(p.build_3d, choice("claude", "opus-medium"));
    assert_eq!(p.design_3d, choice("claude", "opus-high"));

    db.patch_settings(PatchSettingsReq {
        orchestration_medium_model: Some("sonnet-medium".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);

    let s2 = Database::open(&tmp).unwrap().get_settings().unwrap();
    assert_eq!(s2.orchestration_medium_model, "sonnet-medium");
    assert_eq!(s2.model_presets.len(), 1);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn two_layer_routing_migration_backfills_tasks_and_feedback() {
    let tmp = std::env::temp_dir().join(format!("roger-2l-backfill-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    {
        let db = Database::open(&tmp).unwrap();
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO orch_tasks (id, title, agent_id, model, task_class, model_tier, created_at, updated_at) VALUES
                    ('t-spec', 'Spec', 'claude', 'opus-medium', 'spec', 'main', '', ''),
                    ('t-query', 'Query', 'claude', 'haiku', 'query', 'sub', '', ''),
                    ('t-3d', '3D', 'claude', 'opus-medium', '3d', 'modeling_3d', '', ''),
                    ('t-writer', 'Writer', 'claude', 'sonnet-medium', 'writer', 'build', '', '');
                 INSERT INTO orch_routing_feedback (id, task_title, actual_agent_id, actual_model, actual_task_class, actual_tier, expected_tier, created_at) VALUES
                    ('fb-1', 'Lookup', 'claude', 'haiku', 'query', 'sub', 'main', ''),
                    ('fb-2', 'Mesh', 'claude', 'opus-medium', '3d', 'modeling_3d', 'build', '');
                 DELETE FROM settings WHERE key = 'migration_two_layer_routing_v1';",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    }

    let db = Database::open(&tmp).unwrap();
    let task_row = |id: &str| -> (Option<String>, Option<String>, i64) {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT work_type, routing_slot, is_writer FROM orch_tasks WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap()
    };
    assert_eq!(task_row("t-spec"), (Some("feature_spec".into()), Some("hard".into()), 0));
    assert_eq!(task_row("t-query"), (Some("lookup".into()), Some("easy".into()), 0));
    assert_eq!(task_row("t-3d"), (Some("3d_build".into()), Some("3d_build".into()), 0));
    assert_eq!(task_row("t-writer"), (Some("bounded_feature".into()), Some("medium".into()), 1));

    let fb_row = |id: &str| -> (Option<String>, Option<String>, Option<String>) {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT actual_work_type, actual_slot, expected_slot FROM orch_routing_feedback WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap()
    };
    assert_eq!(fb_row("fb-1"), (Some("lookup".into()), Some("easy".into()), Some("hard".into())));
    assert_eq!(fb_row("fb-2"), (Some("3d_build".into()), Some("3d_build".into()), Some("medium".into())));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn define_slot_migration_preserves_builtin_presets_and_backfills_custom_presets() {
    let cases = [
        ("builtin:gemini", "agy", "gemini-helium-high"),
        ("builtin:hybrid", "agy", "gemini-helium-high"),
        ("builtin:claude", "claude", "sonnet-medium"),
    ];
    for (preset_id, expected_agent, expected_model) in cases {
        let tmp = std::env::temp_dir().join(format!("roger-define-mig-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let mut map = serde_json::Map::new();
        for slot in RoutingSlot::ALL {
            if slot == RoutingSlot::Define {
                continue;
            }
            let b = builtin_preset_binding(preset_id, slot);
            let key = slot.as_str();
            map.insert(
                format!("orchestration_{key}_agent"),
                serde_json::Value::String(b.agent.to_string()),
            );
            map.insert(
                format!("orchestration_{key}_model"),
                serde_json::Value::String(b.model.to_string()),
            );
        }
        map.insert(
            "model_presets".to_string(),
            serde_json::json!([
                {
                    "id": "p-agy",
                    "name": "Agy Custom",
                    "dispatch": { "agent": "agy", "model": "gemini-helium-low" },
                    "easy": { "agent": "agy", "model": "gemini-helium-medium" },
                    "medium": { "agent": "agy", "model": "gemini-4-neon-medium" },
                    "hard": { "agent": "agy", "model": "gemini-4-neon-high" },
                    "hardest": { "agent": "agy", "model": "gemini-4-neon-xhigh" },
                    "3d_build": { "agent": "agy", "model": "gemini-4-neon-medium" },
                    "3d_design": { "agent": "agy", "model": "gemini-4-neon-high" },
                    "chat": { "agent": "agy", "model": "gemini-4-neon-medium" },
                    "chat_fast": { "agent": "agy", "model": "gemini-helium-medium" }
                },
                {
                    "id": "p-claude",
                    "name": "Claude Custom",
                    "dispatch": { "agent": "claude", "model": "haiku" },
                    "easy": { "agent": "claude", "model": "sonnet-low" },
                    "medium": { "agent": "claude", "model": "sonnet-medium" },
                    "hard": { "agent": "claude", "model": "opus-medium" },
                    "hardest": { "agent": "claude", "model": "opus-high" },
                    "3d_build": { "agent": "claude", "model": "opus-medium" },
                    "3d_design": { "agent": "claude", "model": "opus-high" },
                    "chat": { "agent": "claude", "model": "sonnet-medium" },
                    "chat_fast": { "agent": "claude", "model": "sonnet-low" }
                },
                {
                    "id": "p-other",
                    "name": "Other Custom",
                    "dispatch": { "agent": "codex", "model": "gpt" },
                    "easy": { "agent": "codex", "model": "gpt" },
                    "medium": { "agent": "codex", "model": "gpt" },
                    "hard": { "agent": "codex", "model": "gpt" },
                    "hardest": { "agent": "codex", "model": "gpt" },
                    "3d_build": { "agent": "codex", "model": "gpt" },
                    "3d_design": { "agent": "codex", "model": "gpt" },
                    "chat": { "agent": "codex", "model": "gpt" },
                    "chat_fast": { "agent": "codex", "model": "gpt-mini" }
                }
            ]),
        );
        {
            let conn = Connection::open(tmp.join("clankers.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
                 INSERT INTO settings (key, value_json) VALUES
                    ('migration_claude_56_defaults_v1', 'true'),
                    ('migration_claude_56_build_sonnet_v1', 'true'),
                    ('migration_opus_orchestrator_build_v1', 'true'),
                    ('migration_claude_56_dispatcher_sonnet_v1', 'true'),
                    ('migration_two_layer_routing_v1', 'true');",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value_json) VALUES ('app', ?1)",
                [serde_json::Value::Object(map).to_string()],
            )
            .unwrap();
        }
        let db = Database::open(&tmp).unwrap();
        let s = db.get_settings().unwrap();
        assert_eq!(s.orchestration_define_agent, expected_agent, "{preset_id}");
        assert_eq!(s.orchestration_define_model, expected_model, "{preset_id}");

        let p_agy = s.model_presets.iter().find(|p| p.id == "p-agy").unwrap();
        assert_eq!(
            p_agy.define,
            TierModelChoice {
                agent: "agy".to_string(),
                model: "gemini-helium-high".to_string(),
            }
        );
        let p_claude = s.model_presets.iter().find(|p| p.id == "p-claude").unwrap();
        assert_eq!(
            p_claude.define,
            TierModelChoice {
                agent: "claude".to_string(),
                model: "sonnet-medium".to_string(),
            }
        );
        let p_other = s.model_presets.iter().find(|p| p.id == "p-other").unwrap();
        assert_eq!(
            p_other.define,
            TierModelChoice {
                agent: "codex".to_string(),
                model: "gpt-mini".to_string(),
            }
        );

        db.patch_settings(PatchSettingsReq {
            orchestration_define_agent: Some("claude".into()),
            orchestration_define_model: Some("haiku".into()),
            ..Default::default()
        })
        .unwrap();
        drop(db);
        let reopened = Database::open(&tmp).unwrap().get_settings().unwrap();
        assert_eq!(reopened.orchestration_define_agent, "claude");
        assert_eq!(reopened.orchestration_define_model, "haiku");
        let _ = fs::remove_dir_all(&tmp);
    }
}

