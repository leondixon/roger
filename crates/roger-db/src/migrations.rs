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

fn unwrap_legacy_build_model(model: &str) -> String {
    let trimmed = model.trim();
    if let Some(rest) = trimmed.strip_prefix("orchestrator:") {
        return rest
            .split_once('+')
            .map(|(lead, _)| lead.trim().to_string())
            .unwrap_or_else(|| trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("opus-orchestrator-") {
        return format!("opus-{rest}");
    }
    if trimmed.eq_ignore_ascii_case("opus-orchestrator") {
        return "opus-medium".to_string();
    }
    if trimmed.eq_ignore_ascii_case("gemini-pro-orchestrator-neon") {
        return "gemini-4-neon-medium".to_string();
    }
    trimmed.to_string()
}

fn migrate_legacy_choice(
    obj: Option<&serde_json::Value>,
    unwrap_build: bool,
) -> Option<serde_json::Value> {
    let m = obj?.as_object()?;
    let agent = m.get("agent")?.as_str()?.trim();
    let model = m.get("model")?.as_str()?.trim();
    if agent.is_empty() || model.is_empty() {
        return None;
    }
    let clean_model = if unwrap_build {
        unwrap_legacy_build_model(model)
    } else {
        model.to_string()
    };
    Some(serde_json::json!({ "agent": agent, "model": clean_model }))
}

fn derived_hardest_choice(hard: Option<&serde_json::Value>) -> Option<serde_json::Value> {
    let m = hard?.as_object()?;
    let agent = m.get("agent")?.as_str()?.trim();
    if agent.eq_ignore_ascii_case("agy") {
        Some(serde_json::json!({ "agent": "agy", "model": "gemini-4-neon-xhigh" }))
    } else if agent.eq_ignore_ascii_case("claude") || agent.eq_ignore_ascii_case("claude-cli") {
        Some(serde_json::json!({ "agent": "claude", "model": "opus-high" }))
    } else {
        Some(serde_json::Value::Object(m.clone()))
    }
}

fn migrate_legacy_fallback_profile(raw: &serde_json::Value) -> serde_json::Value {
    let Some(obj) = raw.as_object() else {
        return serde_json::json!({});
    };
    if obj.contains_key("dispatch")
        || obj.contains_key("easy")
        || obj.contains_key("medium")
        || obj.contains_key("hard")
        || obj.contains_key("hardest")
        || obj.contains_key("3d_build")
        || obj.contains_key("3d_design")
    {
        return raw.clone();
    }
    let mut out = serde_json::Map::new();
    if let Some(c) = migrate_legacy_choice(obj.get("dispatcher"), false) {
        out.insert("dispatch".to_string(), c);
    }
    if let Some(c) = migrate_legacy_choice(obj.get("sub"), false) {
        out.insert("easy".to_string(), c);
    }
    if let Some(c) = migrate_legacy_choice(obj.get("build"), true) {
        out.insert("medium".to_string(), c);
    }
    if let Some(c) = migrate_legacy_choice(obj.get("main"), false) {
        if let Some(hardest) = derived_hardest_choice(Some(&c)) {
            out.insert("hardest".to_string(), hardest);
        }
        out.insert("hard".to_string(), c);
    }
    if let Some(c) = migrate_legacy_choice(obj.get("modeling_3d"), false) {
        out.insert("3d_build".to_string(), c.clone());
        out.insert("3d_design".to_string(), c);
    }
    if let Some(c) = migrate_legacy_choice(obj.get("chat"), false) {
        out.insert("chat".to_string(), c);
    }
    serde_json::Value::Object(out)
}

fn migrate_legacy_preset(raw: &serde_json::Value) -> Option<serde_json::Value> {
    let obj = raw.as_object()?;
    let id = obj.get("id")?.as_str()?.trim();
    let name = obj.get("name")?.as_str()?.trim();
    if id.is_empty() || name.is_empty() {
        return None;
    }
    if obj.contains_key("dispatch") && obj.contains_key("easy") && obj.contains_key("hardest") {
        return Some(raw.clone());
    }
    let dispatch = migrate_legacy_choice(obj.get("dispatcher"), false)
        .unwrap_or_else(|| serde_json::json!({ "agent": "claude", "model": "haiku" }));
    let easy = migrate_legacy_choice(obj.get("sub"), false)
        .unwrap_or_else(|| serde_json::json!({ "agent": "claude", "model": "sonnet-low" }));
    let medium = migrate_legacy_choice(obj.get("build"), true)
        .unwrap_or_else(|| serde_json::json!({ "agent": "claude", "model": "sonnet-medium" }));
    let hard = migrate_legacy_choice(obj.get("main"), false)
        .unwrap_or_else(|| serde_json::json!({ "agent": "claude", "model": "opus-medium" }));
    let hardest = derived_hardest_choice(Some(&hard))
        .unwrap_or_else(|| serde_json::json!({ "agent": "claude", "model": "opus-high" }));
    let build_3d = migrate_legacy_choice(obj.get("modeling_3d"), false)
        .unwrap_or_else(|| hard.clone());
    let design_3d = derived_hardest_choice(Some(&build_3d)).unwrap_or_else(|| build_3d.clone());
    let chat = migrate_legacy_choice(obj.get("chat"), false).unwrap_or_else(|| medium.clone());
    let chat_fast =
        migrate_legacy_choice(obj.get("chat_fast"), false).unwrap_or_else(|| easy.clone());
    Some(serde_json::json!({
        "id": id,
        "name": name,
        "dispatch": dispatch,
        "easy": easy,
        "medium": medium,
        "hard": hard,
        "hardest": hardest,
        "3d_build": build_3d,
        "3d_design": design_3d,
        "chat": chat,
        "chat_fast": chat_fast,
    }))
}

fn write_preset_to_settings_map(
    map: &mut serde_json::Map<String, serde_json::Value>,
    preset_id: &str,
) {
    for slot in roger_backend_models::models::RoutingSlot::ALL {
        let binding = roger_backend_models::models::builtin_preset_binding(preset_id, slot);
        let key = slot.as_str();
        map.insert(
            format!("orchestration_{key}_agent"),
            serde_json::Value::String(binding.agent.to_string()),
        );
        map.insert(
            format!("orchestration_{key}_model"),
            serde_json::Value::String(binding.model.to_string()),
        );
    }
}

pub(super) fn migrate_two_layer_routing_v1(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_two_layer_routing_v1";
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
    conn.execute_batch("SAVEPOINT migrate_two_layer_routing_v1;")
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
                let has_new_slots = map.contains_key("orchestration_dispatch_model")
                    || map.contains_key("orchestration_easy_model")
                    || map.contains_key("orchestration_hardest_model");
                let has_legacy_tiers = map.contains_key("orchestration_dispatcher_model")
                    || map.contains_key("orchestration_main_model")
                    || map.contains_key("orchestration_build_model")
                    || map.contains_key("orchestration_sub_model");

                if !has_new_slots && has_legacy_tiers {
                    let get_str = |k: &str| -> String {
                        map.get(k)
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string()
                    };
                    let disp_agent = get_str("orchestration_dispatcher_agent");
                    let disp_model = get_str("orchestration_dispatcher_model");
                    let main_agent = get_str("orchestration_main_agent");
                    let main_model = get_str("orchestration_main_model");
                    let build_agent = get_str("orchestration_build_agent");
                    let build_model = get_str("orchestration_build_model");
                    let sub_agent = get_str("orchestration_sub_agent");
                    let sub_model = get_str("orchestration_sub_model");
                    let m3d_agent = get_str("orchestration_modeling_3d_agent");
                    let m3d_model = get_str("orchestration_modeling_3d_model");

                    let is_legacy_gemini = disp_agent == "agy"
                        && main_agent == "agy"
                        && build_agent == "agy"
                        && sub_agent == "agy";
                    let is_legacy_hybrid = disp_agent == "agy"
                        && main_agent == "claude"
                        && build_agent == "agy"
                        && sub_agent == "agy";
                    let is_legacy_claude = disp_agent == "claude"
                        && main_agent == "claude"
                        && build_agent == "claude"
                        && sub_agent == "claude"
                        && matches!(
                            disp_model.as_str(),
                            "sonnet-low" | "haiku-medium" | "haiku"
                        )
                        && matches!(main_model.as_str(), "opus-medium" | "opus-high");

                    if is_legacy_gemini {
                        write_preset_to_settings_map(&mut map, "builtin:gemini");
                    } else if is_legacy_hybrid {
                        write_preset_to_settings_map(&mut map, "builtin:hybrid");
                    } else if is_legacy_claude {
                        write_preset_to_settings_map(&mut map, "builtin:claude");
                    } else {
                        let put = |m: &mut serde_json::Map<String, serde_json::Value>,
                                   slot: &str,
                                   agent: &str,
                                   model: &str| {
                            if !agent.is_empty() {
                                m.insert(
                                    format!("orchestration_{slot}_agent"),
                                    serde_json::Value::String(agent.to_string()),
                                );
                            }
                            if !model.is_empty() {
                                m.insert(
                                    format!("orchestration_{slot}_model"),
                                    serde_json::Value::String(model.to_string()),
                                );
                            }
                        };
                        put(&mut map, "dispatch", &disp_agent, &disp_model);
                        put(&mut map, "easy", &sub_agent, &sub_model);
                        let clean_build = unwrap_legacy_build_model(&build_model);
                        put(&mut map, "medium", &build_agent, &clean_build);
                        put(&mut map, "hard", &main_agent, &main_model);
                        let (hardest_agent, hardest_model) = if main_agent == "agy" {
                            ("agy", "gemini-4-neon-xhigh")
                        } else {
                            ("claude", "opus-high")
                        };
                        put(&mut map, "hardest", hardest_agent, hardest_model);
                        let (b3_agent, b3_model) = if !m3d_agent.is_empty() && !m3d_model.is_empty()
                        {
                            (m3d_agent.as_str(), m3d_model.as_str())
                        } else {
                            ("claude", "opus-medium")
                        };
                        put(&mut map, "3d_build", b3_agent, b3_model);
                        let (d3_agent, d3_model) = if b3_agent == "agy" {
                            ("agy", "gemini-4-neon-high")
                        } else {
                            ("claude", "opus-high")
                        };
                        put(&mut map, "3d_design", d3_agent, d3_model);
                    }
                }

                for key in ["fallback_on_claude_limit", "fallback_on_antigravity_limit"] {
                    if let Some(val) = map.get(key).cloned() {
                        map.insert(key.to_string(), migrate_legacy_fallback_profile(&val));
                    }
                }
                if let Some(serde_json::Value::Array(presets)) = map.get("model_presets").cloned() {
                    let migrated: Vec<serde_json::Value> = presets
                        .iter()
                        .filter_map(migrate_legacy_preset)
                        .collect();
                    map.insert(
                        "model_presets".to_string(),
                        serde_json::Value::Array(migrated),
                    );
                }
                for legacy_key in [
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
                    map.remove(legacy_key);
                }

                let updated = serde_json::to_string(&serde_json::Value::Object(map))
                    .map_err(|e| format!("serialize app settings for {MIGRATION_KEY}: {e}"))?;
                conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
                    params![updated],
                )
                .map_err(|e| format!("save app settings for {MIGRATION_KEY}: {e}"))?;
            }
        }

        let legacy_tasks: Vec<(String, Option<String>, Option<String>)> = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, task_class, model_tier FROM orch_tasks WHERE work_type IS NULL AND routing_slot IS NULL AND (task_class IS NOT NULL OR model_tier IS NOT NULL)",
                )
                .map_err(|e| format!("select legacy orch_tasks: {e}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
        };
        for (id, task_class, model_tier) in legacy_tasks {
            let (work_type, slot, is_writer) =
                roger_backend_models::models::legacy_task_class_to_work_type(
                    task_class.as_deref(),
                    model_tier.as_deref(),
                );
            conn.execute(
                "UPDATE orch_tasks SET work_type = ?1, routing_slot = ?2, is_writer = ?3 WHERE id = ?4",
                params![
                    work_type,
                    slot.map(|s| s.as_str()),
                    if is_writer { 1 } else { 0 },
                    id
                ],
            )
            .map_err(|e| format!("backfill orch_tasks {id}: {e}"))?;
        }

        struct LegacyFeedbackRow {
            id: String,
            actual_class: Option<String>,
            actual_tier: Option<String>,
            expected_tier: Option<String>,
        }
        let legacy_fb: Vec<LegacyFeedbackRow> = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, actual_task_class, actual_tier, expected_tier FROM orch_routing_feedback WHERE actual_slot IS NULL AND actual_work_type IS NULL AND expected_slot IS NULL",
                )
                .map_err(|e| format!("select legacy orch_routing_feedback: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(LegacyFeedbackRow {
                        id: r.get(0)?,
                        actual_class: r.get(1)?,
                        actual_tier: r.get(2)?,
                        expected_tier: r.get(3)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
        };
        for row in legacy_fb {
            let (actual_wt, actual_slot, _) =
                roger_backend_models::models::legacy_task_class_to_work_type(
                    row.actual_class.as_deref(),
                    row.actual_tier.as_deref(),
                );
            let expected_slot = row
                .expected_tier
                .as_deref()
                .and_then(roger_backend_models::models::RoutingSlot::parse_legacy_tier);
            conn.execute(
                "UPDATE orch_routing_feedback SET actual_work_type = ?1, actual_slot = ?2, expected_slot = ?3 WHERE id = ?4",
                params![
                    actual_wt,
                    actual_slot.map(|s| s.as_str()),
                    expected_slot.map(|s| s.as_str()),
                    row.id
                ],
            )
            .map_err(|e| format!("backfill orch_routing_feedback {}: {e}", row.id))?;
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
            conn.execute_batch("RELEASE SAVEPOINT migrate_two_layer_routing_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_two_layer_routing_v1; RELEASE SAVEPOINT migrate_two_layer_routing_v1;",
            );
            Err(err)
        }
    }
}

fn choice_is_populated(val: Option<&serde_json::Value>) -> bool {
    let Some(obj) = val.and_then(|v| v.as_object()) else {
        return false;
    };
    let agent = obj.get("agent").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    let model = obj.get("model").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    !agent.is_empty() && !model.is_empty()
}

fn preset_define_backfill(obj: &serde_json::Map<String, serde_json::Value>) -> serde_json::Value {
    let source = obj
        .get("chat_fast")
        .filter(|v| choice_is_populated(Some(v)))
        .or_else(|| obj.get("easy").filter(|v| choice_is_populated(Some(v))));
    if let Some(src_obj) = source.and_then(|v| v.as_object()) {
        let agent = src_obj
            .get("agent")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if agent.eq_ignore_ascii_case("agy") {
            return serde_json::json!({ "agent": "agy", "model": "gemini-helium-high" });
        }
        if agent.eq_ignore_ascii_case("claude") || agent.eq_ignore_ascii_case("claude-cli") {
            return serde_json::json!({ "agent": "claude", "model": "sonnet-medium" });
        }
        return serde_json::Value::Object(src_obj.clone());
    }
    serde_json::json!({ "agent": "claude", "model": "sonnet-medium" })
}

fn app_settings_matches_non_define_preset(
    map: &serde_json::Map<String, serde_json::Value>,
    preset_id: &str,
) -> bool {
    use roger_backend_models::models::{builtin_preset_binding, RoutingSlot};
    let get_trimmed = |k: &str| -> String {
        map.get(k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let non_define_slots = [
        RoutingSlot::Dispatch,
        RoutingSlot::Easy,
        RoutingSlot::Medium,
        RoutingSlot::Hard,
        RoutingSlot::Hardest,
        RoutingSlot::Build3d,
        RoutingSlot::Design3d,
    ];
    non_define_slots.into_iter().all(|slot| {
        let binding = builtin_preset_binding(preset_id, slot);
        let key = slot.as_str();
        let agent = get_trimmed(&format!("orchestration_{key}_agent"));
        let model = get_trimmed(&format!("orchestration_{key}_model"));
        let norm_agent = if agent == "claude-cli" { "claude" } else { agent.as_str() };
        norm_agent == binding.agent && model == binding.model
    })
}

pub(super) fn migrate_define_slot_v1(conn: &Connection) -> Result<(), String> {
    const MIGRATION_KEY: &str = "migration_define_slot_v1";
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
    conn.execute_batch("SAVEPOINT migrate_define_slot_v1;")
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
                let get_trimmed =
                    |m: &serde_json::Map<String, serde_json::Value>, k: &str| -> String {
                        m.get(k)
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string()
                    };
                let mut changed = false;

                let define_agent = get_trimmed(&map, "orchestration_define_agent");
                let define_model = get_trimmed(&map, "orchestration_define_model");
                if define_agent.is_empty() || define_model.is_empty() {
                    let chat_fast_agent = get_trimmed(&map, "orchestration_chat_fast_agent");
                    let easy_agent = get_trimmed(&map, "orchestration_easy_agent");
                    let use_gemini = app_settings_matches_non_define_preset(&map, "builtin:gemini")
                        || app_settings_matches_non_define_preset(&map, "builtin:hybrid")
                        || chat_fast_agent.eq_ignore_ascii_case("agy")
                        || easy_agent.eq_ignore_ascii_case("agy");
                    let (target_agent, target_model) = if use_gemini {
                        ("agy", "gemini-helium-high")
                    } else {
                        ("claude", "sonnet-medium")
                    };
                    if define_agent.is_empty() {
                        map.insert(
                            "orchestration_define_agent".to_string(),
                            serde_json::Value::String(target_agent.to_string()),
                        );
                    }
                    if define_model.is_empty() {
                        map.insert(
                            "orchestration_define_model".to_string(),
                            serde_json::Value::String(target_model.to_string()),
                        );
                    }
                    changed = true;
                }

                if let Some(serde_json::Value::Array(mut presets)) = map.get("model_presets").cloned()
                {
                    let mut presets_changed = false;
                    for item in &mut presets {
                        if let Some(obj) = item.as_object_mut() {
                            if !choice_is_populated(obj.get("define")) {
                                let backfill = preset_define_backfill(obj);
                                obj.insert("define".to_string(), backfill);
                                presets_changed = true;
                            }
                        }
                    }
                    if presets_changed {
                        map.insert(
                            "model_presets".to_string(),
                            serde_json::Value::Array(presets),
                        );
                        changed = true;
                    }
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
            conn.execute_batch("RELEASE SAVEPOINT migrate_define_slot_v1;")
                .map_err(|e| format!("commit migration {MIGRATION_KEY}: {e}"))?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT migrate_define_slot_v1; RELEASE SAVEPOINT migrate_define_slot_v1;",
            );
            Err(err)
        }
    }
}

#[cfg(test)]
#[path = "migrations_tests.rs"]
mod tests;
