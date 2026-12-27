use super::super::Database;
use crate::models::{CreateChatReq, CreateProjectReq, PatchSettingsReq, UpdateChatReq, UpdateProjectReq};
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
    assert!(new_default.default_use_worktree);
    assert!(new_default.auto_push_on_merge);

    let new_in_place = db
        .create_project(CreateProjectReq {
            name: "in-place".into(),
            description: String::new(),
            path: Some("/tmp/in-place".into()),
            color: String::new(),
            default_use_worktree: Some(false),
            auto_push_on_merge: Some(false),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
        })
        .unwrap();
    assert!(!new_in_place.default_use_worktree);
    assert!(!new_in_place.auto_push_on_merge);

    // Re-opening the DB must NOT overwrite explicit opt-outs.
    drop(db);
    let db2 = Database::open(&tmp).unwrap();
    assert!(!db2.get_project("proj-legacy").unwrap().unwrap().default_use_worktree);
    assert!(db2.get_project("proj-legacy").unwrap().unwrap().auto_push_on_merge);
    assert!(!db2.get_project(&new_in_place.id).unwrap().unwrap().default_use_worktree);
    assert!(!db2.get_project(&new_in_place.id).unwrap().unwrap().auto_push_on_merge);
    assert!(db2.get_project(&new_default.id).unwrap().unwrap().default_use_worktree);
    assert!(db2.get_project(&new_default.id).unwrap().unwrap().auto_push_on_merge);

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
    assert_eq!(s.orchestration_dispatcher_agent, "claude");
    assert_eq!(s.orchestration_dispatcher_model, "sonnet-low");
    assert_eq!(s.orchestration_main_agent, "claude");
    assert_eq!(s.orchestration_main_model, "opus-high");
    assert_eq!(s.orchestration_build_agent, "claude");
    assert_eq!(s.orchestration_build_model, "opus-orchestrator-high");
    assert_eq!(s.orchestration_sub_agent, "agy");
    assert_eq!(s.orchestration_sub_model, "gemini-4-carbon-high");

    // User explicitly switches main back to Gemini 4 Neon (High); reopen must NOT re-migrate.
    db.patch_settings(PatchSettingsReq {
        orchestration_main_agent: Some("agy".into()),
        orchestration_main_model: Some("gemini-4-neon-high".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);

    let db2 = Database::open(&tmp).unwrap();
    let s2 = db2.get_settings().unwrap();
    assert_eq!(s2.orchestration_main_agent, "agy");
    assert_eq!(s2.orchestration_main_model, "gemini-4-neon-high");
    assert_eq!(s2.orchestration_build_model, "opus-orchestrator-high");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn claude_56_build_default_migration_upgrades_opus_medium_and_preserves_custom_build() {
    // 1. Existing DB after v1 migration with unchanged claude/opus-medium upgrades once to Orchestrator (Opus)
    //    while preserving unrelated custom overrides.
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
    assert_eq!(s.orchestration_build_agent, "claude");
    assert_eq!(s.orchestration_build_model, "opus-orchestrator-high");
    assert_eq!(s.orchestration_sub_agent, "agy");
    assert_eq!(s.orchestration_sub_model, "gemini-4-carbon-high");

    // User explicitly switches build back to opus-medium; reopen must NOT re-migrate.
    db.patch_settings(PatchSettingsReq {
        orchestration_build_agent: Some("claude".into()),
        orchestration_build_model: Some("opus-medium".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let db2 = Database::open(&tmp).unwrap();
    let s2 = db2.get_settings().unwrap();
    assert_eq!(s2.orchestration_build_agent, "claude");
    assert_eq!(s2.orchestration_build_model, "opus-medium");

    // Going back to plain Sonnet High also sticks.
    db2.patch_settings(PatchSettingsReq {
        orchestration_build_model: Some("sonnet-high".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db2);
    let s3 = Database::open(&tmp).unwrap().get_settings().unwrap();
    assert_eq!(s3.orchestration_build_model, "sonnet-high");
    let _ = fs::remove_dir_all(&tmp);

    // 2. Custom agy/gemini-pro-orchestrator-neon build override is preserved untouched.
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
    assert_eq!(s_agy.orchestration_build_agent, "agy");
    assert_eq!(
        s_agy.orchestration_build_model,
        "gemini-pro-orchestrator-neon"
    );
    let _ = fs::remove_dir_all(&tmp_agy);

    // 3. Custom claude/opus-high build override is preserved untouched.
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
    assert_eq!(s_custom.orchestration_build_agent, "claude");
    assert_eq!(s_custom.orchestration_build_model, "opus-high");
    let _ = fs::remove_dir_all(&tmp_custom);
}

#[test]
fn claude_56_dispatcher_default_migration_upgrades_haiku_medium_and_preserves_custom_dispatcher() {
    // 1. Existing DB after v1 migration with unchanged claude/haiku-medium upgrades once to sonnet-low
    //    while preserving unrelated custom overrides.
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
    assert_eq!(s.orchestration_dispatcher_agent, "claude");
    assert_eq!(s.orchestration_dispatcher_model, "sonnet-low");
    assert_eq!(s.orchestration_sub_agent, "agy");
    assert_eq!(s.orchestration_sub_model, "gemini-4-carbon-high");

    // User explicitly switches dispatcher back to haiku-medium; reopen must NOT re-migrate.
    db.patch_settings(PatchSettingsReq {
        orchestration_dispatcher_agent: Some("claude".into()),
        orchestration_dispatcher_model: Some("haiku-medium".into()),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let db2 = Database::open(&tmp).unwrap();
    let s2 = db2.get_settings().unwrap();
    assert_eq!(s2.orchestration_dispatcher_agent, "claude");
    assert_eq!(s2.orchestration_dispatcher_model, "haiku-medium");
    let _ = fs::remove_dir_all(&tmp);

    // 2. Custom agy/gemini-4-helium-low dispatcher override is preserved untouched.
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
    assert_eq!(s_agy.orchestration_dispatcher_agent, "agy");
    assert_eq!(s_agy.orchestration_dispatcher_model, "gemini-4-helium-low");
    let _ = fs::remove_dir_all(&tmp_agy);

    // 3. Custom claude/haiku-high dispatcher override is preserved untouched.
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
    assert_eq!(s_custom.orchestration_dispatcher_agent, "claude");
    assert_eq!(s_custom.orchestration_dispatcher_model, "haiku-high");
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
fn legacy_upgrade_preserves_data_across_restarts_without_starting_to_sync() {
    let tmp = std::env::temp_dir().join(format!("roger-upgrade-no-sync-{}", Uuid::new_v4()));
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
                default_use_worktree INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO projects VALUES
                ('proj_1', 'roger', 'Main app', '/tmp/roger', '#1884fc', 'main', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');

            CREATE TABLE chats (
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
            INSERT INTO chats VALUES
                ('chat_orch', 'Orchestrator', 'neon', NULL, 0, 1, 'Hello', '2026-01-05T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-05T00:00:00Z');

            CREATE TABLE chat_messages (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                model TEXT,
                attachments_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );
            INSERT INTO chat_messages VALUES
                ('cm_1', 'chat_orch', 'user', 'Build widgets', 'neon', '[]', '2026-01-05T00:00:00Z');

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
            INSERT INTO orch_tasks VALUES
                ('otask_1', 'Ship dark mode', 'Add dark mode', 'paused', 'proj_1', 'feat/dark', NULL, 'agy', 'gemini-4-neon-high', 'In progress', NULL, NULL, '2026-01-02T00:00:00Z', '2026-01-02T01:00:00Z');

            CREATE TABLE orch_task_messages (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                thoughts_json TEXT NOT NULL DEFAULT '[]',
                tool_calls_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );
            INSERT INTO orch_task_messages VALUES
                ('omsg_1', 'otask_1', 'user', 'Add dark mode', '[]', '[]', '2026-01-02T00:00:00Z');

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
            INSERT INTO orch_decisions VALUES
                ('odec_1', 'otask_1', 'Default theme', 'Dark by default?', '', '[]', 'pending', NULL, '2026-01-02T00:05:00Z', NULL);

            CREATE TABLE orch_artifacts (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                decision_id TEXT,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                path TEXT,
                content TEXT,
                created_at TEXT NOT NULL
            );
            INSERT INTO orch_artifacts VALUES
                ('oart_1', 'otask_1', NULL, 'doc', 'Spec', NULL, '# Dark mode', '2026-01-02T00:03:00Z');",
        )
        .unwrap();
    }

    for _ in 0..3 {
        let db = Database::open(&tmp).unwrap();
        let sync_objects: Vec<(String, String)> = db
            .with_conn(|conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT type, name FROM sqlite_master
                         WHERE type IN ('table', 'trigger') AND lower(name) LIKE '%sync%' AND name != 'sync_machines'
                         ORDER BY type, name",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string());
                rows
            })
            .unwrap();
        assert!(
            sync_objects.is_empty(),
            "no sync tables or triggers should exist without a hub, found: {sync_objects:?}"
        );
        assert_eq!(db.list_projects().unwrap().len(), 1);
        assert_eq!(db.get_active_orchestrator_chat().unwrap().unwrap().id, "chat_orch");
        assert_eq!(db.list_messages("chat_orch").unwrap().len(), 1);
        let tasks = crate::coordination::orchestrator::store::list_tasks(&db, None, None, None).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, "otask_1");
        assert_eq!(tasks[0].ticket_number, 1);
        assert_eq!(
            crate::coordination::orchestrator::store::list_task_messages(&db, "otask_1")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            crate::coordination::orchestrator::store::list_decisions(&db, Some("otask_1"))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            crate::coordination::orchestrator::store::list_artifacts(&db, Some("otask_1"))
                .unwrap()
                .len(),
            1
        );
        assert!(db
            .with_conn(|conn| crate::coordination::orchestrator::home::away_home(conn, "otask_1"))
            .unwrap()
            .is_none());
        assert!(db
            .with_conn(|conn| crate::coordination::orchestrator::home::machine_name(conn, "other"))
            .unwrap()
            .is_none());
    }

    let db = Database::open(&tmp).unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sync_machines (id, name) VALUES ('mac-2', 'mini')",
            [],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE orch_tasks SET home_machine_id = 'mac-2' WHERE id = 'otask_1'",
            [],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
    .unwrap();
    let away = db
        .with_conn(|conn| crate::coordination::orchestrator::home::away_home(conn, "otask_1"))
        .unwrap()
        .unwrap();
    assert_eq!(away.machine, "mac-2");
    assert_eq!(away.name, "mini");
    assert_eq!(
        crate::coordination::orchestrator::store::get_task(&db, "otask_1")
            .unwrap()
            .unwrap()
            .node_name
            .as_deref(),
        Some("mini")
    );

    let _ = fs::remove_dir_all(&tmp);
}
