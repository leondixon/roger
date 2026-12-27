use roger_backend_models::ticket_prefix::{generate_ticket_prefix, normalize_ticket_prefix};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;

pub(super) fn drop_retired_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        DROP TABLE IF EXISTS doc_comments;
        DROP TABLE IF EXISTS change_guide_reviewed;
        DROP TABLE IF EXISTS claude_desktop_handoffs;
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

/// One-time idempotent backfill enabling `default_use_worktree = 1` on legacy projects
/// created before the schema default switched to worktrees by default.
pub(super) fn migrate_projects_default_use_worktree_once(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_projects_default_use_worktree_v1";
    let already_ran: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![MIGRATION_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("check migration {MIGRATION_KEY}: {e}"))?;
    if already_ran.is_some() {
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT migrate_projects_default_use_worktree_v1;")
        .map_err(|e| format!("begin migration {MIGRATION_KEY}: {e}"))?;
    let res = (|| -> Result<(), String> {
        conn.execute(
            "UPDATE projects SET default_use_worktree = 1 WHERE default_use_worktree = 0",
            [],
        )
        .map_err(|e| format!("migrate projects.default_use_worktree: {e}"))?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, 'true')",
            params![MIGRATION_KEY],
        )
        .map_err(|e| format!("record migration {MIGRATION_KEY}: {e}"))?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("RELEASE SAVEPOINT migrate_projects_default_use_worktree_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_projects_default_use_worktree_v1; RELEASE SAVEPOINT migrate_projects_default_use_worktree_v1;",
            );
            Err(err)
        }
    }
}

pub(super) fn migrate_projects_ticket_prefix(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|e| format!("begin migrate_projects_ticket_prefix: {e}"))?;
    let res = (|| -> Result<(), String> {
        let mut used = HashSet::new();
        let mut avoid_linear = HashSet::new();
        {
            let mut stmt = conn
                .prepare("SELECT ticket_prefix, linear_team_keys_json FROM projects")
                .map_err(|e| format!("read projects for ticket_prefix migration: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (prefix, keys_raw) = row.map_err(|e| e.to_string())?;
                let normalized = normalize_ticket_prefix(&prefix);
                if !normalized.is_empty() {
                    used.insert(normalized);
                }
                let keys: Vec<String> = serde_json::from_str(&keys_raw).unwrap_or_default();
                for key in keys {
                    let k = normalize_ticket_prefix(&key);
                    if !k.is_empty() {
                        avoid_linear.insert(k);
                    }
                }
            }
        }

        let pending: Vec<(String, String)> = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name FROM projects WHERE ticket_prefix = '' ORDER BY created_at ASC, id ASC",
                )
                .map_err(|e| format!("select projects missing ticket_prefix: {e}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            out
        };

        for (id, name) in pending {
            let prefix = generate_ticket_prefix(&name, &used, &avoid_linear);
            conn.execute(
                "UPDATE projects SET ticket_prefix = ?1 WHERE id = ?2",
                params![prefix, id],
            )
            .map_err(|e| format!("backfill ticket_prefix for project {id}: {e}"))?;
            used.insert(prefix);
        }

        conn.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_ticket_prefix ON projects(ticket_prefix);",
        )
        .map_err(|e| format!("create idx_projects_ticket_prefix: {e}"))?;
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")
                .map_err(|e| format!("commit migrate_projects_ticket_prefix: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

/// The chat area is gone, so its chats are deleted once. The launcher's own chats, threads,
/// projects, work board items, attachments and worktrees are left alone.
pub(super) fn migrate_delete_normal_chats_once(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_delete_normal_chats_v1";
    let already_ran: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![MIGRATION_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("check migration {MIGRATION_KEY}: {e}"))?;
    if already_ran.is_some() {
        return Ok(());
    }
    let normal_chats = "SELECT id FROM chats WHERE is_orchestrator = 0";
    conn.execute_batch(&format!(
        "SAVEPOINT delete_normal_chats;
         DELETE FROM chat_messages WHERE chat_id IN ({normal_chats});
         DELETE FROM acp_sessions WHERE chat_id IN ({normal_chats});
         DELETE FROM screenshots WHERE chat_id IN ({normal_chats});
         DELETE FROM approval_requests WHERE chat_id IN ({normal_chats});
         DELETE FROM review_rankings WHERE subject IN (SELECT 'chat:' || id FROM ({normal_chats}));
         DELETE FROM chats WHERE is_orchestrator = 0;
         INSERT INTO settings (key, value_json) VALUES ('{MIGRATION_KEY}', 'true');
         RELEASE SAVEPOINT delete_normal_chats;"
    ))
    .map_err(|e| {
        let _ = conn.execute_batch(
            "ROLLBACK TO SAVEPOINT delete_normal_chats; RELEASE SAVEPOINT delete_normal_chats;",
        );
        format!("{MIGRATION_KEY}: {e}")
    })
}

/// One-time idempotent migration upgrading unchanged old Gemini factory defaults
/// in persisted `settings.key = 'app'` JSON to the approved Claude 5.6 defaults
/// without overwriting custom user picks.
pub(super) fn migrate_claude_56_defaults_once(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_claude_56_defaults_v1";
    let already_ran: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![MIGRATION_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("check migration {MIGRATION_KEY}: {e}"))?;
    if already_ran.is_some() {
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT migrate_claude_56_defaults_v1;")
        .map_err(|e| format!("begin migration {MIGRATION_KEY}: {e}"))?;
    let res = (|| -> Result<(), String> {
        let existing_json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("read app settings for {MIGRATION_KEY}: {e}"))?;
        if let Some(raw) = existing_json {
            if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&raw) {
                let get_trimmed = |m: &serde_json::Map<String, serde_json::Value>, k: &str| -> String {
                    m.get(k)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string()
                };
                let mut changed = false;

                let disp_agent = get_trimmed(&map, "orchestration_dispatcher_agent");
                let disp_model = get_trimmed(&map, "orchestration_dispatcher_model");
                if (disp_agent.is_empty() || disp_agent == "agy")
                    && (disp_model.is_empty() || disp_model == "gemini-4-helium-medium")
                {
                    map.insert(
                        "orchestration_dispatcher_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_dispatcher_model".to_string(),
                        serde_json::Value::String("sonnet-low".to_string()),
                    );
                    changed = true;
                }

                let main_agent = get_trimmed(&map, "orchestration_main_agent");
                let main_model = get_trimmed(&map, "orchestration_main_model");
                if (main_agent.is_empty() || main_agent == "agy")
                    && (main_model.is_empty() || main_model == "gemini-4-neon-high")
                {
                    map.insert(
                        "orchestration_main_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_main_model".to_string(),
                        serde_json::Value::String("opus-high".to_string()),
                    );
                    changed = true;
                }

                let build_agent = get_trimmed(&map, "orchestration_build_agent");
                let build_model = get_trimmed(&map, "orchestration_build_model");
                if (build_agent.is_empty()
                    || (build_agent == "agy" && build_model == "gemini-pro-orchestrator-neon"))
                    && (build_model.is_empty() || build_model == "gemini-pro-orchestrator-neon")
                {
                    map.insert(
                        "orchestration_build_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_build_model".to_string(),
                        serde_json::Value::String("sonnet-high".to_string()),
                    );
                    changed = true;
                }

                let sub_agent = get_trimmed(&map, "orchestration_sub_agent");
                let sub_model = get_trimmed(&map, "orchestration_sub_model");
                if (sub_agent.is_empty() || sub_agent == "agy")
                    && (sub_model.is_empty()
                        || sub_model == "gemini-4-helium-high"
                        || sub_model == "gemini-4-helium-xhigh")
                {
                    map.insert(
                        "orchestration_sub_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_sub_model".to_string(),
                        serde_json::Value::String("sonnet-medium".to_string()),
                    );
                    changed = true;
                }

                let claude_model = get_trimmed(&map, "claude_model");
                if claude_model.is_empty() {
                    map.insert(
                        "claude_model".to_string(),
                        serde_json::Value::String("sonnet-high".to_string()),
                    );
                    changed = true;
                }

                if changed {
                    let updated = serde_json::to_string(&serde_json::Value::Object(map))
                        .map_err(|e| format!("serialize app settings for {MIGRATION_KEY}: {e}"))?;
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
                        params![updated],
                    )
                    .map_err(|e| format!("save app settings for {MIGRATION_KEY}: {e}"))?;
                }
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, 'true')",
            params![MIGRATION_KEY],
        )
        .map_err(|e| format!("record migration {MIGRATION_KEY}: {e}"))?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("RELEASE SAVEPOINT migrate_claude_56_defaults_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_claude_56_defaults_v1; RELEASE SAVEPOINT migrate_claude_56_defaults_v1;",
            );
            Err(err)
        }
    }
}

/// One-time idempotent migration updating unchanged `claude` / `opus-medium`
/// Build defaults to `claude` / `sonnet-high` without overwriting custom user picks.
pub(super) fn migrate_claude_56_build_default_once(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_claude_56_build_sonnet_v1";
    let already_ran: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![MIGRATION_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("check migration {MIGRATION_KEY}: {e}"))?;
    if already_ran.is_some() {
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT migrate_claude_56_build_sonnet_v1;")
        .map_err(|e| format!("begin migration {MIGRATION_KEY}: {e}"))?;
    let res = (|| -> Result<(), String> {
        let existing_json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("read app settings for {MIGRATION_KEY}: {e}"))?;
        if let Some(raw) = existing_json {
            if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&raw) {
                let get_trimmed = |m: &serde_json::Map<String, serde_json::Value>, k: &str| -> String {
                    m.get(k)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string()
                };
                let build_agent = get_trimmed(&map, "orchestration_build_agent");
                let build_model = get_trimmed(&map, "orchestration_build_model");
                if (build_agent.is_empty() || build_agent == "claude")
                    && (build_model.is_empty() || build_model == "opus-medium")
                {
                    map.insert(
                        "orchestration_build_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_build_model".to_string(),
                        serde_json::Value::String("sonnet-high".to_string()),
                    );
                    let updated = serde_json::to_string(&serde_json::Value::Object(map))
                        .map_err(|e| format!("serialize app settings for {MIGRATION_KEY}: {e}"))?;
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
                        params![updated],
                    )
                    .map_err(|e| format!("save app settings for {MIGRATION_KEY}: {e}"))?;
                }
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, 'true')",
            params![MIGRATION_KEY],
        )
        .map_err(|e| format!("record migration {MIGRATION_KEY}: {e}"))?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("RELEASE SAVEPOINT migrate_claude_56_build_sonnet_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_claude_56_build_sonnet_v1; RELEASE SAVEPOINT migrate_claude_56_build_sonnet_v1;",
            );
            Err(err)
        }
    }
}

/// One-time idempotent migration updating unchanged `claude` / `sonnet-high`
/// Build defaults to Orchestrator (Opus) without overwriting custom user picks.
pub(super) fn migrate_opus_orchestrator_build_default_once(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_opus_orchestrator_build_v1";
    let already_ran: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![MIGRATION_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("check migration {MIGRATION_KEY}: {e}"))?;
    if already_ran.is_some() {
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT migrate_opus_orchestrator_build_v1;")
        .map_err(|e| format!("begin migration {MIGRATION_KEY}: {e}"))?;
    let res = (|| -> Result<(), String> {
        let existing_json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("read app settings for {MIGRATION_KEY}: {e}"))?;
        if let Some(raw) = existing_json {
            if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&raw) {
                let get_trimmed = |m: &serde_json::Map<String, serde_json::Value>, k: &str| -> String {
                    m.get(k)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string()
                };
                let build_agent = get_trimmed(&map, "orchestration_build_agent");
                let build_model = get_trimmed(&map, "orchestration_build_model");
                if (build_agent.is_empty() || build_agent == "claude")
                    && (build_model.is_empty() || build_model == "sonnet-high")
                {
                    map.insert(
                        "orchestration_build_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_build_model".to_string(),
                        serde_json::Value::String("opus-orchestrator-high".to_string()),
                    );
                    let updated = serde_json::to_string(&serde_json::Value::Object(map))
                        .map_err(|e| format!("serialize app settings for {MIGRATION_KEY}: {e}"))?;
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
                        params![updated],
                    )
                    .map_err(|e| format!("save app settings for {MIGRATION_KEY}: {e}"))?;
                }
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, 'true')",
            params![MIGRATION_KEY],
        )
        .map_err(|e| format!("record migration {MIGRATION_KEY}: {e}"))?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("RELEASE SAVEPOINT migrate_opus_orchestrator_build_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_opus_orchestrator_build_v1; RELEASE SAVEPOINT migrate_opus_orchestrator_build_v1;",
            );
            Err(err)
        }
    }
}

/// One-time idempotent migration updating unchanged `claude` / `haiku-medium`
/// Dispatcher defaults to `claude` / `sonnet-low` without overwriting custom user picks.
pub(super) fn migrate_claude_56_dispatcher_default_once(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_claude_56_dispatcher_sonnet_v1";
    let already_ran: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![MIGRATION_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("check migration {MIGRATION_KEY}: {e}"))?;
    if already_ran.is_some() {
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT migrate_claude_56_dispatcher_sonnet_v1;")
        .map_err(|e| format!("begin migration {MIGRATION_KEY}: {e}"))?;
    let res = (|| -> Result<(), String> {
        let existing_json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("read app settings for {MIGRATION_KEY}: {e}"))?;
        if let Some(raw) = existing_json {
            if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&raw) {
                let get_trimmed = |m: &serde_json::Map<String, serde_json::Value>, k: &str| -> String {
                    m.get(k)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string()
                };
                let disp_agent = get_trimmed(&map, "orchestration_dispatcher_agent");
                let disp_model = get_trimmed(&map, "orchestration_dispatcher_model");
                if (disp_agent.is_empty() || disp_agent == "claude")
                    && (disp_model.is_empty() || disp_model == "haiku-medium")
                {
                    map.insert(
                        "orchestration_dispatcher_agent".to_string(),
                        serde_json::Value::String("claude".to_string()),
                    );
                    map.insert(
                        "orchestration_dispatcher_model".to_string(),
                        serde_json::Value::String("sonnet-low".to_string()),
                    );
                    let updated = serde_json::to_string(&serde_json::Value::Object(map))
                        .map_err(|e| format!("serialize app settings for {MIGRATION_KEY}: {e}"))?;
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
                        params![updated],
                    )
                    .map_err(|e| format!("save app settings for {MIGRATION_KEY}: {e}"))?;
                }
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, 'true')",
            params![MIGRATION_KEY],
        )
        .map_err(|e| format!("record migration {MIGRATION_KEY}: {e}"))?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("RELEASE SAVEPOINT migrate_claude_56_dispatcher_sonnet_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_claude_56_dispatcher_sonnet_v1; RELEASE SAVEPOINT migrate_claude_56_dispatcher_sonnet_v1;",
            );
            Err(err)
        }
    }
}

#[cfg(test)]
#[path = "migrations_tests.rs"]
mod tests;
